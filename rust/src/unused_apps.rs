//! Platform-independent unused-app selection.
//!
//! Android supplies the installed-package and yearly UsageStats snapshot.
//! This module applies the eligibility, timestamp validity, inactivity, and
//! stable ordering rules shared with UnusedAppsFinder.

pub const MIN_VALID_LAST_USED_MS: i64 = 1_262_304_000_000;
pub const FUTURE_TIMESTAMP_TOLERANCE_MS: i64 = 60_000;
pub const MILLIS_PER_DAY: i64 = 86_400_000;
pub const FLAG_SYSTEM: u32 = 1;
pub const FLAG_UPDATED_SYSTEM_APP: u32 = 1 << 7;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnusedAppInput {
    pub package_name: String,
    pub flags: u32,
    pub has_launcher: bool,
    pub is_self: bool,
    /// None means the yearly UsageStats query had no positive timestamp.
    pub last_used_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnusedAppEntry {
    /// Index into the original PackageManager encounter-order snapshot.
    pub original_index: usize,
    pub last_used_ms: i64,
}

/// Selects unused launcher apps using the Kotlin host's current policy.
///
/// The inactivity boundary is strict: a timestamp equal to the cutoff is
/// recent and is not selected. Sorting is stable, preserving PackageManager
/// encounter order when timestamps are equal.
pub fn find_unused_apps<I>(
    inputs: I,
    now_ms: i64,
    threshold_days: u32,
) -> Vec<UnusedAppEntry>
where
    I: IntoIterator<Item = UnusedAppInput>,
{
    let inactivity_ms = i64::from(threshold_days).saturating_mul(MILLIS_PER_DAY);
    let cutoff_ms = now_ms.saturating_sub(inactivity_ms);
    let latest_valid_ms = now_ms.saturating_add(FUTURE_TIMESTAMP_TOLERANCE_MS);

    let mut entries = inputs
        .into_iter()
        .enumerate()
        .filter_map(|(original_index, app)| {
            if app.is_self {
                return None;
            }

            let system_only = app.flags & FLAG_SYSTEM != 0
                && app.flags & FLAG_UPDATED_SYSTEM_APP == 0;
            if system_only || !app.has_launcher {
                return None;
            }

            let last_used_ms = app.last_used_ms?;
            if !(MIN_VALID_LAST_USED_MS..=latest_valid_ms).contains(&last_used_ms) {
                return None;
            }
            if last_used_ms >= cutoff_ms {
                return None;
            }

            Some(UnusedAppEntry {
                original_index,
                last_used_ms,
            })
        })
        .collect::<Vec<_>>();

    entries.sort_by_key(|entry| entry.last_used_ms);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn app(
        package_name: &str,
        flags: u32,
        has_launcher: bool,
        last_used_ms: Option<i64>,
    ) -> UnusedAppInput {
        UnusedAppInput {
            package_name: package_name.to_owned(),
            flags,
            has_launcher,
            is_self: false,
            last_used_ms,
        }
    }

    #[test]
    fn selects_only_launcher_apps_strictly_older_than_cutoff() {
        let cutoff = NOW - 60 * MILLIS_PER_DAY;
        let mut self_app = app("self", 0, true, Some(cutoff - 10));
        self_app.is_self = true;

        let entries = find_unused_apps(
            [
                app("old", 0, true, Some(cutoff - 1)),
                app("at-cutoff", 0, true, Some(cutoff)),
                app("recent", 0, true, Some(cutoff + 1)),
                app("no-launcher", 0, false, Some(cutoff - 1)),
                app("system", FLAG_SYSTEM, true, Some(cutoff - 1)),
                app(
                    "updated-system",
                    FLAG_SYSTEM | FLAG_UPDATED_SYSTEM_APP,
                    true,
                    Some(cutoff - 1),
                ),
                app("missing-history", 0, true, None),
                self_app,
            ],
            NOW,
            60,
        );

        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.original_index)
                .collect::<Vec<_>>(),
            [0, 5]
        );
    }

    #[test]
    fn rejects_placeholder_and_far_future_timestamps_but_allows_tolerance() {
        let entries = find_unused_apps(
            [
                app(
                    "placeholder",
                    0,
                    true,
                    Some(MIN_VALID_LAST_USED_MS - 1),
                ),
                app("minimum-valid", 0, true, Some(MIN_VALID_LAST_USED_MS)),
                app(
                    "future-within-tolerance",
                    0,
                    true,
                    Some(NOW + FUTURE_TIMESTAMP_TOLERANCE_MS),
                ),
                app(
                    "future-outside-tolerance",
                    0,
                    true,
                    Some(NOW + FUTURE_TIMESTAMP_TOLERANCE_MS + 1),
                ),
            ],
            NOW,
            60,
        );

        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.original_index)
                .collect::<Vec<_>>(),
            [1, 2]
        );
    }

    #[test]
    fn equal_timestamps_preserve_package_manager_encounter_order() {
        let timestamp = NOW - 90 * MILLIS_PER_DAY;
        let entries = find_unused_apps(
            [
                app("z-first", 0, true, Some(timestamp)),
                app("a-second", 0, true, Some(timestamp)),
            ],
            NOW,
            60,
        );

        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.original_index)
                .collect::<Vec<_>>(),
            [0, 1]
        );
    }

    #[test]
    fn zero_day_threshold_selects_valid_past_timestamps() {
        let entries = find_unused_apps(
            [app("past", 0, true, Some(NOW - 1))],
            NOW,
            0,
        );
        assert_eq!(entries.len(), 1);
    }
}
