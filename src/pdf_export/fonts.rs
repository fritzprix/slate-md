//! Issue #135: font probing and Type 3 glyph generation for the
//! offline PDF export engine (design `render-theming-pdf` §5.5).
//!
//! **Strategy** (the issue #65 font story, applied to PDF):
//! - *Mono* text is the bundled Cousine faces (`merman-export`'s
//!   `bundled_font_data` — regular, bold, italic in that fixed order),
//!   so code blocks render deterministically with zero host dependency.
//! - *Body* text probes the system's sans-serif faces through
//!   `fontdb` (CSS-style family preference list); a machine without
//!   system fonts falls back to the bundled Cousine so an export never
//!   fails for want of a font.
//! - *CJK/Korean* falls back to a probed system CJK face (Noto Sans
//!   CJK, Malgun Gothic, Apple SD Gothic Neo, …), accepted only when
//!   it actually covers Hangul or a CJK ideograph.
//! - *Symbol/emoji* (issue #141) falls back to a second probed face
//!   (Noto Sans Symbols, Symbola, Segoe UI Symbol, …) for emoji and
//!   dingbats the primary roles lack.
//! - Missing glyphs never panic: a character no face covers keeps a
//!   width-only charproc — a correctly-advanced blank, never a
//!   `.notdef` tofu box — with a 0.5em placeholder advance, and
//!   every instance carries a `/ToUnicode` CMap so CJK and emoji
//!   text stays extractable and searchable.
//!
//! **Why Type 3 glyph programs**: the design's "embedded TrueType
//! subset" is one sanctioned option among several ("e.g. … or direct
//! minimal PDF writer"). Type 3 charprocs — PDF path operators
//! generated from each used glyph's outline via `ttf-parser` — work
//! uniformly across TTF, CFF, and TTC sources (Noto CJK on Linux is
//! CFF-in-TTC; whole-file embedding cannot carry it portably), and
//! they subset *automatically*: only the glyphs a document actually
//! uses reach the file, which keeps CJK exports small. Charproc
//! coordinates and `/Widths` are in text-space units
//! (`font_units × 1000/upm`) under the canonical
//! `/FontMatrix [0.001 0 0 0.001 0 0]`, the scale PDFium's
//! `CPDF_Type3Font::Load` applies to both (verified against the
//! renderer: widths × `xscale`, charprocs × `font_matrix_`).
//!
//! Synthetic styles: a missing bold face renders with text mode 2
//! (fill+stroke) and a missing italic face with a skewed text matrix
//! at emit time — both are graphics-state decisions keyed off
//! [`FontBook::faux`], not glyph mutations.
//!
//! Pure logic — no GPUI, no network, no external binaries.

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use ttf_parser::{Face, GlyphId, OutlineBuilder};

use super::pdfdoc::PdfDoc;

// ----- roles & styles -----

/// Which font family serves a text run. The engine resolves every
/// character to exactly one role at layout time (body → CJK fallback
/// → symbol fallback → width-only blank), so emit never has to guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Role {
    /// Proportional text (paragraphs, headings, lists, tables).
    Body,
    /// Monospace text (code blocks, inline code): bundled Cousine.
    Mono,
    /// The CJK fallback face for characters the primary role lacks.
    Cjk,
    /// The symbol/emoji fallback face (issue #141): a probed system
    /// face covering emoji and dingbats the other roles lack.
    Symbol,
}

/// A fully resolved font selection: family role plus style flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct StyleKey {
    pub role: Role,
    pub bold: bool,
    pub italic: bool,
}

impl StyleKey {
    pub const fn new(role: Role, bold: bool, italic: bool) -> Self {
        Self { role, bold, italic }
    }
    pub const fn body(bold: bool, italic: bool) -> Self {
        Self::new(Role::Body, bold, italic)
    }
    pub const fn mono(bold: bool, italic: bool) -> Self {
        Self::new(Role::Mono, bold, italic)
    }
    pub const fn cjk(bold: bool, italic: bool) -> Self {
        Self::new(Role::Cjk, bold, italic)
    }
    pub const fn symbol(bold: bool, italic: bool) -> Self {
        Self::new(Role::Symbol, bold, italic)
    }
}

/// One resolved style slot: the font entry that serves it plus which
/// of its two styles are synthesized at emit time.
struct ResolvedFace {
    entry: usize,
    faux_bold: bool,
    faux_italic: bool,
}

