//! Pure duplicate-candidate preparation. Android supplies MediaStore rows and
//! streams; this module performs deterministic, allocation-conscious grouping.

use std::collections::HashMap;

const COPY_WORDS: &[&str] = &[
    "copy",
    "copie",
    "kopie",
    "kopia",
    "kopi",
    "kopio",
    "kopya",
    "copia",
    "cópia",
    "másolat",
    "копия",
    "копія",
    "副本",
    "复制",
    "複製",
    "コピー",
    "사본",
    "αντίγραφο",
    "עותק",
];
const OF_WORDS: &[&str] = &["of", "von", "de", "di", "van", "av", "af"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateInput {
    pub canonical_key: String,
    pub name: String,
    pub size_bytes: u64,
    pub location: String,
    pub modified_time_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateGroup {
    /// Indices into the original input slice, in deterministic encounter order.
    pub file_indices: Vec<usize>,
    pub size_bytes: u64,
    pub normalized_stem: String,
    pub extension: String,
}

fn split_name(name: &str) -> (String, String) {
    let lower = name.to_lowercase();
    match lower.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < lower.len() => {
            (lower[..dot].to_owned(), lower[dot + 1..].to_owned())
        }
        _ => (lower, String::new()),
    }
}

fn trim_separators(value: &str) -> &str {
    value.trim_end_matches(|c: char| c.is_whitespace() || "._-".contains(c))
}

fn strip_numeric_suffix(value: &str) -> &str {
    let bytes = value.as_bytes();
    let Some(&close) = bytes.last() else {
        return value;
    };
    if !matches!(close, b')' | b']') {
        return value;
    }

    let digit_end = bytes.len() - 1;
    let mut digit_start = digit_end;
    while digit_start > 0 && bytes[digit_start - 1].is_ascii_digit() {
        digit_start -= 1;
    }
    let digits = digit_end - digit_start;
    if !(1..=3).contains(&digits) || digit_start == 0 {
        return value;
    }

    // Kotlin's reference regex accepts either opening bracket and either
    // closing bracket independently, so preserve that exact behavior.
    if !matches!(bytes[digit_start - 1], b'(' | b'[') {
        return value;
    }
    trim_separators(&value[..digit_start - 1])
}

fn strip_copy_prefix(value: &str) -> &str {
    for word in COPY_WORDS {
        let Some(after_word) = value.strip_prefix(word) else {
            continue;
        };
        let rest = if after_word.starts_with('(') {
            let Some(close) = after_word.find(')') else {
                continue;
            };
            let digits = &after_word[1..close];
            if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                continue;
            }
            let tail = &after_word[close + 1..];
            if tail.is_empty()
                || !tail.starts_with(|c: char| c.is_whitespace() || "._-".contains(c))
            {
                continue;
            }
            tail.trim_start_matches(|c: char| c.is_whitespace() || "._-".contains(c))
        } else if after_word
            .chars()
            .next()
            .is_some_and(|c: char| c.is_whitespace() || "._-".contains(c))
        {
            after_word.trim_start_matches(|c: char| c.is_whitespace() || "._-".contains(c))
        } else {
            continue;
        };
        let rest = strip_leading_number(rest)
            .trim_start_matches(|c: char| c.is_whitespace() || "._-".contains(c));
        for connector in OF_WORDS {
            if let Some(after) = rest.strip_prefix(connector) {
                if after
                    .chars()
                    .next()
                    .is_some_and(|c: char| c.is_whitespace() || "._-".contains(c))
                {
                    let result =
                        after.trim_start_matches(|c: char| c.is_whitespace() || "._-".contains(c));
                    if !result.is_empty() {
                        return result;
                    }
                }
            }
        }
        if !rest.is_empty() {
            return rest;
        }
    }
    value
}

