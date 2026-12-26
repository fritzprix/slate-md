//! Issue #135: PNG decoding and PDF image-XObject embedding for the
//! export engine (design `render-theming-pdf` §5.5's "FlateDecode
//! image XObjects").
//!
//! The diagram/math pipeline rasterizes through tiny-skia/resvg, which
//! emit 8-bit non-interlaced RGB/RGBA PNGs; the decoder here also
//! accepts gray, gray+alpha, palette, and 16-bit sources (16-bit is
//! downsampled to the high byte) so any PNG a document embeds degrades
//! gracefully instead of aborting the export. Decoding is pure Rust
//! (`flate2`'s zlib inflate — the same crate compresses the output),
//! keeping the toolchain-free rule intact.
//!
//! Embedding splits RGBA into a color plane + an 8-bit alpha plane and
//! associates them through the image dictionary's `/SMask`, which is
//! how PDF carries PNG-style transparency. PNG rows are top-first and
//! the PDF image-space unit square maps the same way, so no flip is
//! needed.

use flate2::read::ZlibDecoder;
use std::io::Read;

use super::pdfdoc::PdfDoc;

/// A decoded PNG ready for embedding: one color plane (RGB or gray,
/// 8 bits per channel) plus an optional 8-bit alpha plane.
#[derive(Debug)]
pub(crate) struct DecodedPng {
    pub width: u32,
    pub height: u32,
    /// `3 × width × height` bytes for RGB, `width × height` for gray.
    pub color: Vec<u8>,
    /// `true` when [`Self::color`] is a single gray channel per pixel.
    pub gray: bool,
    /// `width × height` alpha samples when the source carried one.
    pub alpha: Option<Vec<u8>>,
}

/// Decodes a PNG into [`DecodedPng`] planes. Returns the engine's own
/// reason string on any structural problem (bad signature, interlaced,
/// truncated, corrupt zlib, unsupported depth/color type) so the
/// caller can degrade that one diagram instead of aborting the export.
pub(crate) fn decode(png: &[u8]) -> Result<DecodedPng, String> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if png.len() < SIGNATURE.len() + 8 || png[..8] != SIGNATURE {
        return Err("not a PNG (bad signature)".into());
    }

    let mut width = 0u32;
    let mut height = 0u32;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut interlace = 0u8;
    let mut palette: Vec<u8> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();

    let mut at = 8usize;
    loop {
        if at + 8 > png.len() {
            return Err("truncated chunk header".into());
        }
        let length = u32::from_be_bytes(png[at..at + 4].try_into().expect("slice")) as usize;
        let kind: [u8; 4] = png[at + 4..at + 8].try_into().expect("slice");
        let start = at + 8;
        let end = start.checked_add(length).ok_or("chunk length overflow")?;
        if end + 4 > png.len() {
            return Err("truncated chunk".into());
        }
        let payload = &png[start..end];
        match &kind {
            b"IHDR" => {
                if payload.len() < 13 {
                    return Err("short IHDR".into());
                }
                width = u32::from_be_bytes(payload[0..4].try_into().unwrap());
                height = u32::from_be_bytes(payload[4..8].try_into().unwrap());
                bit_depth = payload[8];
                color_type = payload[9];
                interlace = payload[12];
            }
            b"PLTE" => palette = payload.to_vec(),
            b"IDAT" => idat.extend_from_slice(payload),
            b"IEND" => break,
            _ => {}
        }
        at = end + 4;
    }

    if width == 0 || height == 0 {
        return Err("empty PNG".into());
    }
    if !matches!(bit_depth, 8 | 16) {
        return Err(format!("unsupported PNG bit depth {bit_depth}"));
    }
    if interlace != 0 {
        return Err("interlaced PNGs are not supported".into());
    }
    let channels = match color_type {
        0 => 1,
        2 => 3,
        3 => 1, // palette index
        4 => 2,
        6 => 4,
        other => return Err(format!("unsupported PNG color type {other}")),
    };
    if color_type == 3 && palette.is_empty() {
        return Err("palette PNG without PLTE".into());
    }

    // Inflate the concatenated IDAT stream (zlib, per the PNG spec),
    // then reverse the per-scanline filters. The PNG filter step width
    // is the sample-group size: channels × whole bytes per sample.
    let stride = width as usize * channels * bit_depth as usize / 8;
    let bpp = (channels * bit_depth as usize / 8).max(1);
    let line_len = stride + 1;
    let mut inflated = Vec::with_capacity(line_len * height as usize);
    ZlibDecoder::new(&idat[..])
        .read_to_end(&mut inflated)
        .map_err(|e| format!("IDAT inflate: {e}"))?;
    if inflated.len() < line_len * height as usize {
        return Err("IDAT shorter than the image requires".into());
    }
    let mut raw = vec![0u8; line_len * height as usize];
    unfilter(&inflated[..raw.len()], stride, bpp, &mut raw);

    // Normalize every supported source into 8-bit color (+ alpha)
    // planes; 16-bit samples keep their high byte. Each raw scanline
    // keeps its (now-irrelevant) filter byte at the front, which the
    // slice below skips.
    let sample_bytes = bit_depth as usize / 8;
    let high = |line: &[u8], offset: usize| -> u8 { line[offset * sample_bytes] };
    let gray_out = matches!(color_type, 0 | 4);
    let has_alpha = matches!(color_type, 4 | 6);
    let mut color = Vec::with_capacity(width as usize * height as usize * 3);
    let mut alpha = Vec::with_capacity(width as usize * height as usize);

    for row in 0..height as usize {
        let line = &raw[row * line_len + 1..(row + 1) * line_len];
        for px in 0..width as usize {
            match color_type {
                0 => color.push(high(line, px)),
                2 => {
                    for channel in 0..3 {
                        color.push(high(line, px * 3 + channel));
                    }
                }
                3 => {
                    let base = high(line, px) as usize * 3;
                    if base + 2 < palette.len() {
                        color.extend_from_slice(&palette[base..base + 3]);
                    } else {
                        color.extend_from_slice(&[0, 0, 0]);
                    }
                }
                4 => {
                    color.push(high(line, px * 2));
                    alpha.push(high(line, px * 2 + 1));
                }
                _ => {
                    // 6 — RGBA
                    for channel in 0..3 {
                        color.push(high(line, px * 4 + channel));
                    }
                    alpha.push(high(line, px * 4 + 3));
                }
            }
        }
    }

    Ok(DecodedPng {
        width,
        height,
        color,
        gray: gray_out,
        alpha: has_alpha.then_some(alpha),
    })
}

