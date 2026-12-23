//! Adaptive battery time estimation from Android percentage observations.
//! This path intentionally does not depend on vendor fuel-gauge current/capacity APIs.

use std::collections::VecDeque;

pub const TREND_WINDOW_MS: u64 = 2 * 60 * 60 * 1_000;
const MIN_SPAN_MS: u64 = 10 * 60 * 1_000;
const MIN_PAIR_SPAN_MS: u64 = 5 * 60 * 1_000;
const MIN_SAMPLE_INTERVAL_MS: u64 = 60 * 1_000;
const MIN_DIRECTIONAL_DELTA_PERCENT: u8 = 2;
const MAX_SAMPLES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    percent: u8,
    at_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatteryTrendEstimate {
    pub available: bool,
    pub minutes: u32,
    pub is_charging: bool,
    pub confidence_permille: u16,
    pub sample_count: u16,
    pub span_ms: u64,
    pub battery_percent: u8,
}

#[derive(Debug, Default)]
pub struct BatteryTrendEstimator {
    samples: VecDeque<Sample>,
}

impl BatteryTrendEstimator {
    pub fn compute(
        &mut self,
        battery_percent: u8,
        is_charging: bool,
        timestamp_ms: u64,
    ) -> BatteryTrendEstimate {
        let percent = battery_percent.min(100);
        // External power state is metadata, not a proxy for net battery direction.
        // Preserve observations across USB/AC connection transitions.
        if self
            .samples
            .back()
            .is_some_and(|sample| timestamp_ms <= sample.at_ms)
        {
            self.samples.clear();
        }

        let should_sample = self.samples.back().map_or(true, |sample| {
            timestamp_ms.saturating_sub(sample.at_ms) >= MIN_SAMPLE_INTERVAL_MS
        });
        if should_sample {
            self.samples.push_back(Sample {
                percent,
                at_ms: timestamp_ms,
            });
        }
        while self
            .samples
            .front()
            .is_some_and(|sample| timestamp_ms.saturating_sub(sample.at_ms) > TREND_WINDOW_MS)
        {
            self.samples.pop_front();
        }
        while self.samples.len() > MAX_SAMPLES {
            self.samples.pop_front();
        }

        let span_ms = match (self.samples.front(), self.samples.back()) {
            (Some(first), Some(last)) => last.at_ms.saturating_sub(first.at_ms),
            _ => 0,
        };
        let mut increasing_rates = Vec::new();
        let mut decreasing_rates = Vec::new();
        let mut increasing_pairs = 0usize;
        let mut decreasing_pairs = 0usize;
        let mut changed_pairs = 0usize;

        for left in 0..self.samples.len() {
            for right in (left + 1)..self.samples.len() {
                let a = self.samples[left];
                let b = self.samples[right];
                let elapsed = b.at_ms.saturating_sub(a.at_ms);
                if elapsed < MIN_PAIR_SPAN_MS {
                    continue;
                }
                let delta = i16::from(b.percent) - i16::from(a.percent);
                if delta == 0 {
                    continue;
                }
                changed_pairs += 1;
                let magnitude = delta.unsigned_abs() as u8;
                if delta > 0 {
                    increasing_pairs += 1;
                } else {
                    decreasing_pairs += 1;
                }
                if magnitude >= MIN_DIRECTIONAL_DELTA_PERCENT {
                    // Percentage points per hour, represented as f64.
                    let rate = f64::from(magnitude) * 3_600_000.0 / elapsed as f64;
                    if delta > 0 {
                        increasing_rates.push(rate);
                    } else {
                        decreasing_rates.push(rate);
                    }
                }
            }
        }

        let increasing = increasing_pairs > decreasing_pairs;
        let directional_pairs = increasing_pairs.max(decreasing_pairs);
        let mut rates = if increasing {
            increasing_rates
        } else {
            decreasing_rates
        };

        let mut result = BatteryTrendEstimate {
            is_charging,
            battery_percent: percent,
            sample_count: self.samples.len().min(u16::MAX as usize) as u16,
            span_ms,
            ..BatteryTrendEstimate::default()
        };
        if self.samples.len() < 3 || span_ms < MIN_SPAN_MS || rates.is_empty() {
            return result;
        }

        let consistency = if changed_pairs == 0 {
            0.0
        } else {
            directional_pairs as f64 / changed_pairs as f64
        };
        if consistency < 0.75 {
            return result;
        }

        rates.sort_by(f64::total_cmp);
        let middle = rates.len() / 2;
        let rate = if rates.len() % 2 == 0 {
            (rates[middle - 1] + rates[middle]) / 2.0
        } else {
            rates[middle]
        };
        if !rate.is_finite() || rate <= 0.0 {
            return result;
        }

        let remaining_percent = if increasing {
            100u8.saturating_sub(percent)
        } else {
            percent
        };
        let minutes = (f64::from(remaining_percent) * 60.0 / rate)
            .round()
            .clamp(0.0, 10_080.0) as u32;
        let sample_factor = (self.samples.len() as f64 / 8.0).min(1.0);
        let span_factor = (span_ms as f64 / (60.0 * 60.0 * 1_000.0)).min(1.0);
        let confidence = (sample_factor * span_factor * consistency * 1_000.0)
            .round()
            .clamp(0.0, 1_000.0) as u16;

        result.available = true;
        result.minutes = minutes;
        result.confidence_permille = confidence;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_minimum_observation_span_and_delta() {
        let mut estimator = BatteryTrendEstimator::default();
        assert!(!estimator.compute(80, false, 1_000).available);
        assert!(!estimator.compute(80, false, 6 * 60_000).available);
        assert!(!estimator.compute(79, false, 11 * 60_000).available);
        assert!(estimator.compute(78, false, 16 * 60_000).available);
    }

    #[test]
    fn estimates_discharge_without_fuel_gauge_properties() {
        let mut estimator = BatteryTrendEstimator::default();
        estimator.compute(80, false, 1_000);
        estimator.compute(78, false, 11 * 60_000);
        let estimate = estimator.compute(76, false, 21 * 60_000);
        assert!(estimate.available);
        assert_eq!(estimate.battery_percent, 76);
        assert!(estimate.minutes > 0);
        assert!(estimate.confidence_permille > 0);
    }

    #[test]
    fn estimates_time_to_full_from_increasing_trend() {
        let mut estimator = BatteryTrendEstimator::default();
        estimator.compute(40, true, 1_000);
        estimator.compute(42, true, 11 * 60_000);
        let estimate = estimator.compute(44, true, 21 * 60_000);
        assert!(estimate.available);
        assert!(estimate.is_charging);
        assert!(estimate.minutes > 0);
    }

    #[test]
    fn estimates_net_discharge_while_externally_powered() {
        let mut estimator = BatteryTrendEstimator::default();
        estimator.compute(50, true, 0);
        estimator.compute(48, true, 10 * 60_000);
        let estimate = estimator.compute(46, true, 20 * 60_000);
        assert!(estimate.available);
        assert!(estimate.is_charging, "external power metadata is preserved");
        assert!(estimate.minutes > 0);
        // 46% remaining means the estimate is until empty, not until full.
        assert_eq!(estimate.minutes, 46 * 60 / 12);
    }

    #[test]
    fn preserves_history_when_external_power_state_changes() {
        let mut estimator = BatteryTrendEstimator::default();
        estimator.compute(50, false, 1_000);
        estimator.compute(48, false, 11 * 60_000);
        let estimate = estimator.compute(46, true, 21 * 60_000);
        assert!(estimate.available);
        assert_eq!(estimate.sample_count, 3);
    }

    #[test]
    fn rejects_inconsistent_direction_and_outlier_dominated_history() {
        let mut estimator = BatteryTrendEstimator::default();
        estimator.compute(80, false, 1_000);
        estimator.compute(78, false, 11 * 60_000);
        estimator.compute(79, false, 21 * 60_000);
        estimator.compute(80, false, 31 * 60_000);
        let estimate = estimator.compute(78, false, 41 * 60_000);
        assert!(!estimate.available);
    }

    #[test]
    fn clears_history_on_clock_rollback() {
        let mut estimator = BatteryTrendEstimator::default();
        estimator.compute(80, false, 10 * 60_000);
        estimator.compute(78, false, 20 * 60_000);
        let estimate = estimator.compute(77, false, 5 * 60_000);
        assert!(!estimate.available);
        assert_eq!(estimate.sample_count, 1);
    }
}
