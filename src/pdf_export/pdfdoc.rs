//! Issue #135: the low-level PDF object model and serialization for
//! the offline export engine (design `render-theming-pdf` §5.5's
//! "direct minimal PDF 1.4/1.7 writer").
//!
//! The document is a flat list of objects: either raw bodies (dictionaries)
//! or FlateDecode-compressed streams (content streams, Type 3 glyph
//! programs, image planes). [`PdfDoc::build`] serializes the classic
//! cross-reference table + trailer, so the output is a valid PDF 1.7
//! file readable by every mainstream viewer.
//!
//! Pure logic — no GPUI, no I/O beyond in-memory buffers.

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;

/// One PDF object: a raw body or a compressed stream.
pub(crate) enum Entry {
    /// A complete object body as serialized bytes (without the
    /// `N 0 obj` / `endobj` framing, which [`PdfDoc::build`] adds).
    Raw(Vec<u8>),
    /// A stream object: the dictionary portion (serialized, *without*
    /// the `/Length` and `/Filter` keys — those are computed here) plus
    /// the uncompressed payload.
    Stream { dict: String, data: Vec<u8> },
}

/// A flat PDF document under construction. Object IDs are 1-based
/// positions in [`PdfDoc::objects`]; object 0 is reserved for the
/// free-list head by the xref table.
pub(crate) struct PdfDoc {
    objects: Vec<Entry>,
}

impl PdfDoc {
    pub(crate) fn new() -> Self {
        Self {
            objects: Vec::new(),
        }
    }

    /// Appends a raw object (dictionary or array body) and returns its
    /// 1-based ID.
    pub(crate) fn add(&mut self, body: Vec<u8>) -> u32 {
        self.objects.push(Entry::Raw(body));
        self.objects.len() as u32
    }

    /// Convenience for ASCII dictionary bodies.
    pub(crate) fn add_dict(&mut self, dict: &str) -> u32 {
        self.add(dict.as_bytes().to_vec())
    }

    /// Reserves the next object slot and returns its 1-based ID;
    /// [`PdfDoc::fill`] writes the body later. Needed for forward
    /// references — a page dictionary's `/Parent` must name the
    /// `/Pages` object before the kids exist.
    pub(crate) fn reserve(&mut self) -> u32 {
        self.objects.push(Entry::Raw(Vec::new()));
        self.objects.len() as u32
    }

    /// Writes the body of a slot returned by [`PdfDoc::reserve`].
    pub(crate) fn fill(&mut self, id: u32, body: Vec<u8>) {
        let slot = self.objects.get_mut(id as usize - 1);
        if let Some(Entry::Raw(dst)) = slot {
            *dst = body;
        }
    }

    /// Appends a zlib-compressed stream object (`/Filter /FlateDecode`)
    /// and returns its 1-based ID. `dict` must not already carry
    /// `/Length` or `/Filter`.
    pub(crate) fn add_stream(&mut self, dict: &str, data: &[u8]) -> u32 {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        // In-memory writes cannot fail; a panic here would be a bug in
        // flate2, not in export input.
        encoder.write_all(data).expect("in-memory zlib write");
        let compressed = encoder.finish().expect("in-memory zlib finish");
        self.objects.push(Entry::Stream {
            dict: format!(
                "<< {dict} /Filter /FlateDecode /Length {} >>",
                compressed.len()
            ),
            data: compressed,
        });
        self.objects.len() as u32
    }

    /// Serializes the whole document: header, every object, the classic
    /// xref table, the trailer (pointing at `root` and optionally
    /// `info`), and `startxref`.
    pub(crate) fn build(self, root: u32, info: Option<u32>) -> Vec<u8> {
        let count = self.objects.len();
        let mut out: Vec<u8> = Vec::with_capacity(4096 + count * 256);
        // PDF 1.7 header + a binary-comment line so naive tools treat
        // the file as binary (spec §7.5.2's recommended practice).
        out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");

        // Byte offset of every object's `N 0 obj` keyword, 1-based.
        let mut offsets = vec![0u32; count + 1];
        for (index, entry) in self.objects.iter().enumerate() {
            let id = index as u32 + 1;
            offsets[id as usize] = out.len() as u32;
            match entry {
                Entry::Raw(body) => {
                    write!(out, "{id} 0 obj\n").expect("vec write");
                    out.extend_from_slice(body);
                    out.extend_from_slice(b"\nendobj\n");
                }
                Entry::Stream { dict, data } => {
                    write!(out, "{id} 0 obj\n{dict}\nstream\n").expect("vec write");
                    out.extend_from_slice(data);
                    out.extend_from_slice(b"\nendstream\nendobj\n");
                }
            }
        }

        // The classic xref table: every entry exactly 20 bytes
        // (`nnnnnnnnnn ggggg n\r\n`-shaped; the spec accepts the
        // two-byte end-of-line variants, we use "n \n" uniformly).
        let xref_offset = out.len();
        write!(out, "xref\n0 {}\n", count + 1).expect("vec write");
        out.extend_from_slice(b"0000000000 65535 f \n");
        for id in 1..=count {
            write!(out, "{:010} 00000 n \n", offsets[id]).expect("vec write");
        }

        let mut trailer = format!("trailer\n<< /Size {} /Root {root} 0 R", count + 1);
        if let Some(info) = info {
            trailer.push_str(&format!(" /Info {info} 0 R"));
        }
        trailer.push_str(" >>\n");
        write!(out, "{trailer}startxref\n{xref_offset}\n%%EOF\n").expect("vec write");
        out
    }
}