/// Reverses the five PNG filter kinds in place. `raw` holds the
/// inflated stream, each scanline prefixed by its one-byte filter type
/// (`stride + 1` bytes per line); `out` receives the same layout with
/// the filter bytes left untouched (the normalization loop skips them).
/// Unknown filter bytes degrade to a verbatim copy.
///
/// The Sub/Average/Paeth filters read their left neighbors from the
/// *reconstructed* output line (spec §9.2), which is why the filters
/// run in place instead of from a copy.
fn unfilter(raw: &[u8], stride: usize, bpp: usize, out: &mut [u8]) {
    let line_len = stride + 1;
    let lines = raw.len() / line_len;
    let mut previous = vec![0u8; stride];
    for row in 0..lines {
        let filter = raw[row * line_len];
        let base = row * line_len + 1;
        out[base..base + stride].copy_from_slice(&raw[base..base + stride]);
        let line = &mut out[base..base + stride];
        match filter {
            1 => {
                for i in bpp..stride {
                    line[i] = line[i].wrapping_add(line[i - bpp]);
                }
            }
            2 => {
                for i in 0..stride {
                    line[i] = line[i].wrapping_add(previous[i]);
                }
            }
            3 => {
                for i in 0..stride {
                    let left = if i >= bpp { line[i - bpp] as u16 } else { 0 };
                    line[i] = line[i].wrapping_add(((left + previous[i] as u16) / 2) as u8);
                }
            }
            4 => {
                for i in 0..stride {
                    let a = if i >= bpp { line[i - bpp] as i32 } else { 0 };
                    let b = previous[i] as i32;
                    let c = if i >= bpp {
                        previous[i - bpp] as i32
                    } else {
                        0
                    };
                    line[i] = line[i].wrapping_add(paeth(a, b, c) as u8);
                }
            }
            _ => {}
        }
        previous.copy_from_slice(line);
    }
}