fn strip_leading_number(value: &str) -> &str {
    if let Some(open) = value.strip_prefix('(') {
        if let Some(end) = open.find(')') {
            let digits = &open[..end];
            if !digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit())
            {
                return &open[end + 1..];
            }
        }
    }
    let end = value.bytes().take_while(|b| b.is_ascii_digit()).count();
    if end > 0
        && end <= 3
        && value
            .as_bytes()
            .get(end)
            .is_some_and(|b| b.is_ascii_whitespace())
    {
        &value[end..]
    } else {
        value
    }
}

fn strip_copy_suffix(value: &str) -> &str {
    // Mirrors Kotlin's SUFFIX_COPY regex, including an optional numeric suffix.
    let mut marker_end = value.len();
    let mut suffix = value;
    if suffix.ends_with(')') {
        suffix = &suffix[..suffix.len() - 1];
        marker_end = suffix.len();
    }
    let bytes = suffix.as_bytes();
    let mut digit_start = bytes.len();
    while digit_start > 0 && bytes[digit_start - 1].is_ascii_digit() {
        digit_start -= 1;
    }
    let digits = bytes.len() - digit_start;
    if (1..=3).contains(&digits) {
        marker_end = digit_start;
        if marker_end > 0 && bytes[marker_end - 1] == b'(' {
            marker_end -= 1;
        }
    } else if marker_end != value.len() {
        return value;
    }
    let marker_prefix = trim_separators(&value[..marker_end]);
    for word in COPY_WORDS {
        if let Some(prefix) = marker_prefix.strip_suffix(word) {
            if prefix
                .chars()
                .last()
                .is_some_and(|c: char| c.is_whitespace() || "._-".contains(c))
            {
                let prefix = trim_separators(prefix);
                if !prefix.is_empty() {
                    return prefix;
                }
            }
        }
    }
    value
}
pub fn normalize_strong_stem(stem: &str) -> String {
    let mut current = stem.to_lowercase();
    for _ in 0..4 {
        let before = current.clone();
        let value = strip_copy_prefix(&current);
        let value = strip_numeric_suffix(value);
        let value = strip_copy_suffix(value);
        current = trim_separators(value).trim().to_owned();
        if current == before {
            break;
        }
    }
    if current.is_empty() {
        stem.to_lowercase()
    } else {
        current
    }
}

pub fn normalize_weak_stem(strong: &str) -> String {
    let bytes = strong.as_bytes();
    if bytes.len() >= 3 {
        let mut i = bytes.len();
        while i > 0 && bytes[i - 1].is_ascii_digit() {
            i -= 1;
        }
        let digits = bytes.len() - i;
        if (1..=2).contains(&digits) && i > 0 && matches!(bytes[i - 1], b'-' | b'_') && i > 1 {
            return strong[..i - 1]
                .trim_end_matches(['.', '_', '-', ' '])
                .to_owned();
        }
    }
    strong.to_owned()
}

