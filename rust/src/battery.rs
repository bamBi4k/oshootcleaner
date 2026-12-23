//! Pure battery fuel-gauge estimator. Android supplies sensor snapshots.

use std::collections::VecDeque;

pub const SMOOTHING_WINDOW_MS: u64 = 30_000;
const MIN_FULL_CAPACITY_UAH: u64 = 2_000_000;
const MAX_FULL_CAPACITY_UAH: u64 = 8_000_000;
const MIN_CURRENT_UA: u64 = 50_000;
const MAX_CURRENT_UA: u64 = 15_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatterySnapshot {
    pub battery_percent: u8,
    pub charge_counter_uah: i64,
    pub current_now_ua: i32,
    pub is_charging: bool,
    pub timestamp_ms: u64,
    pub last_full_charge_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatteryTimeEstimate {
    pub estimate_available: bool,
    pub minutes_remaining: u32,
    pub is_charging: bool,
    pub minutes_to_full: u32,
    pub last_full_charge_ms: u64,
    pub battery_percent: u8,
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    current_ua: u64,
    at_ms: u64,
}

#[derive(Debug, Default)]
pub struct BatteryEstimator {
    samples: VecDeque<Sample>,
    last_counter_sample_ms: u64,
    last_counter_uah: i64,
}

impl BatteryEstimator {
    pub fn compute(&mut self, snapshot: BatterySnapshot) -> BatteryTimeEstimate {
        let percent = snapshot.battery_percent.min(100);
        let counter = snapshot.charge_counter_uah;
        let inferred_full = if counter > 0 && percent > 0 {
            let full = (counter as u128).saturating_mul(100) / u128::from(percent);
            u64::try_from(full)
                .ok()
                .filter(|v| (MIN_FULL_CAPACITY_UAH..=MAX_FULL_CAPACITY_UAH).contains(v))
        } else {
            None
        };

        let current = i64::from(snapshot.current_now_ua).unsigned_abs();
        let current_sane = snapshot.current_now_ua != i32::MIN
            && (MIN_CURRENT_UA..=MAX_CURRENT_UA).contains(&current);
        let counter_moving = self.counter_is_moving(counter, snapshot.timestamp_ms);
        let mut result = BatteryTimeEstimate {
            is_charging: snapshot.is_charging,
            last_full_charge_ms: snapshot.last_full_charge_ms,
            battery_percent: percent,
            ..BatteryTimeEstimate::default()
        };

        let Some(full_uah) = inferred_full.filter(|_| current_sane && counter_moving) else {
            return result;
        };

        self.samples.push_back(Sample {
            current_ua: current,
            at_ms: snapshot.timestamp_ms,
        });
        while self
            .samples
            .front()
            .is_some_and(|s| snapshot.timestamp_ms.saturating_sub(s.at_ms) > SMOOTHING_WINDOW_MS)
        {
            self.samples.pop_front();
        }
        let newest_ms = self
            .samples
            .back()
            .map_or(snapshot.timestamp_ms, |s| s.at_ms);
        let mut weighted_sum = 0.0;
        let mut weight_total = 0.0;
        for sample in &self.samples {
            let age = newest_ms.saturating_sub(sample.at_ms) as f64;
            let weight = (1.0 - age / SMOOTHING_WINDOW_MS as f64).max(0.05);
            weighted_sum += sample.current_ua as f64 * weight;
            weight_total += weight;
        }
        let smoothed = if weight_total > 0.0 {
            (weighted_sum / weight_total) as u64
        } else {
            current
        }
        .max(MIN_CURRENT_UA);

        let remaining = ((counter as f64 / smoothed as f64) * 60.0) as u64;
        let to_full =
            (full_uah.saturating_sub(counter as u64) as f64 / smoothed as f64 * 60.0) as u64;
        result.estimate_available = true;
        result.minutes_remaining = remaining.min(60 * 24 * 7) as u32;
        result.minutes_to_full = to_full.min(60 * 24) as u32;
        result
    }

    fn counter_is_moving(&mut self, current: i64, now: u64) -> bool {
        let previous_ms = self.last_counter_sample_ms;
        let previous = self.last_counter_uah;
        self.last_counter_sample_ms = now;
        self.last_counter_uah = current;
        if previous_ms == 0 {
            return true;
        }
        if now.saturating_sub(previous_ms) < 3_000 {
            return true;
        }
        current != previous
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(time: u64, counter: i64, current: i32) -> BatterySnapshot {
        BatterySnapshot {
            battery_percent: 50,
            charge_counter_uah: counter,
            current_now_ua: current,
            is_charging: false,
            timestamp_ms: time,
            last_full_charge_ms: 0,
        }
    }

    #[test]
    fn rejects_implausible_capacity_and_current() {
        let mut estimator = BatteryEstimator::default();
        assert!(
            !estimator
                .compute(snapshot(10_000, 500_000, 400_000))
                .estimate_available
        );
        let mut estimator = BatteryEstimator::default();
        assert!(
            !estimator
                .compute(snapshot(10_000, 2_000_000, 20_000))
                .estimate_available
        );
    }

    #[test]
    fn computes_estimate_for_plausible_live_gauge() {
        let mut estimator = BatteryEstimator::default();
        let first = estimator.compute(snapshot(10_000, 2_000_000, 1_000_000));
        assert!(first.estimate_available);
        assert!(first.minutes_remaining > 0);
        let second = estimator.compute(snapshot(14_000, 1_999_000, 1_000_000));
        assert!(second.estimate_available);
    }

    #[test]
    fn unavailable_counter_still_updates_frozen_counter_reference() {
        let mut estimator = BatteryEstimator::default();
        assert!(
            estimator
                .compute(snapshot(10_000, 2_000_000, 1_000_000))
                .estimate_available
        );
        assert!(
            !estimator
                .compute(snapshot(14_000, -1, 1_000_000))
                .estimate_available
        );
        assert!(
            !estimator
                .compute(snapshot(18_000, -1, 1_000_000))
                .estimate_available
        );
    }

    #[test]
    fn frozen_counter_disables_estimate_after_three_seconds() {
        let mut estimator = BatteryEstimator::default();
        assert!(
            estimator
                .compute(snapshot(10_000, 2_000_000, 1_000_000))
                .estimate_available
        );
        assert!(
            estimator
                .compute(snapshot(12_000, 2_000_000, 1_000_000))
                .estimate_available
        );
        assert!(
            !estimator
                .compute(snapshot(15_000, 2_000_000, 1_000_000))
                .estimate_available
        );
    }
}
