//! Issue #131: theme injection for the PlantUML pipeline.
//!
//! PlantUML has no renderer-side theme hook: the colors live in the
//! diagram source itself. So the engine *injects* a `skinparam` block
//! right after the `@start…` line — the same injection point
//! [`super::smetana::ensure_smetana`] uses — carrying the active
//! [`DiagramTheme`]'s colors (design `render-theming-pdf` §5.1):
//!
//! - transparent canvas (`backgroundColor transparent`),
//! - `ink` text and arrow fonts, `ink_dim` arrows and lifelines,
//! - `surface` fills and `accent` borders for participants, classes,
//!   activities, and states, `border` for note borders.
//!
//! A source that already declares its own theme wins: when it carries
//! a `!theme` directive, any color-valued `skinparam`, or a `<style>`
//! block that sets a color (outside comments), [`inject_theme`] leaves
//! it verbatim — the author's palette is not second-guessed (design
//! decision #4, mirrored for Mermaid by `ThemePrecedence::Source`).
//!
//! Issue #167: mindmap, WBS, JSON, and Gantt read colors from
//! `<style>` / the default skin sheet, not from the legacy
//! `skinparam` names above. The injected block therefore also carries
//! `<style>` rules that paint those families with `surface` fills,
//! `accent` borders, `ink` labels, and `ink_dim` connectors.
//!
//! The injection runs on the worker thread for both render paths —
//! the native `plantuml-core` renderer and the JVM daemon fallback —
//! so both produce theme-consistent bytes for one cache key.

use crate::diagram_theme::{DiagramTheme, hex6};

/// `true` when the source declares its own theme: a `!theme`
/// directive, any `skinparam` parameter whose name ends in `Color`,
/// or a `<style>` block that sets a color property (case-insensitive),
/// outside `'` line comments and `/' … '/` block comments. Such
/// sources render verbatim.
pub(crate) fn has_source_theme(source: &str) -> bool {
    let lines = comment_free_lines(source);
    for line in &lines {
        let trimmed = line.trim_start();
        let lower = trimmed.to_lowercase();
        if lower.starts_with("!theme") {
            return true;
        }
        if lower.starts_with("skinparam") {
            if trimmed
                .split_whitespace()
                .skip(1)
                .any(|token| token.to_lowercase().ends_with("color"))
            {
                return true;
            }
        }
    }
    has_style_color_block(&lines.join("\n"))
}

/// `true` when a comment-free source contains a `<style>` block whose
/// body names a color property (`BackGroundColor`, `FontColor`, …).
fn has_style_color_block(comment_free: &str) -> bool {
    let lower = comment_free.to_lowercase();
    let mut rest = lower.as_str();
    while let Some(start) = rest.find("<style>") {
        let after = &rest[start + "<style>".len()..];
        let (block, next) = match after.find("</style>") {
            Some(end) => (&after[..end], &after[end + "</style>".len()..]),
            None => (after, ""),
        };
        if block
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token.ends_with("color"))
        {
            return true;
        }
        if next.is_empty() {
            break;
        }
        rest = next;
    }
    false
}

/// The theme-styled source: [`has_source_theme`] sources pass through
/// verbatim; otherwise the [`theme_skinparams`] and [`theme_style`]
/// blocks are inserted right after the first `@start…` line
/// (prepended when the source has no start marker, mirroring
/// [`super::smetana::ensure_smetana`]).
pub(crate) fn inject_theme(source: &str, theme: &DiagramTheme) -> String {
    if has_source_theme(source) {
        return source.to_string();
    }
    let block = format!("{}{}", theme_skinparams(theme), theme_style(theme));
    let mut out = String::with_capacity(source.len() + block.len() + 1);
    match source.find("@start") {
        Some(at) => {
            let line_end = source[at..]
                .find('\n')
                .map_or(source.len(), |offset| at + offset);
            out.push_str(&source[..line_end]);
            out.push('\n');
            out.push_str(&block);
            out.push_str(&source[line_end..]);
        }
        None => {
            out.push_str(&block);
            out.push_str(source);
        }
    }
    out
}