fn compare_utf16(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

fn location_rank(location: &str) -> u8 {
    let p = format!(
        "/{}/",
        location.to_lowercase().replace('\\', "/").trim_matches('/')
    );
    if p.contains("/dcim/camera/") {
        0
    } else if p.contains("/whatsapp") || p.contains("/telegram") || p.contains("/signal") {
        9
    } else if p.contains("/dcim/") {
        1
    } else if p.contains("/pictures/") {
        2
    } else if p.contains("/movies/") {
        3
    } else if p.contains("/music/") {
        4
    } else if p.contains("/download/") || p.contains("/downloads/") {
        8
    } else {
        5
    }
}

/// Groups only same-size, same-extension candidates. This does not establish
/// duplication: callers must fingerprint and fully hash large-file matches.
pub fn build_candidate_groups(
    files: &[DuplicateInput],
    min_size_bytes: u64,
) -> Vec<CandidateGroup> {
    let min_size = min_size_bytes.max(64);
    let mut seen = HashMap::<String, usize>::with_capacity(files.len());
    let mut entries = Vec::with_capacity(files.len());

    for (index, file) in files.iter().enumerate() {
        if file.size_bytes < min_size || file.name.is_empty() || file.name.starts_with('.') {
            continue;
        }
        if seen.contains_key(&file.canonical_key) {
            continue;
        }
        seen.insert(file.canonical_key.clone(), index);
        let (stem, extension) = split_name(&file.name);
        let strong = normalize_strong_stem(&stem);
        let weak = normalize_weak_stem(&strong);
        entries.push((
            index,
            file.size_bytes,
            stem,
            extension,
            strong,
            weak,
            location_rank(&file.location),
        ));
    }

    let mut keys = HashMap::<String, usize>::with_capacity(entries.len());
    let mut groups: Vec<Vec<usize>> = Vec::with_capacity(entries.len());
    for (entry_pos, entry) in entries.iter().enumerate() {
        let key = format!("{}|{}|{}", entry.1, entry.4, entry.3);
        let group_pos = *keys.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[group_pos].push(entry_pos);
    }

    // Weak suffixes such as "photo-1.jpg" join only if an unmarked "photo"
    // exists in the same size/extension strong-key group.
    //
    // Track current group membership by raw stem so each move updates counts
    // in O(1) average time instead of repeatedly scanning and retaining vectors.
    let mut group_raw_stem_counts = HashMap::<(usize, &str), usize>::with_capacity(entries.len());
    let mut entry_group = vec![0usize; entries.len()];

    for (group_pos, group) in groups.iter().enumerate() {
        for &entry_pos in group {
            entry_group[entry_pos] = group_pos;
            *group_raw_stem_counts
                .entry((group_pos, entries[entry_pos].2.as_str()))
                .or_insert(0) += 1;
        }
    }

    for entry_pos in 0..entries.len() {
        let entry = &entries[entry_pos];
        if entry.5 == entry.4 {
            continue;
        }
        let weak_key = format!("{}|{}|{}", entry.1, entry.5, entry.3);
        let Some(&target_pos) = keys.get(&weak_key) else {
            continue;
        };
        let has_unmarked = group_raw_stem_counts
            .get(&(target_pos, entry.5.as_str()))
            .copied()
            .unwrap_or(0)
            > 0;
        if !has_unmarked {
            continue;
        }

        let source_pos = entry_group[entry_pos];
        if source_pos == target_pos {
            continue;
        }

        let source_stem = entry.2.as_str();
        let source_key = (source_pos, source_stem);
        let source_count = group_raw_stem_counts
            .get_mut(&source_key)
            .expect("entry must be present in its current group");
        *source_count -= 1;
        if *source_count == 0 {
            group_raw_stem_counts.remove(&source_key);
        }

        *group_raw_stem_counts
            .entry((target_pos, source_stem))
            .or_insert(0) += 1;
        entry_group[entry_pos] = target_pos;
    }

    // Rebuild buckets once after reassignment. This avoids an O(n) retain for
    // every weak-suffix member while keeping deterministic entry ordering.
    let mut reassigned_groups: Vec<Vec<usize>> = (0..groups.len()).map(|_| Vec::new()).collect();
    for (entry_pos, group_pos) in entry_group.into_iter().enumerate() {
        reassigned_groups[group_pos].push(entry_pos);
    }
    let groups = reassigned_groups;

    let mut output = Vec::new();
    for group in groups {
        if group.len() < 2 {
            continue;
        }
        let mut ordered = group;
        ordered.sort_by(|&a, &b| {
            let ea = &entries[a];
            let eb = &entries[b];
            (ea.5 != ea.2)
                .cmp(&(eb.5 != eb.2))
                .then_with(|| ea.6.cmp(&eb.6))
                .then_with(|| {
                    files[ea.0]
                        .modified_time_ms
                        .cmp(&files[eb.0].modified_time_ms)
                })
                .then_with(|| {
                    ea.2.encode_utf16()
                        .count()
                        .cmp(&eb.2.encode_utf16().count())
                })
                .then_with(|| compare_utf16(&ea.2, &eb.2))
                .then_with(|| {
                    compare_utf16(&files[ea.0].location, &files[eb.0].location)
                })
        });
        let first = &entries[ordered[0]];
        output.push(CandidateGroup {
            file_indices: ordered.iter().map(|&i| entries[i].0).collect(),
            size_bytes: first.1,
            normalized_stem: first.4.clone(),
            extension: first.3.clone(),
        });
    }
    output.sort_by(|a, b| {
        let wa = a
            .size_bytes
            .saturating_mul(a.file_indices.len().saturating_sub(1) as u64);
        let wb = b
            .size_bytes
            .saturating_mul(b.file_indices.len().saturating_sub(1) as u64);
        wb.cmp(&wa).then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(key: &str, name: &str, size: u64) -> DuplicateInput {
        DuplicateInput {
            canonical_key: key.into(),
            name: name.into(),
            size_bytes: size,
            location: "DCIM/Camera".into(),
            modified_time_ms: 1,
        }
    }

    #[test]
    fn groups_copy_names_but_requires_equal_sizes_and_extensions() {
        let input = vec![
            file("a", "holiday.jpg", 1000),
            file("b", "holiday copy.jpg", 1000),
            file("c", "holiday (2).jpg", 1000),
            file("d", "holiday.png", 1000),
            file("e", "holiday.jpg", 2000),
        ];
        let groups = build_candidate_groups(&input, 64);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].file_indices, vec![0, 2, 1]);
    }

    #[test]
    fn weak_number_suffix_requires_original() {
        let input = vec![file("a", "photo.jpg", 500), file("b", "photo-1.jpg", 500)];
        let groups = build_candidate_groups(&input, 64);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].file_indices.len(), 2);
    }

    #[test]
    fn different_size_same_name_is_not_candidate_duplicate() {
        let input = vec![file("a", "same.mp4", 100), file("b", "same.mp4", 101)];
        assert!(build_candidate_groups(&input, 64).is_empty());
    }

    #[test]
    fn ignores_hidden_and_too_small_files() {
        let input = vec![file("a", ".thumb.jpg", 500), file("b", "tiny.jpg", 20)];
        assert!(build_candidate_groups(&input, 64).is_empty());
    }

    #[test]
    fn copy_word_must_be_a_real_prefix_marker() {
        assert_eq!(normalize_strong_stem("copy holiday"), "holiday");
        assert_eq!(normalize_strong_stem("copy (2) holiday"), "holiday");
        assert_eq!(normalize_strong_stem("copycat"), "copycat");
        assert_eq!(normalize_strong_stem("copyright"), "copyright");
        assert_eq!(normalize_strong_stem("holidaycopy"), "holidaycopy");
        assert_eq!(normalize_strong_stem("holiday copy (2)"), "holiday");
    }

    #[test]
    fn weak_number_without_original_is_not_merged() {
        let input = vec![file("a", "photo-1.jpg", 500), file("b", "photo-2.jpg", 500)];
        assert!(build_candidate_groups(&input, 64).is_empty());
    }
    #[test]
    fn weak_suffix_membership_is_preserved_for_chained_suffixes() {
        let input = vec![
            file("base", "photo.jpg", 500),
            file("weak", "photo-1.jpg", 500),
            file("chain", "photo-1-2.jpg", 500),
        ];

        let groups = build_candidate_groups(&input, 64);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].file_indices, vec![0, 1]);
    }

    #[test]
    fn large_weak_suffix_buckets_merge_all_members() {
        let mut input = Vec::with_capacity(4_000);
        for index in 0..2_000 {
            input.push(file(&format!("base-{index}"), "photo.jpg", 500));
        }
        for index in 0..2_000 {
            input.push(file(&format!("copy-{index}"), "photo-1.jpg", 500));
        }

        let groups = build_candidate_groups(&input, 64);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].file_indices.len(), 4_000);
        assert_eq!(
            &groups[0].file_indices[..2_000],
            &(0..2_000).collect::<Vec<_>>()
        );
    }
}
