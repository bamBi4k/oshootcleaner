//! Platform-independent app inventory processing.
//!
//! Android adapters provide package metadata and StorageStatsManager snapshots;
//! this module applies the app classification and size aggregation policy.

/// Android ApplicationInfo.FLAG_SYSTEM.
pub const FLAG_SYSTEM: u32 = 1;
/// Android ApplicationInfo.FLAG_UPDATED_SYSTEM_APP.
pub const FLAG_UPDATED_SYSTEM_APP: u32 = 1 << 7;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstalledApp {
    pub package_name: String,
    pub label: String,
    pub flags: u32,
    pub has_launcher: bool,
    pub is_self: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AppStorageSnapshot {
    pub app_bytes: u64,
    pub data_bytes: u64,
    pub cache_bytes: u64,
}

impl AppStorageSnapshot {
    #[inline]
    pub fn total_bytes(self) -> u64 {
        self.app_bytes
            .saturating_add(self.data_bytes)
            .saturating_add(self.cache_bytes)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppInventoryEntry {
    pub package_name: String,
    pub label: String,
    pub total_bytes: u64,
    pub app_bytes: u64,
    pub data_bytes: u64,
    pub cache_bytes: u64,
    pub is_user_app: bool,
}

/// Mirrors the Android host policy: an app is a user app when it has a
/// launcher entry and is not a system-only package. Updated system apps are
/// treated as user apps, matching ApplicationInfo flag handling in Kotlin.
#[inline]
pub fn is_user_app(flags: u32, has_launcher: bool) -> bool {
    let is_system_only = flags & FLAG_SYSTEM != 0 && flags & FLAG_UPDATED_SYSTEM_APP == 0;
    !is_system_only && has_launcher
}

/// Builds a deterministic inventory from package metadata and optional
/// StorageStatsManager results. Missing stats (permission/query failure) and
/// zero-footprint entries are omitted; callers must keep permission/query
/// status separate so an unavailable inventory is never presented as empty.
pub fn build_app_inventory<I>(apps: I) -> Vec<AppInventoryEntry>
where
    I: IntoIterator<Item = (InstalledApp, Option<AppStorageSnapshot>)>,
{
    let mut entries = apps
        .into_iter()
        .filter_map(|(app, storage)| {
            if app.is_self {
                return None;
            }
            let storage = storage?;
            let total_bytes = storage.total_bytes();
            if total_bytes == 0 {
                return None;
            }
            Some(AppInventoryEntry {
                package_name: app.package_name,
                label: app.label,
                total_bytes,
                app_bytes: storage.app_bytes,
                data_bytes: storage.data_bytes,
                cache_bytes: storage.cache_bytes,
                is_user_app: is_user_app(app.flags, app.has_launcher),
            })
        })
        .collect::<Vec<_>>();

    // Kotlin's sortedByDescending is stable. Preserve PackageManager encounter
    // order for equal-size entries rather than introducing a package-name tie-break.
    entries.sort_by(|left, right| right.total_bytes.cmp(&left.total_bytes));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(package_name: &str, flags: u32, has_launcher: bool) -> InstalledApp {
        InstalledApp {
            package_name: package_name.to_owned(),
            label: package_name.to_owned(),
            flags,
            has_launcher,
            is_self: false,
        }
    }

    #[test]
    fn classifies_launcher_and_system_app_flags() {
        assert!(is_user_app(0, true));
        assert!(is_user_app(FLAG_SYSTEM | FLAG_UPDATED_SYSTEM_APP, true));
        assert!(!is_user_app(FLAG_SYSTEM, true));
        assert!(!is_user_app(0, false));
    }

    #[test]
    fn sums_storage_components_with_saturation() {
        let normal = AppStorageSnapshot {
            app_bytes: 10,
            data_bytes: 20,
            cache_bytes: 30,
        };
        assert_eq!(normal.total_bytes(), 60);

        let overflowing = AppStorageSnapshot {
            app_bytes: u64::MAX,
            data_bytes: 1,
            cache_bytes: 1,
        };
        assert_eq!(overflowing.total_bytes(), u64::MAX);
    }

    #[test]
    fn skips_self_missing_stats_and_zero_footprint() {
        let mut self_app = app("self", 0, true);
        self_app.is_self = true;
        let entries = build_app_inventory([
            (
                self_app,
                Some(AppStorageSnapshot {
                    app_bytes: 1,
                    ..Default::default()
                }),
            ),
            (app("unknown", 0, true), None),
            (app("empty", 0, true), Some(AppStorageSnapshot::default())),
        ]);
        assert!(entries.is_empty());
    }

    #[test]
    fn sorts_by_size_stably_and_preserves_classification() {
        let entries = build_app_inventory([
            (
                app("z.large", 0, true),
                Some(AppStorageSnapshot {
                    app_bytes: 100,
                    ..Default::default()
                }),
            ),
            (
                app("b.small", FLAG_SYSTEM, true),
                Some(AppStorageSnapshot {
                    app_bytes: 10,
                    ..Default::default()
                }),
            ),
            (
                app("a.small", 0, true),
                Some(AppStorageSnapshot {
                    app_bytes: 10,
                    ..Default::default()
                }),
            ),
        ]);

        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.package_name.as_str())
                .collect::<Vec<_>>(),
            ["z.large", "b.small", "a.small"]
        );
        assert!(entries[0].is_user_app);
        assert!(!entries[1].is_user_app);
        assert!(entries[2].is_user_app);
    }
}
