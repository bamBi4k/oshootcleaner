//! Pure storage breakdown arithmetic with saturating totals.

use crate::storage::StorageTotals;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageBreakdown {
    pub apps_bytes: u64,
    pub cache_bytes: u64,
    pub photos_videos_bytes: u64,
    pub downloads_bytes: u64,
    pub other_bytes: u64,
    pub has_usage_access: bool,
    pub has_media_access: bool,
}

/// Calculates the remainder without underflow when source totals overlap or
/// Android reports inconsistent values. Access flags remain explicit.
pub fn calculate_storage_breakdown(
    total_used_bytes: u64,
    totals: StorageTotals,
    has_usage_access: bool,
    has_media_access: bool,
) -> StorageBreakdown {
    let accounted = totals
        .apps_bytes
        .saturating_add(totals.cache_bytes)
        .saturating_add(totals.media_bytes)
        .saturating_add(totals.downloads_bytes);
    StorageBreakdown {
        apps_bytes: totals.apps_bytes,
        cache_bytes: totals.cache_bytes,
        photos_videos_bytes: totals.media_bytes,
        downloads_bytes: totals.downloads_bytes,
        other_bytes: total_used_bytes.saturating_sub(accounted),
        has_usage_access,
        has_media_access,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakdown_keeps_access_state_and_remainder() {
        let totals = StorageTotals {
            apps_bytes: 100,
            cache_bytes: 20,
            media_bytes: 30,
            downloads_bytes: 10,
            other_bytes: 999,
        };
        let result = calculate_storage_breakdown(200, totals, true, false);
        assert_eq!(result.other_bytes, 40);
        assert!(result.has_usage_access);
        assert!(!result.has_media_access);
    }

    #[test]
    fn inconsistent_source_totals_never_underflow() {
        let totals = StorageTotals {
            apps_bytes: u64::MAX,
            ..StorageTotals::default()
        };
        let result = calculate_storage_breakdown(100, totals, false, false);
        assert_eq!(result.other_bytes, 0);
    }
}