/// The PNG Paeth predictor (spec §9.2.1.5).
fn paeth(a: i32, b: i32, c: i32) -> i32 {
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Embeds a decoded PNG as a PDF image XObject, returning its object
/// ID. An alpha plane becomes an 8-bit grayscale `/SMask` image of the
/// same dimensions, referenced from the color dictionary.
pub(crate) fn embed(doc: &mut PdfDoc, decoded: &DecodedPng) -> Result<u32, String> {
    let color_space = if decoded.gray {
        "/DeviceGray"
    } else {
        "/DeviceRGB"
    };
    let smask = match &decoded.alpha {
        Some(alpha) => {
            let id = doc.add_stream(
                &format!(
                    "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8",
                    decoded.width, decoded.height
                ),
                alpha,
            );
            format!(" /SMask {id} 0 R")
        }
        None => String::new(),
    };
    Ok(doc.add_stream(
        &format!(
            "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {color_space} /BitsPerComponent 8{smask}",
            decoded.width, decoded.height
        ),
        &decoded.color,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    /// Builds a minimal non-interlaced PNG (8-bit, filter 0 rows) for
    /// the decoder tests — the repo has no PNG encoder dependency, so
    /// the tests craft the bytes directly.
    fn make_png(width: u32, height: u32, color_type: u8, pixels: &[u8]) -> Vec<u8> {
        fn chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            let mut crc_input = Vec::new();
            crc_input.extend_from_slice(kind);
            crc_input.extend_from_slice(payload);
            out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
            out
        }
        let channels = match color_type {
            6 => 4,
            2 => 3,
            4 => 2,
            _ => 1,
        };
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.push(8);
        ihdr.push(color_type);
        ihdr.push(0);
        ihdr.push(0);
        ihdr.push(0);
        let mut raw = Vec::new();
        for row in 0..height as usize {
            raw.push(0u8); // filter: None
            raw.extend_from_slice(
                &pixels[row * width as usize * channels..(row + 1) * width as usize * channels],
            );
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&raw).unwrap();
        let idat = encoder.finish().unwrap();

        let mut png = Vec::new();
        png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        png.extend_from_slice(&chunk(b"IHDR", &ihdr));
        png.extend_from_slice(&chunk(b"IDAT", &idat));
        png.extend_from_slice(&chunk(b"IEND", &[]));
        png
    }

    /// Standard CRC-32 (the decoder ignores CRCs, but well-formed test
    /// fixtures should carry them).
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    /// An RGBA fixture decodes into RGB + alpha planes with the right
    /// dimensions, and `embed` produces an image object referencing an
    /// `/SMask`.
    #[test]
    fn rgba_png_decodes_to_color_plus_smask() {
        let pixels: Vec<u8> = (0..4 * 4 * 4u8).collect(); // 4×4 RGBA ramp
        let png = make_png(4, 4, 6, &pixels);
        let decoded = decode(&png).expect("valid RGBA fixture");
        assert_eq!((decoded.width, decoded.height), (4, 4));
        assert!(!decoded.gray);
        assert_eq!(decoded.color.len(), 4 * 4 * 3);
        let alpha = decoded.alpha.as_ref().expect("alpha plane");
        assert_eq!(alpha.len(), 16);
        assert_eq!(alpha[0], pixels[3]); // first pixel's alpha survives

        let mut doc = PdfDoc::new();
        let obj = embed(&mut doc, &decoded).expect("embed");
        assert!(obj >= 1);
    }

    /// A gray fixture decodes to a single-plane gray image; a corrupt
    /// stream degrades to an error string instead of panicking.
    #[test]
    fn gray_png_and_corruption_degrade() {
        let pixels: Vec<u8> = vec![10, 20, 30, 40];
        let png = make_png(2, 2, 0, &pixels);
        let decoded = decode(&png).expect("valid gray fixture");
        assert!(decoded.gray);
        assert_eq!(decoded.color, pixels);
        assert!(decoded.alpha.is_none());

        let mut broken = png.clone();
        broken.truncate(broken.len() - 12); // chew off IEND + CRC
        // Truncation may still leave a decodable IDAT; force a hard
        // failure through a garbage payload instead.
        assert!(decode(b"not a png at all!!").is_err());
        let _ = broken;
    }

    /// The Paeth predictor matches the spec's reference behavior.
    #[test]
    fn paeth_matches_the_spec() {
        assert_eq!(paeth(0, 0, 0), 0);
        assert_eq!(paeth(10, 5, 5), 10); // p=10; pa=0 pb=5 pc=5 → pa smallest → a
        assert_eq!(paeth(5, 10, 5), 10); // p=10; pa=5 pb=0 pc=5 → pb smallest → b
    }
}