// ----- font entries -----

/// One loaded font program. `face` borrows `data`; both live behind a
/// `Box` whose address never changes after [`load_entry`], which is
/// what makes the `'static` transmute sound.
struct FontEntry {
    data: Vec<u8>,
    // SAFETY: parsed from `data` while the entry was heap-allocated
    // behind a `Box`; neither field moves or mutates afterwards (the
    // book stores `Vec<Box<FontEntry>>` and never touches `data`).
    face: Face<'static>,
}

fn load_entry(data: &[u8], ttc_index: u32) -> Option<Box<FontEntry>> {
    // Validate against the caller's slice first so a bad program never
    // allocates the boxed copy.
    let validated = Face::parse(data, ttc_index).ok()?;
    // Self-referential layout: the real `face` borrows the boxed copy
    // of `data`, which cannot be constructed before the `Box` exists.
    // The validated face (re-borrowed as `'static`) is only a seed —
    // the assignment below replaces it before any read. `mem::zeroed`
    // is not an option: zero is not a valid reference value and
    // `zeroed()` panics at runtime on types containing `&`.
    let mut boxed = Box::new(FontEntry {
        data: data.to_vec(),
        face: unsafe { std::mem::transmute(validated) },
    });
    let face = Face::parse(&boxed.data, ttc_index).ok()?;
    boxed.face = unsafe { std::mem::transmute(face) };
    Some(boxed)
}

// ----- the book -----

/// The probed font inventory: every loaded program plus the resolved
/// style slots. Probing walks the system font roots once per process
/// (the issue #65 memoization philosophy — the scan is bounded but not
/// free), so exports share one book.
pub(crate) struct FontBook {
    entries: Vec<Box<FontEntry>>,
    faces: HashMap<StyleKey, ResolvedFace>,
}

static FONT_BOOK: OnceLock<FontBook> = OnceLock::new();

/// The process-wide memoized book (issue #65's shared font scan).
pub(crate) fn font_book() -> &'static FontBook {
    FONT_BOOK.get_or_init(FontBook::probe)
}

/// One probed system face: its bytes plus the TTC index to parse.
type SystemFace = (Vec<u8>, u32);

/// Queries `db` for one (family, weight, style) slot across a
/// preference list. `find_best_match` falls back to the *closest*
/// weight/style inside a family, so the returned face's own metadata
/// is verified — a family without a bold face must not masquerade as
/// one (the caller then synthesizes).
fn probe_system_face(
    db: &fontdb::Database,
    families: &[&str],
    weight: fontdb::Weight,
    style: fontdb::Style,
) -> Option<SystemFace> {
    for name in families {
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(name)],
            weight,
            style,
            ..Default::default()
        };
        let Some(id) = db.query(&query) else { continue };
        let Some(info) = db.face(id) else { continue };
        if info.weight != weight || info.style != style {
            continue;
        }
        let Some((source, ttc_index)) = db.face_source(id) else {
            continue;
        };
        let data = match source {
            fontdb::Source::Binary(arc) => arc.as_ref().as_ref().to_vec(),
            fontdb::Source::File(path) => std::fs::read(&path).ok()?,
            fontdb::Source::SharedFile(path, arc) => {
                std::fs::read(&path).unwrap_or_else(|_| arc.as_ref().as_ref().to_vec())
            }
        };
        return Some((data, ttc_index));
    }
    None
}

/// CSS-style sans-serif preference list (issue #65's probe order
/// applied to body text): every mainstream desktop sans, generic last.
const SANS_FAMILIES: [&str; 12] = [
    "Liberation Sans",
    "DejaVu Sans",
    "Noto Sans",
    "Arial",
    "Helvetica",
    "Segoe UI",
    "Arimo",
    "FreeSans",
    "Ubuntu",
    "Cantarell",
    "Roboto",
    "Open Sans",
];

/// CJK/Korean face preference list (design §5.5: "system serif/sans
/// fallback probe for CJK/Korean, matching issue #65").
const CJK_FAMILIES: [&str; 16] = [
    "Noto Sans CJK KR",
    "Malgun Gothic",
    "Apple SD Gothic Neo",
    "Noto Sans CJK JP",
    "Noto Sans CJK SC",
    "Source Han Sans KR",
    "Source Han Sans",
    "PingFang SC",
    "Hiragino Sans",
    "Microsoft JhengHei",
    "Microsoft YaHei",
    "SimHei",
    "WenQuanYi Zen Hei",
    "Droid Sans Fallback",
    "NanumGothic",
    "Meiryo",
];