/// The `skinparam` block carrying one theme's colors (design §5.1).
/// `backgroundColor transparent` keeps the PNG's alpha so the figure
/// card supplies the backdrop on both themes.
fn theme_skinparams(theme: &DiagramTheme) -> String {
    let ink = hex6(theme.ink);
    let ink_dim = hex6(theme.ink_dim);
    let accent = hex6(theme.accent);
    let surface = hex6(theme.surface);
    let border = hex6(theme.border);
    format!(
        "skinparam backgroundColor transparent\n\
         skinparam defaultFontColor {ink}\n\
         skinparam ArrowColor {ink_dim}\n\
         skinparam ArrowFontColor {ink}\n\
         skinparam SequenceLifeLineBorderColor {ink_dim}\n\
         skinparam SequenceLifeLineBackgroundColor {surface}\n\
         skinparam ParticipantBackgroundColor {surface}\n\
         skinparam ParticipantBorderColor {accent}\n\
         skinparam ParticipantFontColor {ink}\n\
         skinparam ClassBackgroundColor {surface}\n\
         skinparam ClassBorderColor {accent}\n\
         skinparam ClassFontColor {ink}\n\
         skinparam ActivityBackgroundColor {surface}\n\
         skinparam ActivityBorderColor {accent}\n\
         skinparam ActivityFontColor {ink}\n\
         skinparam StateBackgroundColor {surface}\n\
         skinparam StateBorderColor {accent}\n\
         skinparam StateFontColor {ink}\n\
         skinparam NoteBackgroundColor {surface}\n\
         skinparam NoteBorderColor {border}\n\
         skinparam NoteFontColor {ink}\n"
    )
}

/// `<style>` rules for families that ignore the legacy `skinparam`
/// color names (issue #167). Mindmap/WBS node fills come from
/// `plantuml.skin`'s `#F1F1F1`; JSON and Gantt likewise keep their
/// default sheet unless a `<style>` block overrides them.
fn theme_style(theme: &DiagramTheme) -> String {
    let ink = hex6(theme.ink);
    let ink_dim = hex6(theme.ink_dim);
    let accent = hex6(theme.accent);
    let surface = hex6(theme.surface);
    format!(
        "<style>\n\
         mindmapDiagram {{\n\
           node {{\n\
             BackGroundColor {surface}\n\
             LineColor {accent}\n\
             FontColor {ink}\n\
           }}\n\
           arrow {{\n\
             LineColor {ink_dim}\n\
           }}\n\
         }}\n\
         wbsDiagram {{\n\
           FontColor {ink}\n\
           LineColor {ink_dim}\n\
           node {{\n\
             BackGroundColor {surface}\n\
             LineColor {accent}\n\
             FontColor {ink}\n\
           }}\n\
           arrow {{\n\
             LineColor {ink_dim}\n\
           }}\n\
         }}\n\
         jsonDiagram {{\n\
           FontColor {ink}\n\
           LineColor {accent}\n\
           node {{\n\
             BackGroundColor {surface}\n\
             LineColor {accent}\n\
             FontColor {ink}\n\
           }}\n\
         }}\n\
         ganttDiagram {{\n\
           task {{\n\
             BackGroundColor {surface}\n\
             LineColor {accent}\n\
             FontColor {ink}\n\
           }}\n\
           undone {{\n\
             BackGroundColor {surface}\n\
           }}\n\
           timeline {{\n\
             FontColor {ink}\n\
             LineColor {ink_dim}\n\
           }}\n\
         }}\n\
         </style>\n"
    )
}

