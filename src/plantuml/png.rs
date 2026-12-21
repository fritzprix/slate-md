use std::io::{self, Read};


use super::probe::{find_sub, MAX_SCAN};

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

/// Read from `reader` until one complete PNG is available. `Ok(None)`
/// means EOF hit first (the daemon died mid-stream or emitted no
/// image). Bytes after the image are discarded: the protocol is one
/// diagram per request, and any stray trailing output would be skipped
/// by the next scan anyway.
pub(crate) fn read_one_image(reader: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut overflow_checked = false;
    loop {
        if let Some((img, _consumed)) = scan_png(&buf) {
            return Ok(Some(img));
        }
        if !overflow_checked && buf.len() > MAX_SCAN {
            overflow_checked = true;
            if find_sub(&buf, PNG_SIG).is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "plantuml produced no PNG (output started with: {})",
                        garbage_snippet(&buf)
                    ),
                ));
            }
        }
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(None),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

// ----- system probes (issue #4 change 4) -----
