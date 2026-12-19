use ohshootcleaner_core::duplicates::{
    build_candidate_groups, normalize_strong_stem, DuplicateInput,
};

fn file(key: &str, name: &str, size_bytes: u64) -> DuplicateInput {
    DuplicateInput {
        canonical_key: key.to_owned(),
        name: name.to_owned(),
        size_bytes,
        location: "DCIM/Camera".to_owned(),
        modified_time_ms: 1,
    }
}

fn candidate_indices(names: &[&str]) -> Vec<Vec<usize>> {
    let files = names
        .iter()
        .enumerate()
        .map(|(index, name)| file(&format!("uri-{index}"), name, 4096))
        .collect::<Vec<_>>();
    build_candidate_groups(&files, 64)
        .into_iter()
        .map(|group| group.file_indices)
        .collect()
}

#[test]
fn kotlin_copy_suffix_number_forms_normalize_identically() {
    for (input, expected) in [
        ("holiday copy 2", "holiday"),
        ("holiday copy(2)", "holiday"),
        ("holiday copy-2", "holiday"),
        ("holiday copy_2", "holiday"),
        ("holiday copy 123", "holiday"),
        ("holiday copy 1234", "holiday copy 1234"),
    ] {
        assert_eq!(normalize_strong_stem(input), expected, "{input}");
    }
}

#[test]
fn kotlin_numeric_suffix_regex_accepts_independent_bracket_types() {
    assert_eq!(normalize_strong_stem("holiday (2]"), "holiday");
    assert_eq!(normalize_strong_stem("holiday [2)"), "holiday");
}

#[test]
fn copy_marker_suffix_variants_form_the_same_candidate_group() {
    assert_eq!(
        candidate_indices(&["holiday.jpg", "holiday copy 2.jpg"]),
        vec![vec![0, 1]]
    );
    assert_eq!(
        candidate_indices(&["holiday.jpg", "holiday copy(2).jpg"]),
        vec![vec![0, 1]]
    );
    assert_eq!(
        candidate_indices(&["holiday.jpg", "holiday copy-2.jpg"]),
        vec![vec![0, 1]]
    );
}

#[test]
fn candidate_grouping_deduplicates_canonical_identity_and_ignores_case() {
    let files = vec![
        file("same-uri", "Holiday.JPG", 4096),
        file("same-uri", "holiday copy.jpg", 4096),
        file("other-uri", "holiday copy.jpg", 4096),
    ];
    let groups = build_candidate_groups(&files, 64);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].file_indices, vec![0, 2]);
}

#[test]
fn candidate_grouping_enforces_minimum_size_and_extension() {
    let files = vec![
        file("a", "holiday.jpg", 4096),
        file("b", "holiday copy.jpg", 4096),
        file("c", "holiday.png", 4096),
        file("d", "holiday (2).jpg", 63),
    ];
    let groups = build_candidate_groups(&files, 64);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].file_indices, vec![0, 1]);
}
