//! Data-plan calculations independent of Android's network accounting APIs.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataPlan {
    pub cap_bytes: u64,
    /// Billing-cycle start day, clamped to 1..=28 by the host and core.
    pub cycle_start_day: u8,
}

impl DataPlan {
    pub fn new(cap_bytes: u64, cycle_start_day: u8) -> Self {
        Self {
            cap_bytes,
            cycle_start_day: cycle_start_day.clamp(1, 28),
        }
    }
    pub fn has_cap(self) -> bool {
        self.cap_bytes > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DataPlanUsage {
    pub used_bytes: u64,
    pub cap_bytes: u64,
    pub wifi_bytes: u64,
    pub available: bool,
}

impl DataPlanUsage {
    pub const UNAVAILABLE: Self = Self {
        used_bytes: 0,
        cap_bytes: 0,
        wifi_bytes: 0,
        available: false,
    };
    pub fn has_cap(self) -> bool {
        self.cap_bytes > 0
    }
    pub fn fraction(self) -> f32 {
        if self.cap_bytes == 0 {
            0.0
        } else {
            (self.used_bytes as f64 / self.cap_bytes as f64).clamp(0.0, 1.0) as f32
        }
    }
    pub fn remaining_bytes(self) -> u64 {
        self.cap_bytes.saturating_sub(self.used_bytes)
    }
    pub fn over_cap(self) -> bool {
        self.cap_bytes > 0 && self.used_bytes > self.cap_bytes
    }
    pub fn total_bytes(self) -> u64 {
        self.wifi_bytes.saturating_add(self.used_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_plan_clamps_cycle_and_handles_unlimited() {
        assert_eq!(DataPlan::new(0, 31).cycle_start_day, 28);
        assert!(!DataPlan::new(0, 1).has_cap());
    }

    #[test]
    fn usage_handles_unlimited_and_over_cap() {
        let unlimited = DataPlanUsage {
            used_bytes: 500,
            cap_bytes: 0,
            wifi_bytes: 50,
            available: true,
        };
        assert_eq!(unlimited.fraction(), 0.0);
        assert_eq!(unlimited.remaining_bytes(), 0);
        assert!(!unlimited.over_cap());
        let capped = DataPlanUsage {
            used_bytes: 120,
            cap_bytes: 100,
            wifi_bytes: 10,
            available: true,
        };
        assert_eq!(capped.fraction(), 1.0);
        assert_eq!(capped.remaining_bytes(), 0);
        assert!(capped.over_cap());
        assert_eq!(capped.total_bytes(), 130);
    }
}

/// Formats byte counts using the same binary units and precision as the app.
pub fn format_bytes_mb_gb(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 {
        return format!("{kb:.0} KB");
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return format!("{mb:.1} MB");
    }
    let gb = mb / 1024.0;
    format!("{gb:.2} GB")
}

#[cfg(test)]
mod byte_format_tests {
    use super::format_bytes_mb_gb;

    #[test]
    fn byte_format_uses_binary_units_and_expected_precision() {
        assert_eq!(format_bytes_mb_gb(512), "512 B");
        assert_eq!(format_bytes_mb_gb(1024), "1 KB");
        assert_eq!(format_bytes_mb_gb(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes_mb_gb(1024 * 1024 * 1024), "1.00 GB");
    }
}
