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

#[test]
fn weak_numeric_suffix_joins_only_when_an_unmarked_original_exists() {
    assert_eq!(
        candidate_indices(&["photo.jpg", "photo-1.jpg"]),
        vec![vec![0, 1]]
    );
    assert!(candidate_indices(&["photo-1.jpg", "photo-2.jpg"]).is_empty());
}

#[test]
fn weak_suffix_reassignment_preserves_kotlin_sequential_eligibility() {
    assert_eq!(
        candidate_indices(&["photo.jpg", "photo-1.jpg", "photo-1-2.jpg"]),
        vec![vec![0, 1]]
    );
}

#[test]
fn candidate_file_order_matches_kotlin_filename_tiebreakers() {
    let mut first = file("first", "photo copy 3.jpg", 4096);
    first.modified_time_ms = 10;
    let mut second = file("second", "photo copy 2.jpg", 4096);
    second.modified_time_ms = 10;

    let groups = build_candidate_groups(&[first, second], 64);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].file_indices, vec![1, 0]);
}

#[test]
fn candidate_file_order_prefers_camera_location_after_marker_and_time() {
    let mut download = file("download", "photo copy.jpg", 4096);
    download.location = "Download".to_owned();
    let mut camera = file("camera", "photo (2).jpg", 4096);
    camera.location = "DCIM/Camera".to_owned();

    let groups = build_candidate_groups(&[download, camera], 64);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].file_indices, vec![1, 0]);
}

#[test]
fn candidate_file_order_prefers_unmarked_original_before_location_rank() {
    let mut original = file("original", "photo.jpg", 4096);
    original.location = "Download".to_owned();
    let mut marked = file("marked", "photo (2).jpg", 4096);
    marked.location = "DCIM/Camera".to_owned();

    let groups = build_candidate_groups(&[original, marked], 64);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].file_indices, vec![0, 1]);
}

#[test]
fn candidate_file_order_matches_kotlin_pictures_before_messenger_rank() {
    let mut messenger = file("messenger", "photo copy.jpg", 4096);
    messenger.location = "DCIM/WhatsApp/Images".to_owned();
    let mut pictures = file("pictures", "photo (2).jpg", 4096);
    pictures.location = "Pictures".to_owned();

    let groups = build_candidate_groups(&[messenger, pictures], 64);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].file_indices, vec![1, 0]);
}

#[test]
fn candidate_file_order_keeps_camera_ahead_of_messenger_folders() {
    let mut messenger = file("messenger", "photo copy.jpg", 4096);
    messenger.location = "DCIM/WhatsApp/Images".to_owned();
    let mut camera = file("camera", "photo (2).jpg", 4096);
    camera.location = "DCIM/Camera".to_owned();

    let groups = build_candidate_groups(&[messenger, camera], 64);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].file_indices, vec![1, 0]);
}

#[test]
fn candidate_file_order_uses_kotlin_utf16_location_comparison() {
    let mut supplementary = file("supplementary", "photo.jpg", 4096);
    supplementary.location = "Pictures/\u{10000}".to_owned();
    let mut bmp_private_use = file("bmp-private", "photo.jpg", 4096);
    bmp_private_use.location = "Pictures/\u{e000}".to_owned();

    let groups = build_candidate_groups(&[supplementary, bmp_private_use], 64);

    assert_eq!(groups.len(), 1);
    // Kotlin String.compareTo compares UTF-16 code units: D800 sorts before E000.
    assert_eq!(groups[0].file_indices, vec![0, 1]);
}

#[test]
fn candidate_grouping_rejects_blank_and_hidden_names() {
    let files = vec![
        file("blank-a", "   ", 4096),
        file("blank-b", "\t\n", 4096),
        file("hidden", ".photo.jpg", 4096),
        file("valid-a", "photo.jpg", 4096),
        file("valid-b", "photo copy.jpg", 4096),
    ];

    let groups = build_candidate_groups(&files, 64);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].file_indices, vec![3, 4]);
}
