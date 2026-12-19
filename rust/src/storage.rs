//! Compact, allocation-light aggregation of storage category measurements.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum StorageCategory {
    Apps = 0,
    Cache = 1,
    Media = 2,
    Downloads = 3,
    Other = 4,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StorageTotals {
    pub apps_bytes: u64,
    pub cache_bytes: u64,
    pub media_bytes: u64,
    pub downloads_bytes: u64,
    pub other_bytes: u64,
}

impl StorageTotals {
    #[inline]
    pub fn add(&mut self, category: StorageCategory, bytes: u64) {
        let slot = match category {
            StorageCategory::Apps => &mut self.apps_bytes,
            StorageCategory::Cache => &mut self.cache_bytes,
            StorageCategory::Media => &mut self.media_bytes,
            StorageCategory::Downloads => &mut self.downloads_bytes,
            StorageCategory::Other => &mut self.other_bytes,
        };
        *slot = slot.saturating_add(bytes);
    }

    #[inline]
    pub fn total_bytes(&self) -> u64 {
        self.apps_bytes
            .saturating_add(self.cache_bytes)
            .saturating_add(self.media_bytes)
            .saturating_add(self.downloads_bytes)
            .saturating_add(self.other_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_totals_saturate_instead_of_overflowing() {
        let mut totals = StorageTotals::default();
        totals.add(StorageCategory::Apps, u64::MAX);
        totals.add(StorageCategory::Apps, 1);
        totals.add(StorageCategory::Media, 10);
        assert_eq!(totals.apps_bytes, u64::MAX);
        assert_eq!(totals.total_bytes(), u64::MAX);
    }
}
