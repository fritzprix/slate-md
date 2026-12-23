use super::folder_menu::resolve_new_file_name;
use super::zoom_viewer::zoom_step;

#[test]
fn zoom_steps_in_twenty_five_percent_increments() {
    assert_eq!(zoom_step(100, 1), 125);
    assert_eq!(zoom_step(100, -1), 75);
}

#[test]
fn zoom_clamps_at_both_bounds() {
    assert_eq!(zoom_step(400, 1), 400);
    assert_eq!(zoom_step(390, 1), 400);
    assert_eq!(zoom_step(25, -1), 25);
    assert_eq!(zoom_step(30, -1), 25);
}

// ----- issue #66: inline new-file name resolution -----

#[test]
fn new_file_name_appends_md_when_the_extension_is_missing() {
    assert_eq!(resolve_new_file_name("notes").as_deref(), Some("notes.md"));
    assert_eq!(resolve_new_file_name("weekly report").as_deref(), Some("weekly report.md"));
    // Surrounding whitespace never reaches the file name.
    assert_eq!(resolve_new_file_name("  spaced  ").as_deref(), Some("spaced.md"));
}

#[test]
fn new_file_name_keeps_existing_extensions_and_separators() {
    assert_eq!(resolve_new_file_name("notes.md").as_deref(), Some("notes.md"));
    assert_eq!(resolve_new_file_name("notes.markdown").as_deref(), Some("notes.markdown"));
    // A separator is kept: finish_new_file creates the intermediate
    // folders for the nested name.
    assert_eq!(resolve_new_file_name("sub/nested").as_deref(), Some("sub/nested.md"));
}

#[test]
fn new_file_name_cancels_on_empty_input() {
    assert_eq!(resolve_new_file_name(""), None);
    assert_eq!(resolve_new_file_name("   \t "), None);
}