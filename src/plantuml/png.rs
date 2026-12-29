use super::probe::find_sub;

/// PNG signature and the terminal IEND chunk (length + type + CRC).
pub(crate) const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";

pub(crate) const PNG_IEND: &[u8] = b"\x00\x00\x00\x00IEND\xaeB`\x82";

/// Extract one complete PNG (signature through IEND inclusive) from
/// `buf`. Returns the image bytes and how many bytes of `buf` the scan
/// consumed (everything up to and including the image). Non-image bytes
/// before the signature are skipped, not returned; a buffer without a
/// complete image yields `None` (the caller reads more).
pub(crate) fn scan_png(buf: &[u8]) -> Option<(Vec<u8>, usize)> {
    let start = find_sub(buf, PNG_SIG)?;
    let end = find_sub(&buf[start + PNG_SIG.len()..], PNG_IEND)?;
    let img_len = PNG_SIG.len() + end + PNG_IEND.len();
    Some((buf[start..start + img_len].to_vec(), start + img_len))
}

/// A one-line, length-capped excerpt of non-image output, for failure
/// hints when the daemon emits text instead of a PNG.
pub(crate) fn garbage_snippet(buf: &[u8]) -> String {
    let head = String::from_utf8_lossy(&buf[..buf.len().min(200)]);
    let one_line = head.replace('\n', " ").replace('\r', " ");
    one_line.chars().take(160).collect()
}

// ----- system probes (issue #4 change 4) -----