/// Symbol/emoji fallback preference list (issue #141's tofu fix):
/// monochrome vector faces first — a Type 3 charproc can only carry
/// vector outlines, so a vector face actually paints — then the
/// bitmap/color faces last, whose glyphs at least keep a correct
/// advance width and degrade to a blank.
const SYMBOL_FAMILIES: [&str; 8] = [
    "Noto Sans Symbols 2",
    "Noto Sans Symbols",
    "Symbola",
    "FreeSerif",
    "Segoe UI Symbol",
    "Noto Emoji",
    "Segoe UI Emoji",
    "Noto Color Emoji",
];

/// Probe codepoints accepted for the symbol slot: common emoji and
/// dingbats that body faces frequently miss (🧠 📌 ✅ ⚠).
const SYMBOL_PROBE_CHARS: [char; 4] = ['\u{1F9E0}', '\u{1F4CC}', '\u{2705}', '\u{26A0}'];

impl FontBook {
    fn probe() -> Self {
        let mut entries: Vec<Box<FontEntry>> = Vec::new();
        let add = |entries: &mut Vec<Box<FontEntry>>, data: &[u8], idx: u32| -> Option<usize> {
            load_entry(data, idx).map(|boxed| {
                entries.push(boxed);
                entries.len() - 1
            })
        };

        // 1. The bundled Cousine faces — merman-export's fixed order:
        //    regular, bold, italic (see merman-export 0.13's
        //    `bundled_font_data`). They anchor mono text and stand in
        //    for body text on a machine without system fonts.
        let mut cousine: [Option<usize>; 3] = [None, None, None];
        for (slot, face) in merman_export::bundled_font_data().enumerate().take(3) {
            cousine[slot] = add(&mut entries, &face, 0);
        }

        // 2. The system probe (issue #65's strategy): one bounded
        //    scan, verified per-slot matches.
        let mut db = fontdb::Database::new();
        db.load_system_fonts();

        let mut system =
            |families: &[&str], weight: fontdb::Weight, style: fontdb::Style| -> Option<usize> {
                probe_system_face(&db, families, weight, style)
                    .and_then(|(data, idx)| add(&mut entries, &data, idx))
            };
        let body_regular = system(
            &SANS_FAMILIES,
            fontdb::Weight::NORMAL,
            fontdb::Style::Normal,
        );
        let body_bold = system(&SANS_FAMILIES, fontdb::Weight::BOLD, fontdb::Style::Normal);
        let body_italic = system(
            &SANS_FAMILIES,
            fontdb::Weight::NORMAL,
            fontdb::Style::Italic,
        );
        let body_bold_italic = system(&SANS_FAMILIES, fontdb::Weight::BOLD, fontdb::Style::Italic);

        // 3. The CJK fallback: the first probed family that actually
        //    covers Hangul or a CJK ideograph.
        let mut cjk: Option<usize> = None;
        for name in CJK_FAMILIES {
            let Some((data, idx)) =
                probe_system_face(&db, &[name], fontdb::Weight::NORMAL, fontdb::Style::Normal)
            else {
                continue;
            };
            let Some(boxed) = load_entry(&data, idx) else {
                continue;
            };
            let covers = boxed.face.glyph_index('\u{d55c}').is_some()
                || boxed.face.glyph_index('\u{4e2d}').is_some();
            if covers {
                cjk = Some(entries.len());
                entries.push(boxed);
                break;
            }
        }

        // 4. The symbol/emoji fallback (issue #141): the first probed
        //    family that covers a common emoji or dingbat, so emoji
        //    in headings and body text stop rendering as `.notdef`
        //    tofu boxes.
        let mut symbol: Option<usize> = None;
        for name in SYMBOL_FAMILIES {
            let Some((data, idx)) =
                probe_system_face(&db, &[name], fontdb::Weight::NORMAL, fontdb::Style::Normal)
            else {
                continue;
            };
            let Some(boxed) = load_entry(&data, idx) else {
                continue;
            };
            let covers = SYMBOL_PROBE_CHARS
                .iter()
                .any(|ch| boxed.face.glyph_index(*ch).is_some());
            if covers {
                symbol = Some(entries.len());
                entries.push(boxed);
                break;
            }
        }

        // 5. Resolve the style slots. Real faces win; the bundled
        //    Cousine backs body text when no system sans exists; the
        //    remaining slots synthesize at emit time.
        let mut faces: HashMap<StyleKey, ResolvedFace> = HashMap::new();
        let mut insert = |key: StyleKey, entry: usize, faux_bold: bool, faux_italic: bool| {
            faces.insert(
                key,
                ResolvedFace {
                    entry,
                    faux_bold,
                    faux_italic,
                },
            );
        };
        let body_base = body_regular.or(cousine[0]);
        if let Some(base) = body_base {
            // When the base is a system sans, its bold/italic slots
            // must come from the same system family; when it is the
            // Cousine fallback, the bundled bold/italic back it. A
            // slot with no real face synthesizes on the base entry —
            // mixing families would shift every advance.
            let base_is_system = body_regular == Some(base);
            insert(StyleKey::body(false, false), base, false, false);

            let bold_real = if base_is_system {
                body_bold
            } else {
                cousine[1]
            };
            let (bold, bold_faux) = (bold_real.unwrap_or(base), bold_real.is_none());
            insert(StyleKey::body(true, false), bold, bold_faux, false);

            let italic_real = if base_is_system {
                body_italic
            } else {
                cousine[2]
            };
            let (italic, italic_faux) = (italic_real.unwrap_or(base), italic_real.is_none());
            insert(StyleKey::body(false, true), italic, false, italic_faux);

            // Bold-italic: the real face when probed, otherwise the
            // bold entry (real or faux) with the italic synthesis on
            // top — one Type 3 instance carries exactly one font.
            let bi_real = if base_is_system {
                body_bold_italic
            } else {
                None
            };
            match bi_real {
                Some(entry) => insert(StyleKey::body(true, true), entry, false, false),
                None => insert(StyleKey::body(true, true), bold, bold_faux, true),
            }
        }
        // Mono: the bundled Cousine, every slot.
        if let Some(base) = cousine[0] {
            insert(StyleKey::mono(false, false), base, false, false);
            insert(
                StyleKey::mono(true, false),
                cousine[1].unwrap_or(base),
                cousine[1].is_none(),
                false,
            );
            insert(
                StyleKey::mono(false, true),
                cousine[2].unwrap_or(base),
                false,
                cousine[2].is_none(),
            );
            // No bold-italic face ships with merman's bundle: compose
            // both syntheses on the regular entry.
            insert(StyleKey::mono(true, true), base, true, true);
        }
        // CJK: one face; bold/italic synthesize on it.
        if let Some(entry) = cjk {
            for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
                insert(StyleKey::cjk(bold, italic), entry, bold, italic);
            }
        }
        // Symbol/emoji: one face; bold/italic synthesize on it.
        if let Some(entry) = symbol {
            for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
                insert(StyleKey::symbol(bold, italic), entry, bold, italic);
            }
        }

        Self { entries, faces }
    }

    /// The synthetic-style flags emit must apply for `key` (text mode
    /// 2 + stroke for faux bold, a skewed text matrix for faux
    /// italic). An unresolvable key reports no synthesis.
    pub(crate) fn faux(&self, key: StyleKey) -> (bool, bool) {
        self.faces
            .get(&key)
            .map(|resolved| (resolved.faux_bold, resolved.faux_italic))
            .unwrap_or((false, false))
    }

    /// `true` when the character resolves to a real glyph under the
    /// emit fallback chain (primary face → CJK face → symbol face).
    /// Characters no face covers render as a width-only blank — never
    /// a panic, never a tofu box (AC).
    pub(crate) fn has_glyph(&self, key: StyleKey, ch: char) -> bool {
        self.resolved_face_of(key, ch)
            .map(|entry| entry.face.glyph_index(ch).is_some())
            .unwrap_or(false)
    }

    /// The character's advance in points at `size`. Missing glyphs fall
    /// back to the face's `.notdef` advance, then to a 0.5em
    /// placeholder, so layout never collapses on an uncovered script.
    ///
    /// The fallback chain mirrors [`FontBook::build_fonts`]'s emit
    /// routing exactly (primary → CJK → symbol → notdef), so a
    /// character's layout advance equals the Type 3 glyph width 1:1
    /// (issue #141: CJK lines used to under-measure by ~40–50% and
    /// overflow the right margin, colliding adjacent spans).
    pub(crate) fn advance(&self, key: StyleKey, ch: char, size: f32) -> f32 {
        let Some(entry) = self.resolved_face_of(key, ch) else {
            return size * 0.5;
        };
        let upm = entry.face.units_per_em().max(1) as f32;
        let units = entry
            .face
            .glyph_index(ch)
            .and_then(|gid| entry.face.glyph_hor_advance(gid))
            .or_else(|| entry.face.glyph_hor_advance(GlyphId(0)))
            .unwrap_or((upm / 2.0) as u16) as f32;
        units * size / upm
    }

    /// The face that actually serves `ch` under `key`: the primary
    /// face when it covers the character, else the CJK face, then the
    /// symbol face (same style flags), else the primary face itself
    /// (its `.notdef` path). This is the layout-side mirror of the
    /// emit-side routing in [`FontBook::build_fonts`] — the two must
    /// agree character for character or layout overflows the margin.
    fn resolved_face_of(&self, key: StyleKey, ch: char) -> Option<&FontEntry> {
        let primary = self.entry_of(key);
        if primary.is_some_and(|entry| entry.face.glyph_index(ch).is_some()) {
            return primary;
        }
        for role in [Role::Cjk, Role::Symbol] {
            if role == key.role {
                continue;
            }
            let alt = StyleKey::new(role, key.bold, key.italic);
            if let Some(entry) = self.entry_of(alt) {
                if entry.face.glyph_index(ch).is_some() {
                    return Some(entry);
                }
            }
        }
        primary
    }

    /// The whole string's advance in points.
    pub(crate) fn text_width(&self, key: StyleKey, text: &str, size: f32) -> f32 {
        text.chars().map(|ch| self.advance(key, ch, size)).sum()
    }

    /// The descriptor metrics for `key`'s face: ascent and descent in
    /// text-space units (`font_units × 1000/upm`, rounded).
    pub(crate) fn descriptor_metrics(&self, key: StyleKey) -> (i32, i32) {
        let Some(entry) = self.entry_of(key) else {
            return (800, -200);
        };
        let scale = 1000.0 / entry.face.units_per_em().max(1) as f32;
        (
            (entry.face.ascender() as f32 * scale).round() as i32,
            (entry.face.descender() as f32 * scale).round() as i32,
        )
    }

    fn entry_of(&self, key: StyleKey) -> Option<&FontEntry> {
        self.faces
            .get(&key)
            .and_then(|resolved| self.entries.get(resolved.entry))
            .map(|boxed| &**boxed)
    }
}

