//! Unit tests for the pure motion core (issue #233): moved verbatim
//! from the `#[cfg(test)] mod tests` block of the `vim_mode` module
//! root (dedented one indent level to sit at module top level).

use super::motion::is_word_char;
use super::*;

const FIXTURE: &str = "hello world\nsecond line\nthird";
//  0123456789 (0-based, per line:
//  line 0: "hello world"  0..11, \n at 11
//  line 1: "second line"  12..23, \n at 23
//  line 2: "third"        24..29

#[test]
fn line_bounds_split_the_fixture() {
    assert_eq!(line_start(FIXTURE, 0), 0);
    assert_eq!(line_end(FIXTURE, 0), 11);
    assert_eq!(line_start(FIXTURE, 13), 12);
    assert_eq!(line_end(FIXTURE, 13), 23);
    assert_eq!(line_start(FIXTURE, 28), 24);
    assert_eq!(line_end(FIXTURE, 28), 29);
}

#[test]
fn next_word_start_skips_runs() {
    assert_eq!(next_word_start(FIXTURE, 0), 6);
    assert_eq!(next_word_start(FIXTURE, 6), 12);
    assert_eq!(next_word_start(FIXTURE, 12), 19);
    assert_eq!(next_word_start(FIXTURE, 18), 19);
    // From mid-word it still lands on the next word's start.
    assert_eq!(next_word_start(FIXTURE, 2), 6);
    // From the separator it lands on the next word's start.
    assert_eq!(next_word_start(FIXTURE, 5), 6);
    // At EOF it stays.
    assert_eq!(next_word_start(FIXTURE, 29), 29);
}

#[test]
fn prev_word_start_matches_vim_boundaries() {
    // From a word's end → that word's start.
    assert_eq!(prev_word_start(FIXTURE, 11), 6);
    // From a word's start → the previous word's start.
    assert_eq!(prev_word_start(FIXTURE, 6), 0);
    assert_eq!(prev_word_start(FIXTURE, 0), 0);
    // From a separator → the previous word's start.
    assert_eq!(prev_word_start(FIXTURE, 18), 12);
    assert_eq!(prev_word_start(FIXTURE, 23), 19);
}

#[test]
fn next_word_end_lands_on_word_last_chars() {
    assert_eq!(next_word_end(FIXTURE, 0), 4);
    assert_eq!(next_word_end(FIXTURE, 5), 10);
    // At the current word's last character → the next word's end.
    assert_eq!(next_word_end(FIXTURE, 10), 17);
    // From a separator → the next word's end.
    assert_eq!(next_word_end(FIXTURE, 11), 17);
    assert_eq!(next_word_end(FIXTURE, 18), 22);
    // At EOF (no word ahead) it stays.
    assert_eq!(next_word_end(FIXTURE, 29), 29);
}

#[test]
fn vertical_motions_keep_the_column_and_clamp() {
    assert_eq!(move_down(FIXTURE, 0), 12);
    assert_eq!(move_down(FIXTURE, 2), 14);
    // Line 1 is longer; the column survives the round trip.
    assert_eq!(move_down(FIXTURE, 12), 24);
    assert_eq!(move_down(FIXTURE, 14), 26);
    // The last line clamps to its own end.
    assert_eq!(move_down(FIXTURE, 26), 29);
    // k mirrors j.
    assert_eq!(move_up(FIXTURE, 24), 12);
    assert_eq!(move_up(FIXTURE, 26), 14);
    assert_eq!(move_up(FIXTURE, 12), 0);
    assert_eq!(move_up(FIXTURE, 14), 2);
    // The first line stays at 0.
    assert_eq!(move_up(FIXTURE, 2), 0);
}

#[test]
fn horizontal_motions_snap_to_char_boundaries() {
    assert_eq!(next_char(FIXTURE, 0), 1);
    assert_eq!(prev_char(FIXTURE, 6), 5);
    assert_eq!(prev_char(FIXTURE, 0), 0);
    assert_eq!(next_char(FIXTURE, 29), 29);
    // Multi-byte characters snap forward, never split.
    let multibyte = "aé€z";
    assert_eq!(next_char(multibyte, 1), 3); // past 'é' (2 bytes)
    assert_eq!(prev_char(multibyte, 3), 1); // back to 'é' start
}

#[test]
fn append_target_inserts_after_or_below() {
    // Mid-word: one character forward.
    assert_eq!(append_target(FIXTURE, 2), 3);
    // At the line end with a newline after: the next line's start.
    assert_eq!(append_target(FIXTURE, 11), 12);
    // At EOF: stays.
    assert_eq!(append_target(FIXTURE, 29), 29);
}

#[test]
fn line_ranges_cover_the_whole_line_plus_newline() {
    assert_eq!(line_delete_range(FIXTURE, 0), 0..12);
    assert_eq!(line_delete_range(FIXTURE, 12), 12..24);
    // The last line (no trailing newline) excludes nothing extra.
    assert_eq!(line_delete_range(FIXTURE, 24), 24..29);
}

#[test]
fn punctuation_is_not_a_word_char() {
    let text = "foo,bar.baz_qux";
    assert_eq!(next_word_start(text, 0), 4); // past ','
    assert!(is_word_char('_'));
    assert!(!is_word_char(','));
    assert!(!is_word_char('.'));
}

#[test]
fn normalize_cmd_cases_letters_only() {
    assert_eq!(normalize_cmd("g", true), "G");
    assert_eq!(normalize_cmd("G", false), "g");
    assert_eq!(normalize_cmd("$", true), "$");
    assert_eq!(normalize_cmd("0", true), "0");
    assert_eq!(normalize_cmd("escape", true), "escape");
}

#[test]
fn chip_labels_map_the_modes() {
    assert_eq!(VimMode::Normal.chip_label(), "NORMAL");
    assert_eq!(VimMode::Insert.chip_label(), "INSERT");
    assert_eq!(VimMode::Visual.chip_label(), "VISUAL");
}
