use super::{highlighted_runs, Run};


fn texts(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn missing_info_renders_plain() {
    let runs = highlighted_runs("# heading\n", None, 0x111111, false);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].color, 0x111111);
    assert_eq!(runs[0].text, "# heading\n");
}

#[test]
fn unknown_language_falls_back_to_plain() {
    let runs = highlighted_runs("whatever()", Some("nosuchlang-zzz"), 0x222222, true);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].color, 0x222222);
    assert_eq!(runs[0].text, "whatever()");
}

#[test]
fn known_language_highlighted_case_insensitively() {
    // Name, capitalized name, and file extension all resolve.
    for token in ["rust", "Rust", "rs"] {
        let runs =
            highlighted_runs("fn main() {\n    let x = 1;\n}\n", Some(token), 0x000000, false);
        assert!(runs.len() > 1, "token {token}: expected multiple runs");
        assert!(
            runs.iter().any(|r| r.color != 0x000000),
            "token {token}: expected a theme color"
        );
    }
}

#[test]
fn runs_reconstruct_the_source_exactly() {
    let text = "fn main() {}\nlet y = 2;\n";
    let runs = highlighted_runs(text, Some("rust"), 0x000000, false);
    assert_eq!(texts(&runs), text);
}

#[test]
fn info_string_uses_only_its_first_token() {
    // "rust doubled" still highlights as Rust (first token wins).
    let runs = highlighted_runs("fn main() {}", Some("rust doubled"), 0x000000, false);
    assert!(runs.len() > 1);
}