// ----- Type 3 generation -----

/// The emit-phase font inventory: one Type 3 font object per
/// (style slot × code-range chunk), plus the char → (object, code)
/// lookup the content-stream writer uses.
pub(crate) struct FontTable {
    /// Instance object IDs in creation order; resource names are
    /// `/F{index}`.
    instances: Vec<u32>,
    codes: HashMap<(StyleKey, char), (u32, u8)>,
    by_key: HashMap<StyleKey, Vec<u32>>,
}

impl FontTable {
    /// The (object, code) pair serving `ch` under `key`, if the style
    /// slot resolved at all.
    pub(crate) fn code(&self, key: StyleKey, ch: char) -> Option<(u32, u8)> {
        self.codes.get(&(key, ch)).copied()
    }

    /// The resource-dictionary index (`/F{n}`) of an instance object.
    pub(crate) fn index_of(&self, object: u32) -> Option<usize> {
        self.instances.iter().position(|&id| id == object)
    }

    /// Every instance object in creation order; the resource names
    /// `/F{n}` follow this order.
    pub(crate) fn instances(&self) -> &[u32] {
        &self.instances
    }
}

/// Collects a glyph's outline as a PDF path program in text-space
/// units. Quadratic (TrueType) segments are lifted to cubic Béziers
/// with the standard two-thirds control-point construction; the
/// charproc's fill uses the nonzero winding rule (`f`), matching
/// TrueType's fill semantics.
struct PdfPath {
    buf: String,
    scale: f32,
    /// Current point, in emitted (scaled) coordinates.
    cx: f32,
    cy: f32,
    /// Subpath start, restored by `close`.
    sx: f32,
    sy: f32,
}

