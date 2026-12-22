//! Platform-independent foreign-app cache analysis.
//!
//! The Android adapter owns Usage Access checks and StorageStatsManager calls.
//! It passes one result per installed package; failed per-package queries are
//! represented as `None`, not as a zero-byte cache.

/// Default cache threshold used by StorageAnalyzer.foreignCaches.
pub const DEFAULT_FOREIGN_CACHE_THRESHOLD_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForeignCacheAvailability {
    /// Usage Access is available and the Android adapter completed enumeration.
    Available,
    /// The user has not granted Usage Access.
    UsageAccessDenied,
    /// The Android version does not support the required storage stats API.
    UnsupportedAndroidVersion,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForeignCacheInput {
    pub package_name: String,
    pub label: String,
    pub is_self: bool,
    /// `None` means the per-package query failed or was unavailable.
    pub cache_bytes: Option<u64>,
    /// Whether Android successfully resolved the label. This is consulted only
    /// for rows that meet the threshold, matching Kotlin's lazy label lookup.
    pub label_available: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForeignCacheEntry {
    pub package_name: String,
    pub label: String,
    pub cache_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForeignCacheResult {
    pub availability: ForeignCacheAvailability,
    pub entries: Vec<ForeignCacheEntry>,
    /// Number of non-self packages for which StorageStats could not be read.
    pub unavailable_package_stats: usize,
}

/// Filters foreign-app caches using the same inclusive threshold as the
/// Kotlin implementation. System and user apps are both eligible; only this
/// app itself is excluded. Results are ordered by cache size descending,
/// with stable ordering so equal-size entries retain Android PackageManager encounter order.
///
/// Permission/API availability is explicit so callers cannot confuse a
/// denied or unsupported scan with a valid empty result.
pub fn find_foreign_caches<I>(
    availability: ForeignCacheAvailability,
    inputs: I,
    min_cache_bytes: u64,
) -> ForeignCacheResult
where
    I: IntoIterator<Item = ForeignCacheInput>,
{
    if availability != ForeignCacheAvailability::Available {
        return ForeignCacheResult {
            availability,
            entries: Vec::new(),
            unavailable_package_stats: 0,
        };
    }

    let mut unavailable_package_stats = 0usize;
    let mut entries = inputs
        .into_iter()
        .filter_map(|input| {
            if input.is_self {
                return None;
            }

            let Some(cache_bytes) = input.cache_bytes else {
                unavailable_package_stats = unavailable_package_stats.saturating_add(1);
                return None;
            };

            if cache_bytes < min_cache_bytes || !input.label_available {
                return None;
            }

            Some(ForeignCacheEntry {
                package_name: input.package_name,
                label: input.label,
                cache_bytes,
            })
        })
        .collect::<Vec<_>>();

    // Kotlin's sortedByDescending is stable. Preserve the PackageManager
    // encounter order for equal cache sizes rather than introducing a
    // package-name tie-breaker.
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.cache_bytes));

    ForeignCacheResult {
        availability,
        entries,
        unavailable_package_stats,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(package_name: &str, cache_bytes: Option<u64>, is_self: bool) -> ForeignCacheInput {
        ForeignCacheInput {
            package_name: package_name.to_owned(),
            label: package_name.to_owned(),
            is_self,
            cache_bytes,
            label_available: true,
        }
    }

    #[test]
    fn threshold_is_inclusive_and_self_is_excluded() {
        let result = find_foreign_caches(
            ForeignCacheAvailability::Available,
            [
                input("below", Some(49), false),
                input("at-limit", Some(50), false),
                input("self", Some(500), true),
            ],
            50,
        );

        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].package_name, "at-limit");
        assert_eq!(result.entries[0].cache_bytes, 50);
    }

    #[test]
    fn permission_denial_and_unsupported_api_are_not_empty_successes() {
        for availability in [
            ForeignCacheAvailability::UsageAccessDenied,
            ForeignCacheAvailability::UnsupportedAndroidVersion,
        ] {
            let result = find_foreign_caches(availability, [input("app", Some(100), false)], 1);
            assert_eq!(result.availability, availability);
            assert!(result.entries.is_empty());
            assert_eq!(result.unavailable_package_stats, 0);
        }
    }

    #[test]
    fn unavailable_package_stats_are_counted_but_not_reported_as_zero_cache() {
        let result = find_foreign_caches(
            ForeignCacheAvailability::Available,
            [
                input("unreadable", None, false),
                input("readable", Some(100), false),
                input("self-unreadable", None, true),
            ],
            1,
        );

        assert_eq!(result.unavailable_package_stats, 1);
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].package_name, "readable");
    }

    #[test]
    fn includes_system_apps_and_preserves_input_order_for_equal_sizes() {
        let result = find_foreign_caches(
            ForeignCacheAvailability::Available,
            [
                input("z.system", Some(100), false),
                input("b.user", Some(200), false),
                input("a.system", Some(100), false),
            ],
            1,
        );

        assert_eq!(
            result
                .entries
                .iter()
                .map(|entry| entry.package_name.as_str())
                .collect::<Vec<_>>(),
            ["b.user", "z.system", "a.system"]
        );
    }

    #[test]
    fn qualifying_rows_with_unavailable_labels_are_omitted_without_counting_stats_failure() {
        let mut row = input("label-failure", Some(100), false);
        row.label_available = false;
        let result = find_foreign_caches(ForeignCacheAvailability::Available, [row], 1);
        assert!(result.entries.is_empty());
        assert_eq!(result.unavailable_package_stats, 0);
    }

    #[test]
    fn zero_threshold_includes_zero_byte_cache_rows() {
        let result = find_foreign_caches(
            ForeignCacheAvailability::Available,
            [input("zero", Some(0), false)],
            0,
        );
        assert_eq!(result.entries.len(), 1);
    }
}