/// Escapes `text` for a PDF literal string: the backslash, parentheses,
/// and control bytes are escaped; bytes ≥ 127 pass through raw (PDF
/// strings are byte-oriented, and our glyph codes occupy 1..=254).
pub(crate) fn escape_string(text: &[u8]) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut i = 0usize;
    while i < text.len() {
        let byte = text[i];
        if byte < 0x80 {
            match byte {
                b'(' => out.push_str("\\("),
                b')' => out.push_str("\\)"),
                b'\\' => out.push_str("\\\\"),
                b'\n' => out.push_str("\\n"),
                b'\r' => out.push_str("\\r"),
                b'\t' => out.push_str("\\t"),
                0x00..=0x1f => out.push_str(&format!("\\{byte:03o}")),
                _ => out.push(byte as char),
            }
            i += 1;
            continue;
        }
        // High byte: pass the whole UTF-8 character through — the
        // document text is UTF-8, and a multi-byte character must
        // stay one character (a byte-wise push would split `é` into
        // `Ã©`). A stray non-UTF-8 byte degrades to its latin-1
        // char, which is still a parseable literal byte.
        let char_len = utf8_char_len(byte);
        match std::str::from_utf8(&text[i..(i + char_len).min(text.len())]) {
            Ok(s) => {
                out.push_str(s);
                i += char_len;
            }
            Err(_) => {
                out.push(byte as char);
                i += 1;
            }
        }
    }
    out
}

/// The declared length of the UTF-8 character starting with `first`,
/// clamped to what a well-formed encoder would emit.
fn utf8_char_len(first: u8) -> usize {
    if first >= 0xf0 {
        4
    } else if first >= 0xe0 {
        3
    } else if first >= 0xc0 {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The serialization is a well-formed PDF 1.7 file: magic header,
    /// one xref entry per object plus the free head, a trailer whose
    /// `/Root` points at the catalog, and `startxref` at the xref
    /// keyword's byte offset.
    #[test]
    fn build_produces_a_well_formed_file() {
        let mut doc = PdfDoc::new();
        let stream = doc.add_stream("/Type /XObject", b"payload bytes");
        let root = doc.add_dict("<< /Type /Catalog >>");
        let bytes = doc.build(root, None);

        assert!(bytes.starts_with(b"%PDF-1.7\n"), "magic header");
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.contains("1 0 obj\n<< /Type /XObject /Filter /FlateDecode /Length"),
            "stream dict"
        );
        assert!(
            text.contains("2 0 obj\n<< /Type /Catalog >>\nendobj\n"),
            "raw dict"
        );
        assert!(text.contains("xref\n0 3\n"), "xref size covers free head");
        assert!(
            text.contains(&format!("trailer\n<< /Size 3 /Root {root} 0 R >>")),
            "trailer"
        );
        assert!(text.ends_with("%%EOF\n"), "EOF marker");

        // startxref points exactly at the "xref" keyword.
        let start = text.rfind("startxref\n").expect("startxref");
        let offset: usize = text[start + "startxref\n".len()..]
            .lines()
            .next()
            .expect("offset line")
            .trim()
            .parse()
            .expect("offset");
        assert_eq!(&bytes[offset..offset + 4], b"xref", "startxref offset");
        assert!(stream >= 1);
    }

    /// String escaping keeps literal strings parseable: parentheses,
    /// backslashes, and control bytes are escaped; printable ASCII and
    /// high bytes pass through.
    #[test]
    fn escaping_pins_the_literal_string_rules() {
        assert_eq!(escape_string(b"a(b)c\\d"), "a\\(b\\)c\\\\d");
        assert_eq!(escape_string(b"\x01\x1f"), "\\001\\037");
        assert_eq!(escape_string(b"\xc3\xa9"), "é");
        assert_eq!(escape_string(b""), "");
    }
}