impl PdfPath {
    fn new(scale: f32) -> Self {
        Self {
            buf: String::new(),
            scale,
            cx: 0.0,
            cy: 0.0,
            sx: 0.0,
            sy: 0.0,
        }
    }

    fn move_impl(&mut self, x: f32, y: f32, op: &str) {
        let x = x * self.scale;
        let y = y * self.scale;
        self.buf.push_str(&format!("{x:.2} {y:.2} {op} "));
        self.cx = x;
        self.cy = y;
    }
}

impl OutlineBuilder for PdfPath {
    fn move_to(&mut self, x: f32, y: f32) {
        self.move_impl(x, y, "m");
        self.sx = self.cx;
        self.sy = self.cy;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.move_impl(x, y, "l");
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (p0x, p0y) = (self.cx, self.cy);
        let qx = x1 * self.scale;
        let qy = y1 * self.scale;
        let ex = x * self.scale;
        let ey = y * self.scale;
        let c1x = p0x + (qx - p0x) * 2.0 / 3.0;
        let c1y = p0y + (qy - p0y) * 2.0 / 3.0;
        let c2x = ex + (qx - ex) * 2.0 / 3.0;
        let c2y = ey + (qy - ey) * 2.0 / 3.0;
        self.buf.push_str(&format!(
            "{c1x:.2} {c1y:.2} {c2x:.2} {c2y:.2} {ex:.2} {ey:.2} c "
        ));
        self.cx = ex;
        self.cy = ey;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let s = self.scale;
        self.buf.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
            x1 * s,
            y1 * s,
            x2 * s,
            y2 * s,
            x * s,
            y * s
        ));
        self.cx = x * s;
        self.cy = y * s;
    }

    fn close(&mut self) {
        self.buf.push_str("h ");
        self.cx = self.sx;
        self.cy = self.sy;
    }
}