/// The source's lines with PlantUML comments removed: `/' … '/`
/// block comments (which may span lines and appear inline) and
/// `' …` line comments (to the end of the line). The scan runs left
/// to right so every sequence keeps its real PlantUML meaning — a
/// `'` inside a block comment is comment text, a `/'` inside a line
/// comment is commented-out text — and directive detection never
/// reads a commented-out `!theme` or `skinparam`.
pub(crate) fn comment_free_lines(source: &str) -> Vec<String> {
    let b = source.as_bytes();
    let mut kept = String::with_capacity(source.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'/' && b.get(i + 1) == Some(&b'\'') {
            // `/' … '/` block comment: skip through the closing
            // `'/`; an unterminated block runs to the end of the
            // source, as in PlantUML.
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'\'' && b[i + 1] == b'/') {
                i += 1;
            }
            i = if i + 1 < b.len() { i + 2 } else { b.len() };
            continue;
        }
        if b[i] == b'\'' {
            // `' …` line comment: skip to (not past) the newline.
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Keep one UTF-8 character: both comment delimiters are
        // ASCII, so no multi-byte character can hide a `'` or `/`,
        // and `i` is always on a character boundary here.
        let ch = source[i..].chars().next().expect("char boundary");
        kept.push(ch);
        i += ch.len_utf8();
    }
    kept.lines().map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown_render::Palette;

    fn theme() -> DiagramTheme {
        DiagramTheme::from_palette(&Palette::light())
    }

    // ----- has_source_theme -----

    #[test]
    fn detects_theme_directive_and_color_skinparams() {
        assert!(has_source_theme(
            "!theme plain\n@startuml\nA -> B\n@enduml\n"
        ));
        assert!(has_source_theme(
            "@startuml\n!theme materia\nA -> B\n@enduml\n"
        ));
        assert!(has_source_theme(
            "@startuml\nskinparam backgroundColor white\nA -> B\n@enduml\n"
        ));
        assert!(has_source_theme(
            "@startuml\nskinparam participantBackgroundColor #ff0000\nA -> B\n@enduml\n"
        ));
        // Case-insensitive on both the directive and the parameter.
        assert!(has_source_theme(
            "@startuml\nSKINPARAM ArrowColor red\nA->B\n@enduml\n"
        ));
        // Indented directives count too.
        assert!(has_source_theme(
            "@startuml\n  !theme plain\nA->B\n@enduml\n"
        ));
    }

    #[test]
    fn ignores_non_color_skinparams_and_plain_sources() {
        assert!(!has_source_theme("@startuml\nA -> B\n@enduml\n"));
        assert!(!has_source_theme(
            "@startuml\nskinparam wrapWidth 200\nA->B\n@enduml\n"
        ));
        assert!(!has_source_theme(
            "@startuml\nskinparam shadowing false\nA->B\n@enduml\n"
        ));
        // "monochrome" does not end in "color".
        assert!(!has_source_theme(
            "@startuml\nskinparam monochrome true\nA->B\n@enduml\n"
        ));
        assert!(!has_source_theme(""));
        // A `<style>` block that only sets layout is not a color theme.
        assert!(!has_source_theme(
            "@startmindmap\n<style>\nnode {\n  Padding 10\n}\n</style>\n* root\n@endmindmap\n"
        ));
    }

    #[test]
    fn detects_style_blocks_that_set_colors() {
        assert!(has_source_theme(
            "@startmindmap\n<style>\nnode {\n  BackgroundColor gold\n}\n</style>\n* root\n@endmindmap\n"
        ));
        assert!(has_source_theme(
            "@startwbs\n<style>\nwbsDiagram {\n  FontColor #112233\n}\n</style>\n* root\n@endwbs\n"
        ));
        // Case-insensitive tags and property names.
        assert!(has_source_theme(
            "@startjson\n<STYLE>\njsonDiagram {\n  LineColor red\n}\n</STYLE>\n{}\n@endjson\n"
        ));
        // Commented-out style colors do not count.
        assert!(!has_source_theme(
            "@startmindmap\n' <style>\n' node { BackGroundColor red }\n' </style>\n* root\n@endmindmap\n"
        ));
        assert!(!has_source_theme(
            "@startmindmap\n/' <style>\nnode { BackGroundColor red }\n</style> '/\n* root\n@endmindmap\n"
        ));
    }

    #[test]
    fn ignores_commented_out_theme_declarations() {
        assert!(!has_source_theme(
            "@startuml\n' skinparam backgroundColor white\n' !theme plain\nA -> B\n@enduml\n"
        ));
        assert!(!has_source_theme(
            "@startuml\n/' skinparam backgroundColor white\n  !theme plain '/\nA -> B\n@enduml\n"
        ));
        // A live declaration after a commented one still counts.
        assert!(has_source_theme(
            "@startuml\n' !theme plain\n!theme cerulean\nA -> B\n@enduml\n"
        ));
        // Inline block comment on one line.
        assert!(!has_source_theme(
            "@startuml\nA -> B /' skinparam backgroundColor white '/ C -> D\n@enduml\n"
        ));
    }

    #[test]
    fn single_line_block_comment_keeps_later_declarations_live() {
        // G1 (PR #136 review): `/' header comment '/` is one complete
        // block comment, not an opener that swallows the lines after
        // it. A live `!theme` or color `skinparam` below must still
        // be seen (design decision #4), and the source stays verbatim.
        assert!(has_source_theme(
            "@startuml\n/' header comment '/\n!theme plain\nA -> B\n@enduml\n"
        ));
        assert!(has_source_theme(
            "@startuml\n/' header comment '/\nskinparam ArrowColor red\nA -> B\n@enduml\n"
        ));
        let src = "@startuml\n/' header comment '/\n!theme plain\nA -> B\n@enduml\n";
        assert_eq!(inject_theme(src, &theme()), src);
    }

    #[test]
    fn block_comment_scan_matches_plantuml_syntax() {
        // A multi-line `/' … '/` hides everything until the closing
        // `'/`; declarations after it are live again.
        assert!(!has_source_theme(
            "@startuml\n/'\nskinparam backgroundColor white\n!theme plain\n'/\nskinparam shadowing false\nA -> B\n@enduml\n"
        ));
        assert!(has_source_theme(
            "@startuml\n/'\nskinparam backgroundColor white\n'/\n!theme plain\nA -> B\n@enduml\n"
        ));
        // A `'` line comment wins over a `/'` inside it: that
        // apostrophe does not open a block comment.
        assert!(has_source_theme(
            "@startuml\n' /' skinparam backgroundColor white\nskinparam ArrowColor red\nA -> B\n@enduml\n"
        ));
        // An unterminated `/'` runs to the end of the source.
        assert!(!has_source_theme(
            "@startuml\nA -> B\n/' skinparam backgroundColor white\n@enduml\n"
        ));
    }

    #[test]
    fn comment_free_lines_strips_comments_byte_safely() {
        // Multi-byte text on kept lines survives the byte-level
        // scan; an inline `/' … '/` and a `'` line comment are
        // removed, line structure preserved.
        assert_eq!(
            comment_free_lines("A → B /' sk'/ C\n' note\nD\n"),
            vec!["A → B  C".to_string(), String::new(), "D".to_string()]
        );
    }

    // ----- inject_theme -----

    #[test]
    fn injects_after_the_start_line_with_theme_colors() {
        let theme = theme();
        let injected = inject_theme("@startuml\nAlice -> Bob : hi\n@enduml\n", &theme);
        let lines: Vec<&str> = injected.lines().collect();
        assert_eq!(lines[0], "@startuml");
        assert_eq!(lines[1], "skinparam backgroundColor transparent");
        assert!(lines[2].starts_with("skinparam defaultFontColor #"));
        // Every design-mandated parameter is present, with hex colors.
        for param in [
            "defaultFontColor",
            "ArrowColor",
            "ArrowFontColor",
            "SequenceLifeLineBorderColor",
            "SequenceLifeLineBackgroundColor",
            "ParticipantBackgroundColor",
            "ParticipantBorderColor",
            "ParticipantFontColor",
            "ClassBackgroundColor",
            "ClassBorderColor",
            "ClassFontColor",
            "ActivityBackgroundColor",
            "ActivityBorderColor",
            "ActivityFontColor",
            "StateBackgroundColor",
            "StateBorderColor",
            "StateFontColor",
            "NoteBackgroundColor",
            "NoteBorderColor",
            "NoteFontColor",
        ] {
            assert!(
                injected.contains(&format!("skinparam {param} #")),
                "missing skinparam {param}"
            );
        }
        assert!(injected.contains("<style>"));
        assert!(injected.contains("mindmapDiagram"));
        assert!(injected.contains("wbsDiagram"));
        // The original body survives verbatim after the block.
        assert!(injected.ends_with("Alice -> Bob : hi\n@enduml\n"));
        assert_eq!(
            injected.contains(&hex6(theme.ink)),
            true,
            "ink color must appear in the injection"
        );
    }

    #[test]
    fn verbatim_for_sources_that_declare_their_own_theme() {
        let theme = theme();
        let src = "@startuml\n!theme plain\nskinparam backgroundColor white\nA -> B\n@enduml\n";
        assert_eq!(inject_theme(src, &theme), src);
        let colored = "@startuml\nskinparam ArrowColor red\nA -> B\n@enduml\n";
        assert_eq!(inject_theme(colored, &theme), colored);
        // A commented-out declaration does not count: inject anyway.
        let commented = "@startuml\n' skinparam ArrowColor red\nA -> B\n@enduml\n";
        assert_ne!(inject_theme(commented, &theme), commented);
        let styled = "@startmindmap\n<style>\nnode {\n  BackgroundColor gold\n}\n</style>\n* root\n@endmindmap\n";
        assert_eq!(inject_theme(styled, &theme), styled);
    }

    #[test]
    fn prepends_when_the_source_has_no_start_marker() {
        let theme = theme();
        let injected = inject_theme("Alice -> Bob\n", &theme);
        assert!(injected.starts_with("skinparam backgroundColor transparent\n"));
        assert!(injected.ends_with("Alice -> Bob\n"));
    }

    #[test]
    fn injection_is_idempotent_and_composes_with_smetana() {
        let theme = theme();
        let src = "@startuml\nAlice -> Bob : hi\n@enduml\n";
        let once = inject_theme(src, &theme);
        // The injected block itself carries color skinparams, so a
        // second pass sees a themed source and changes nothing.
        assert_eq!(inject_theme(&once, &theme), once);
        // Composition with the Smetana injection (issue #4): both
        // directives land after the start line, order-independent.
        let both = super::super::smetana::ensure_smetana(&once, true);
        assert!(both.contains("skinparam backgroundColor transparent"));
        assert!(both.contains("!pragma layout smetana"));
        let start = both.find("@startuml").unwrap();
        let pragma = both.find("!pragma layout smetana").unwrap();
        let skin = both.find("skinparam backgroundColor").unwrap();
        assert!(start < pragma && start < skin);
    }

    #[test]
    fn dark_theme_injects_dark_colors() {
        let dark = DiagramTheme::from_palette(&Palette::dark());
        let injected = inject_theme("@startuml\nA -> B\n@enduml\n", &dark);
        assert!(injected.contains(&format!("skinparam defaultFontColor {}", hex6(dark.ink))));
        assert!(injected.contains(&format!(
            "skinparam ParticipantBorderColor {}",
            hex6(dark.accent)
        )));
        // Light and dark injections differ.
        let light = inject_theme("@startuml\nA -> B\n@enduml\n", &theme());
        assert_ne!(injected, light);
        assert!(injected.contains(&format!("BackGroundColor {}", hex6(dark.surface))));
        assert!(injected.contains(&format!("LineColor {}", hex6(dark.accent))));
    }

    fn render_svg(source: &str, theme: &DiagramTheme) -> String {
        plantuml_core::render(&inject_theme(source, theme)).expect("plantuml-core render")
    }

    #[test]
    fn dark_mindmap_and_wbs_use_theme_surface_and_visible_connectors() {
        let dark = DiagramTheme::from_palette(&Palette::dark());
        let surface = hex6(dark.surface);
        let accent = hex6(dark.accent);
        let ink_dim = hex6(dark.ink_dim);
        for src in [
            "@startmindmap\n* root\n** child\n@endmindmap\n",
            "@startwbs\n* root\n** child\n@endwbs\n",
        ] {
            let svg = render_svg(src, &dark);
            assert!(
                svg.contains(&surface),
                "dark node fill must be theme surface {surface}: {svg}"
            );
            assert!(
                !svg.to_ascii_uppercase().contains("#F1F1F1"),
                "default #F1F1F1 fill must not survive dark theming: {svg}"
            );
            assert!(
                svg.contains(&format!("stroke:{accent}"))
                    || svg.contains(&format!("stroke:{ink_dim}")),
                "connectors/borders must use accent or ink_dim: {svg}"
            );
            assert!(
                !svg.contains("stroke:#181818"),
                "default #181818 strokes are invisible on a dark canvas: {svg}"
            );
        }
    }

    #[test]
    fn existing_families_still_render_under_injected_style() {
        let light = theme();
        let dark = DiagramTheme::from_palette(&Palette::dark());
        let sources = [
            "@startuml\nA -> B\n@enduml\n",
            "@startuml\nclass Foo\n@enduml\n",
            "@startuml\nstart\n:work;\nstop\n@enduml\n",
            "@startuml\n[*] --> Idle\n@enduml\n",
            "@startgantt\n[A] lasts 2 days\n@endgantt\n",
            "@startsalt\n{+\n  hello\n}\n@endsalt\n",
            "@startjson\n{\"a\": 1}\n@endjson\n",
        ];
        for src in sources {
            for theme in [&light, &dark] {
                let svg = render_svg(src, theme);
                assert!(
                    svg.contains("<svg"),
                    "family must still produce SVG under theme injection: {src}"
                );
            }
        }
        // JSON node fills follow the theme surface once `<style>` is injected.
        let json_dark = render_svg("@startjson\n{\"a\": 1}\n@endjson\n", &dark);
        assert!(json_dark.contains(&hex6(dark.surface)));
        assert!(!json_dark.to_ascii_uppercase().contains("#F1F1F1"));
    }
}
