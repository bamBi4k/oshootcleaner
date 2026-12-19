//! Deterministic sorting and search helpers for analysis result lists.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnalysisSort {
    #[default]
    SizeDesc,
    SizeAsc,
    Name,
    Date,
}

impl AnalysisSort {
    pub fn from_id(id: Option<&str>) -> Self {
        match id {
            Some("size_asc") => Self::SizeAsc,
            Some("name") => Self::Name,
            Some("date") => Self::Date,
            _ => Self::SizeDesc,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::SizeDesc => "size_desc",
            Self::SizeAsc => "size_asc",
            Self::Name => "name",
            Self::Date => "date",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortableFile {
    pub name: String,
    pub size_bytes: u64,
    pub modified_time_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortableDuplicateGroup {
    pub name: String,
    pub wasted_bytes: u64,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortableUnusedApp {
    pub label: String,
    pub package_name: String,
    pub last_used_ms: u64,
}

pub fn sort_files(files: &mut [SortableFile], mode: AnalysisSort) {
    match mode {
        AnalysisSort::SizeDesc => files.sort_by_key(|a| std::cmp::Reverse(a.size_bytes)),
        AnalysisSort::SizeAsc => files.sort_by_key(|a| a.size_bytes),
        AnalysisSort::Name => files.sort_by_key(|a| a.name.to_lowercase()),
        AnalysisSort::Date => {}
    }
}

pub fn sort_duplicate_groups(groups: &mut [SortableDuplicateGroup], mode: AnalysisSort) {
    match mode {
        AnalysisSort::SizeDesc => groups.sort_by_key(|a| std::cmp::Reverse(a.wasted_bytes)),
        AnalysisSort::SizeAsc => groups.sort_by_key(|a| a.wasted_bytes),
        AnalysisSort::Name => groups.sort_by_key(|a| a.name.to_lowercase()),
        AnalysisSort::Date => {}
    }
}

pub fn sort_unused_apps(apps: &mut [SortableUnusedApp], mode: AnalysisSort) {
    match mode {
        AnalysisSort::SizeDesc | AnalysisSort::Date => apps.sort_by_key(|a| a.last_used_ms),
        AnalysisSort::SizeAsc => apps.sort_by_key(|a| std::cmp::Reverse(a.last_used_ms)),
        AnalysisSort::Name => apps.sort_by_key(|a| a.label.to_lowercase()),
    }
}

pub fn matches_search(value: &str, query: &str) -> bool {
    query.trim().is_empty() || value.to_lowercase().contains(&query.to_lowercase())
}

pub fn matches_app_search(label: &str, package_name: &str, query: &str) -> bool {
    query.trim().is_empty()
        || label.to_lowercase().contains(&query.to_lowercase())
        || package_name.to_lowercase().contains(&query.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_ids_default_and_round_trip() {
        for mode in [
            AnalysisSort::SizeDesc,
            AnalysisSort::SizeAsc,
            AnalysisSort::Name,
            AnalysisSort::Date,
        ] {
            assert_eq!(AnalysisSort::from_id(Some(mode.id())), mode);
        }
        assert_eq!(AnalysisSort::from_id(None), AnalysisSort::SizeDesc);
        assert_eq!(
            AnalysisSort::from_id(Some("unknown")),
            AnalysisSort::SizeDesc
        );
    }

    #[test]
    fn sorting_matches_kotlin_modes() {
        let mut apps = vec![
            SortableUnusedApp {
                label: "Zed".into(),
                package_name: "z".into(),
                last_used_ms: 10,
            },
            SortableUnusedApp {
                label: "Alpha".into(),
                package_name: "a".into(),
                last_used_ms: 20,
            },
        ];
        sort_unused_apps(&mut apps, AnalysisSort::SizeDesc);
        assert_eq!(apps[0].package_name, "z");
        sort_unused_apps(&mut apps, AnalysisSort::SizeAsc);
        assert_eq!(apps[0].package_name, "a");
        sort_unused_apps(&mut apps, AnalysisSort::Name);
        assert_eq!(apps[0].label, "Alpha");
    }

    #[test]
    fn search_is_case_insensitive_and_empty_matches_all() {
        assert!(matches_search("Holiday.JPG", "holiday"));
        assert!(matches_app_search("My Bank", "de.example.bank", "EXAMPLE"));
        assert!(matches_search("anything", "  "));
    }
}