/// The character's UTF-16BE hex encoding for a `/ToUnicode` `bfchar`
/// target (ISO 32000-1 §9.10.2): BMP scalars as 4 hex digits, astral
/// ones as a surrogate pair (8 hex digits).
fn utf16be_hex(ch: char) -> String {
    let u = ch as u32;
    if u <= 0xFFFF {
        format!("{u:04X}")
    } else {
        let v = u - 0x10000;
        format!("{:04X}{:04X}", 0xD800 + (v >> 10), 0xDC00 + (v & 0x3FF))
    }
}

impl FontBook {
    /// Builds every Type 3 font the document needs: `used` maps each
    /// style slot to the exact character set the layout placed.
    /// Printable ASCII/Latin-1 characters (codes 32..=255) take their
    /// code point; the rest take sequential codes from a 1..=31 pool,
    /// chunked 31 characters per font instance (the single-byte
    /// encoding cap minus the code-point range).
    pub(crate) fn build_fonts(
        &self,
        doc: &mut PdfDoc,
        used: &HashMap<StyleKey, BTreeSet<char>>,
    ) -> FontTable {
        let mut table = FontTable {
            instances: Vec::new(),
            codes: HashMap::new(),
            by_key: HashMap::new(),
        };
        let mut instance_seq = 0usize;

        // Phase 1: route characters a face cannot cover along the
        // same fallback chain the layout side uses
        // (`FontBook::resolved_face_of`): CJK first, then the
        // symbol/emoji face (issue #141) — another family's glyph
        // beats a notdef box. A character no face covers stays put
        // and emits a width-only charproc (never a panic, never a
        // tofu box).
        let mut effective: HashMap<StyleKey, BTreeSet<char>> = HashMap::new();
        let mut moved: Vec<(StyleKey, char, StyleKey)> = Vec::new();
        for (key, chars) in used {
            for &ch in chars {
                let covered = self
                    .entry_of(*key)
                    .is_some_and(|entry| entry.face.glyph_index(ch).is_some());
                let mut target = None;
                if !covered {
                    for role in [Role::Cjk, Role::Symbol] {
                        if role == key.role {
                            continue;
                        }
                        let alt = StyleKey::new(role, key.bold, key.italic);
                        if self
                            .entry_of(alt)
                            .is_some_and(|entry| entry.face.glyph_index(ch).is_some())
                        {
                            target = Some(alt);
                            break;
                        }
                    }
                }
                match target {
                    Some(alt) => {
                        effective.entry(alt).or_default().insert(ch);
                        moved.push((*key, ch, alt));
                    }
                    None => {
                        effective.entry(*key).or_default().insert(ch);
                    }
                }
            }
        }

        let mut keys: Vec<&StyleKey> = effective.keys().collect();
        keys.sort();
        for key in keys {
            let Some(chars) = effective.get(key) else {
                continue;
            };
            let Some(resolved) = self.faces.get(key) else {
                continue;
            };
            let Some(entry) = self.entries.get(resolved.entry) else {
                continue;
            };
            let face = &entry.face;
            let scale = 1000.0 / face.units_per_em().max(1) as f32;

            // Code assignment: printable ASCII/Latin-1 characters
            // (32..=255) take their own code point as the code, so
            // the content stream's literal strings carry readable
            // text (viewers can extract it; the escaping rules are
            // visible in the artifact). Everything else — control
            // characters, CJK, extended glyphs — takes sequential
            // codes from the 1..=31 pool, which never collides with
            // code-point codes; 31 characters per instance chunk.
            let all: Vec<char> = chars.iter().copied().collect();
            let pointable: Vec<(char, u32)> = all
                .iter()
                .copied()
                .filter(|c| (32..=255).contains(&(*c as u32)))
                .map(|c| (c, c as u32))
                .collect();
            let fallback: Vec<char> = all
                .iter()
                .copied()
                .filter(|c| !(32..=255).contains(&(*c as u32)))
                .collect();

            if let Some(&(_, first)) = pointable.first() {
                let last = pointable[pointable.len() - 1].1;
                self.build_instance(
                    doc,
                    &mut table,
                    &mut instance_seq,
                    *key,
                    face,
                    scale,
                    &pointable,
                    first,
                    last,
                );
            }
            for chunk in fallback.chunks(31) {
                let pairs: Vec<(char, u32)> = chunk
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (*c, (i + 1) as u32))
                    .collect();
                let last = pairs[pairs.len() - 1].1;
                self.build_instance(
                    doc,
                    &mut table,
                    &mut instance_seq,
                    *key,
                    face,
                    scale,
                    &pairs,
                    1,
                    last,
                );
            }
        }

