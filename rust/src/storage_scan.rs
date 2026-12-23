//! Platform-independent processing for MediaStore-backed storage scans.
//!
//! The Android adapter owns MediaStore queries, permissions and URI access.
//! This module filters, deduplicates and ranks the metadata returned by it.
//! Volume identity must come from the MediaStore volume, never from a display path.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaCategory {
    Image,
    Video,
    Audio,
}

/// Physical/logical storage classification supplied by the Android adapter.
///
/// On Android 10+, derive this from the MediaStore volume name
/// (for example, `external_primary` versus a secondary volume UUID).
/// `location` is display-only and must not be used to infer the volume.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageVolume {
    Internal,
    Removable,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaFileRecord {
    /// Stable URI string supplied by the Android adapter.
    pub uri: String,
    pub name: String,
    /// Human-readable folder path. This is not a storage-volume identifier.
    pub location: String,
    pub volume: StorageVolume,
    pub size_bytes: u64,
    pub modified_time_ms: u64,
    pub category: MediaCategory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LargeFileScope {
    pub include_images: bool,
    pub include_videos: bool,
    pub include_audio: bool,
    pub include_internal: bool,
    pub include_sd_card: bool,
    pub threshold_bytes: u64,
}

impl Default for LargeFileScope {
    fn default() -> Self {
        Self {
            include_images: true,
            include_videos: true,
            include_audio: true,
            include_internal: true,
            include_sd_card: true,
            threshold_bytes: 100 * 1024 * 1024,
        }
    }
}

#[inline]
fn volume_is_enabled(volume: StorageVolume, scope: LargeFileScope) -> bool {
    match volume {
        StorageVolume::Internal => scope.include_internal,
        StorageVolume::Removable => scope.include_sd_card,
        // Unknown volume identity is safe to include only when neither
        // volume class is being excluded by the user's scope.
        StorageVolume::Unknown => scope.include_internal && scope.include_sd_card,
    }
}

/// Filters MediaStore records using the large-file scan scope, removes
/// duplicate URIs and sorts largest-first. A record exactly at the threshold
/// is included, matching the Kotlin SIZE >= threshold query.
pub fn filter_large_files<I>(records: I, scope: LargeFileScope) -> Vec<MediaFileRecord>
where
    I: IntoIterator<Item = MediaFileRecord>,
{
    if !scope.include_images && !scope.include_videos && !scope.include_audio {
        return Vec::new();
    }
    if !scope.include_internal && !scope.include_sd_card {
        return Vec::new();
    }

    let mut seen = std::collections::HashSet::new();
    let mut output = records
        .into_iter()
        .filter(|record| {
            if record.size_bytes < scope.threshold_bytes || record.uri.is_empty() {
                return false;
            }

            let category_enabled = match record.category {
                MediaCategory::Image => scope.include_images,
                MediaCategory::Video => scope.include_videos,
                MediaCategory::Audio => scope.include_audio,
            };
            category_enabled
                && volume_is_enabled(record.volume, scope)
                && seen.insert(record.uri.clone())
        })
        .collect::<Vec<_>>();

    // Stable sorting preserves MediaStore encounter order for equal-size files,
    // matching Kotlin's sortedByDescending behavior.
    output.sort_by_key(|entry| std::cmp::Reverse(entry.size_bytes));
    output
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DownloadsInfo {
    pub count: u64,
    pub total_bytes: u64,
    /// Milliseconds since Unix epoch; zero for no rows or when zero is the minimum.
    pub oldest_timestamp_ms: u64,
}

/// Aggregates download rows. Android MediaStore DATE_ADDED is in seconds;
/// the adapter must convert it to milliseconds before passing it here.
pub fn summarize_downloads<I>(rows: I) -> DownloadsInfo
where
    I: IntoIterator<Item = (u64, u64)>,
{
    let mut result = DownloadsInfo::default();
    let mut oldest_timestamp_ms: Option<u64> = None;
    for (size_bytes, timestamp_ms) in rows {
        result.count = result.count.saturating_add(1);
        result.total_bytes = result.total_bytes.saturating_add(size_bytes);
        oldest_timestamp_ms =
            Some(oldest_timestamp_ms.map_or(timestamp_ms, |oldest| oldest.min(timestamp_ms)));
    }
    result.oldest_timestamp_ms = oldest_timestamp_ms.unwrap_or(0);
    result
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CacheInfo {
    pub app_cache_bytes: u64,
    pub app_cache_files: u64,
    pub external_cache_bytes: u64,
    pub external_cache_files: u64,
}

impl CacheInfo {
    #[inline]
    pub fn total_bytes(self) -> u64 {
        self.app_cache_bytes
            .saturating_add(self.external_cache_bytes)
    }

    #[inline]
    pub fn total_files(self) -> u64 {
        self.app_cache_files
            .saturating_add(self.external_cache_files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        uri: &str,
        size_bytes: u64,
        location: &str,
        volume: StorageVolume,
        category: MediaCategory,
    ) -> MediaFileRecord {
        MediaFileRecord {
            uri: uri.to_owned(),
            name: format!("{uri}.bin"),
            location: location.to_owned(),
            volume,
            size_bytes,
            modified_time_ms: 123,
            category,
        }
    }

    #[test]
    fn large_file_filter_applies_inclusive_threshold_and_descending_order() {
        let scope = LargeFileScope {
            threshold_bytes: 100,
            ..LargeFileScope::default()
        };
        let files = filter_large_files(
            [
                record(
                    "small",
                    99,
                    "DCIM/",
                    StorageVolume::Internal,
                    MediaCategory::Image,
                ),
                record(
                    "at-limit",
                    100,
                    "DCIM/",
                    StorageVolume::Internal,
                    MediaCategory::Image,
                ),
                record(
                    "large",
                    200,
                    "Movies/",
                    StorageVolume::Removable,
                    MediaCategory::Video,
                ),
            ],
            scope,
        );

        assert_eq!(
            files
                .iter()
                .map(|file| file.uri.as_str())
                .collect::<Vec<_>>(),
            ["large", "at-limit"]
        );
    }

    #[test]
    fn large_file_filter_uses_volume_identity_not_display_path() {
        let scope = LargeFileScope {
            include_images: true,
            include_videos: false,
            include_audio: false,
            include_internal: false,
            include_sd_card: true,
            threshold_bytes: 1,
        };
        let files = filter_large_files(
            [
                // The same display path can exist on either volume.
                record(
                    "removable",
                    10,
                    "/sdcard/DCIM/",
                    StorageVolume::Removable,
                    MediaCategory::Image,
                ),
                record(
                    "internal",
                    20,
                    "/sdcard/DCIM/",
                    StorageVolume::Internal,
                    MediaCategory::Image,
                ),
                record(
                    "unknown",
                    30,
                    "DCIM/",
                    StorageVolume::Unknown,
                    MediaCategory::Image,
                ),
            ],
            scope,
        );

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].uri, "removable");
    }

    #[test]
    fn unknown_volume_is_included_only_when_both_volume_scopes_are_enabled() {
        let unknown = record(
            "unknown",
            50,
            "DCIM/",
            StorageVolume::Unknown,
            MediaCategory::Image,
        );
        let included = filter_large_files(
            [unknown.clone()],
            LargeFileScope {
                threshold_bytes: 1,
                ..LargeFileScope::default()
            },
        );
        let excluded = filter_large_files(
            [unknown],
            LargeFileScope {
                include_internal: false,
                threshold_bytes: 1,
                ..LargeFileScope::default()
            },
        );
        assert_eq!(included.len(), 1);
        assert!(excluded.is_empty());
    }

    #[test]
    fn duplicate_uris_are_emitted_once_and_empty_scopes_return_nothing() {
        let file = record(
            "same",
            50,
            "/sdcard/DCIM/",
            StorageVolume::Removable,
            MediaCategory::Image,
        );
        let files = filter_large_files(
            [file.clone(), file],
            LargeFileScope {
                threshold_bytes: 1,
                ..LargeFileScope::default()
            },
        );
        assert_eq!(files.len(), 1);

        let empty = filter_large_files(
            [record(
                "x",
                50,
                "DCIM/",
                StorageVolume::Internal,
                MediaCategory::Image,
            )],
            LargeFileScope {
                include_images: false,
                include_videos: false,
                include_audio: false,
                ..LargeFileScope::default()
            },
        );
        assert!(empty.is_empty());
    }

    #[test]
    fn equal_size_large_files_preserve_input_order() {
        let files = filter_large_files(
            [
                record(
                    "z-first",
                    100,
                    "DCIM/",
                    StorageVolume::Internal,
                    MediaCategory::Image,
                ),
                record(
                    "a-second",
                    100,
                    "DCIM/",
                    StorageVolume::Internal,
                    MediaCategory::Image,
                ),
            ],
            LargeFileScope {
                threshold_bytes: 1,
                ..LargeFileScope::default()
            },
        );
        assert_eq!(
            files
                .iter()
                .map(|file| file.uri.as_str())
                .collect::<Vec<_>>(),
            ["z-first", "a-second"]
        );
    }

    #[test]
    fn download_summary_matches_kotlin_minimum_timestamp_and_saturates() {
        let summary = summarize_downloads([(10, 3_000), (u64::MAX, 2_000), (5, 0)]);
        assert_eq!(summary.count, 3);
        assert_eq!(summary.total_bytes, u64::MAX);
        assert_eq!(summary.oldest_timestamp_ms, 0);
    }

    #[test]
    fn empty_download_summary_is_zeroed() {
        assert_eq!(summarize_downloads([]), DownloadsInfo::default());
    }

    #[test]
    fn cache_totals_saturate() {
        let cache = CacheInfo {
            app_cache_bytes: u64::MAX,
            app_cache_files: 2,
            external_cache_bytes: 1,
            external_cache_files: 3,
        };
        assert_eq!(cache.total_bytes(), u64::MAX);
        assert_eq!(cache.total_files(), 5);
    }
}