        // Phase 3: aliases — a moved character must also resolve under
        // the key the layout placed it with (Body/Mono), pointing at
        // the CJK instance's code.
        for (orig, ch, target) in moved {
            if let Some(pair) = table.codes.get(&(target, ch)) {
                table.codes.insert((orig, ch), *pair);
            }
        }
        table
    }

    /// Builds one Type 3 font instance from `(char, code)` pairs: a
    /// charproc per code — the mandatory `d0` width operator followed
    /// by the auto-subset glyph outline with an `f` fill (ISO 32000-1
    /// §9.6.5; whitespace and missing glyphs keep a width-only
    /// program) — a sparse `/Differences` encoding, and `/Widths`
    /// covering `first..=last`. The instance object id lands in
    /// `table` (`instances`, `codes`, `by_key`).
    #[allow(clippy::too_many_arguments)]
    fn build_instance(
        &self,
        doc: &mut PdfDoc,
        table: &mut FontTable,
        instance_seq: &mut usize,
        key: StyleKey,
        face: &Face<'static>,
        scale: f32,
        pairs: &[(char, u32)],
        first: u32,
        last: u32,
    ) {
        *instance_seq += 1;
        let seq = *instance_seq;
        let mut charprocs = String::new();
        let mut differences = String::new();
        let mut widths = vec![0.0f32; (last - first + 1) as usize];
        // Union of the glyphs' bounding boxes, in text-space units; a
        // document of only whitespace degrades to a small fixed box.
        let mut bbox = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

        for &(ch, code) in pairs {
            let name = format!("c{code}");

            // The advance in text-space units.
            let units = face
                .glyph_index(ch)
                .and_then(|gid| face.glyph_hor_advance(gid))
                .or_else(|| face.glyph_hor_advance(GlyphId(0)))
                .unwrap_or((face.units_per_em().max(1) / 2) as u16);
            widths[(code - first) as usize] = units as f32 * scale;

            // The charproc: the mandatory `d0` width operator first
            // (ISO 32000-1 §9.6.5 — every Type 3 glyph procedure must
            // open with `d0`/`d1`; strict viewers refuse to render
            // without it), then the glyph's outline as a path program
            // with an `f` fill. A glyph the face cannot outline —
            // whitespace, a bitmap-only emoji, or a character no face
            // covers — keeps a width-only program: a correctly-
            // advanced blank instead of a `.notdef` tofu box (issue
            // #141).
            let mut program = format!("{:.2} 0 d0\n", widths[(code - first) as usize]);
            if let Some(gid) = face.glyph_index(ch) {
                let mut builder = PdfPath::new(scale);
                if let Some(rect) = face.outline_glyph(gid, &mut builder) {
                    if !builder.buf.is_empty() {
                        let lo_x = rect.x_min as f32 * scale;
                        let hi_x = rect.x_max as f32 * scale;
                        let lo_y = rect.y_min as f32 * scale;
                        let hi_y = rect.y_max as f32 * scale;
                        bbox[0] = bbox[0].min(lo_x);
                        bbox[1] = bbox[1].min(lo_y);
                        bbox[2] = bbox[2].max(hi_x);
                        bbox[3] = bbox[3].max(hi_y);
                        builder.buf.push('f');
                        program.push_str(&builder.buf);
                    }
                }
            }
            let proc = doc.add_stream("", program.as_bytes());
            charprocs.push_str(&format!(" /{name} {proc} 0 R"));
            differences.push_str(&format!(" {code} /{name}"));
        }

        // Issue #141: a /ToUnicode CMap mapping every assigned code
        // back to its Unicode scalar value (UTF-16BE hex per ISO
        // 32000-1 §9.10.2), so viewers can extract, copy, and search
        // CJK and emoji text that the 1..=31 code pool would
        // otherwise leave opaque.
        let mut cmap = String::from(
            "/CIDInit /ProcSet findresource begin\n\
             12 dict begin\n\
             begincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n\
             /CMapType 2 def\n\
             1 begincodespacerange\n\
             <00> <FF>\n\
             endcodespacerange\n",
        );
        // Gatekeeper G1 (issue #141): a single `beginbfchar …
        // endbfchar` section holds at most 100 mappings (ISO 32000-1
        // §9.10.3, Adobe TN #5014), and the pointable instance can
        // carry up to 224 entries (32..=255) — emit one section per
        // 100-entry chunk so strict viewers never reject or truncate
        // the CMap.
        for chunk in pairs.chunks(100) {
            cmap.push_str(&format!("{} beginbfchar\n", chunk.len()));
            for &(ch, code) in chunk {
                cmap.push_str(&format!("<{code:02X}> <{}>\n", utf16be_hex(ch)));
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        let to_unicode = doc.add_stream("/Type /CMap", cmap.as_bytes());

        let (ascent, descent) = self.descriptor_metrics(key);
        let italic_angle = if key.italic { -12 } else { 0 };
        if bbox[0] > bbox[2] {
            bbox = [-100.0, -200.0, 1200.0, 1000.0];
        }
        let descriptor = doc.add_dict(&format!(
            "<< /Type /FontDescriptor /FontName /SlateSub{seq} /Flags 4 /FontBBox [{:.2} {:.2} {:.2} {:.2}] /ItalicAngle {italic_angle} /Ascent {ascent} /Descent {descent} /StemV 80 /MissingWidth 500 >>",
            bbox[0], bbox[1], bbox[2], bbox[3]
        ));
        let width_text = widths
            .iter()
            .map(|w| format!("{w:.2}"))
            .collect::<Vec<_>>()
            .join(" ");
        let font = doc.add_dict(&format!(
            "<< /Type /Font /Subtype /Type3 /FontMatrix [0.001 0 0 0.001 0 0] /FontBBox [{:.2} {:.2} {:.2} {:.2}] /FontDescriptor {descriptor} 0 R /ToUnicode {to_unicode} 0 R /Encoding << /Type /Encoding /Differences [{differences} ] >> /FirstChar {first} /LastChar {last} /Widths [{width_text}] /CharProcs <<{charprocs} >> /Resources << >> >>",
            bbox[0], bbox[1], bbox[2], bbox[3]
        ));

        table.instances.push(font);
        for &(ch, code) in pairs {
            table.codes.insert((key, ch), (font, code as u8));
        }
        table.by_key.entry(key).or_default().push(font);
    }
}
