//! Inline image classification, path resolution, caps, cache keys, and
//! decode (issue #169, M1; issue #170, M2 format + source extensions of
//! `docs/features/image-display`).
//!
//! Classification and path resolution are pure: no GPUI, no network.
//! File I/O, PNG/JPEG/WebP/GIF decode, SVG rasterization (usvg), and
//! the remote `https://` fetch run on the surface worker (preview) or
//! the PDF export worker, never on the UI thread. Remote sources fetch
//! only when the `remote_images` setting is on (REQ-004, ADR-01
//! default off) with the D-07 guardrails — 10 s timeout, 10 MB body
//! cap, at most 3 redirects, no auth/cookies. Every failure degrades
//! with an [`ImageReason`] (REQ-006).

use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use image::imageops::FilterType;
use image::{ImageFormat, ImageReader, RgbaImage};
use sha2::{Digest, Sha256};

/// Per-image byte cap (SPEC REQ-005). The remote body cap is the same
/// 10 MB (REQ-004 / D-07). A source larger than this degrades with
/// [`ImageReason::TooLarge`] before decode.
pub(crate) const MAX_BYTES: usize = 10 * 1024 * 1024;

/// Pixel cap: oversized rasters are downscaled so `width * height`
/// stays at or under this budget (SPEC REQ-005).
pub(crate) const MAX_PIXELS: u64 = 16_777_216;

/// Issue #170 (REQ-004 / D-07): the remote fetch guardrails — a
/// 10 s timeout per request and at most 3 redirect hops. The timeout
/// bounds worst-case worker occupancy (D-07); the redirect cap keeps
/// a redirect loop from pinning the worker.
pub(crate) const REMOTE_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const MAX_REDIRECTS: usize = 3;

/// Closed set of decode/resolve failures. Each variant maps onto one
/// of the five REQ-006 user-facing strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImageReason {
    NotFound,
    UnsupportedFormat,
    TooLarge {
        bytes: usize,
        pixels: u64,
    },
    RemoteDisabled,
    // Issue #170: the remote fetch constructs these (M2); the M1
    // comment kept them out of the build until then.
    FetchTimeout,
    /// Issue #170: a remote fetch that did not produce a decodable
    /// 2xx body. `code` is the HTTP status; `0` marks a transport
    /// failure that never reached an HTTP response (DNS, TLS,
    /// connection refused) — every variant shows "fetch failed"
    /// (REQ-006's closed set has no separate network string).
    FetchHttp {
        code: u16,
    },
    RedirectLimit,
    Io {
        msg: String,
    },
}

impl ImageReason {
    /// REQ-006 user-facing message. Internal variants collapse onto
    /// the five documented strings.
    pub(crate) fn user_message(&self) -> &'static str {
        match self {
            ImageReason::NotFound | ImageReason::Io { .. } => "file not found",
            ImageReason::UnsupportedFormat => "unsupported format",
            ImageReason::TooLarge { .. } => "too large",
            ImageReason::RemoteDisabled => "remote images disabled",
            ImageReason::FetchTimeout
            | ImageReason::FetchHttp { .. }
            | ImageReason::RedirectLimit => "fetch failed",
        }
    }

    /// Every variant, for the REQ-006 enumeration test.
    #[cfg(test)]
    pub(crate) fn all_for_test() -> Vec<ImageReason> {
        vec![
            ImageReason::NotFound,
            ImageReason::UnsupportedFormat,
            ImageReason::TooLarge {
                bytes: MAX_BYTES + 1,
                pixels: 0,
            },
            ImageReason::RemoteDisabled,
            ImageReason::FetchTimeout,
            ImageReason::FetchHttp { code: 404 },
            ImageReason::RedirectLimit,
            ImageReason::Io {
                msg: "permission denied".into(),
            },
        ]
    }
}

/// Classified image destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImageSource {
    Local { path: PathBuf },
    Data { mime: String, bytes: Vec<u8> },
    Remote { url: String },
}

/// Cache identity for one decoded image (SPEC REQ-005).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ImageIdentity {
    Local {
        path: PathBuf,
        mtime_secs: u64,
        size: u64,
    },
    Data {
        hash: [u8; 32],
    },
    Remote {
        url: String,
    },
}

/// Display scale: never upscale past source size (SPEC REQ-005).
pub(crate) fn display_scale(preview_width_px: f32, source_width_px: f32) -> f32 {
    if source_width_px <= 0.0 {
        return 1.0;
    }
    (preview_width_px / source_width_px).min(1.0)
}

/// Classify a markdown image destination. `data:` URIs decode here
/// (size-checked); local paths stay unresolved until [`resolve_local`].
pub(crate) fn classify(dest: &str) -> Result<ImageSource, ImageReason> {
    let trimmed = dest.trim();
    if trimmed.is_empty() {
        return Err(ImageReason::NotFound);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Ok(ImageSource::Remote {
            url: trimmed.to_string(),
        });
    }
    if let Some(rest) = trimmed.strip_prefix("data:") {
        return classify_data(rest);
    }
    let path = if let Some(stripped) = trimmed.strip_prefix("file://") {
        crate::link_routing::percent_decode(stripped)
    } else {
        crate::link_routing::percent_decode(trimmed)
    };
    Ok(ImageSource::Local {
        path: PathBuf::from(path),
    })
}

fn classify_data(rest: &str) -> Result<ImageSource, ImageReason> {
    let Some((meta, payload)) = rest.split_once(',') else {
        return Err(ImageReason::UnsupportedFormat);
    };
    let meta_lower = meta.to_ascii_lowercase();
    if !meta_lower.contains(";base64") {
        return Err(ImageReason::UnsupportedFormat);
    }
    let mime = meta_lower
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    // Issue #170 (M2): the mime whitelist tracks the decode set —
    // PNG/JPEG (M1) plus WebP, GIF, and SVG (the `data:` branch of
    // [`decode_bytes`]'s format handling).
    if mime != "image/png"
        && mime != "image/jpeg"
        && mime != "image/jpg"
        && mime != "image/webp"
        && mime != "image/gif"
        && mime != "image/svg+xml"
    {
        return Err(ImageReason::UnsupportedFormat);
    }
    let bytes = decode_base64(payload).map_err(|_| ImageReason::UnsupportedFormat)?;
    if bytes.len() > MAX_BYTES {
        return Err(ImageReason::TooLarge {
            bytes: bytes.len(),
            pixels: 0,
        });
    }
    Ok(ImageSource::Data { mime, bytes })
}

/// Resolve a local path per REQ-003: saved doc → document directory;
/// unsaved buffer → current working directory; `..` is allowed;
/// absolute paths stay absolute.
pub(crate) fn resolve_local(path: &Path, base_dir: Option<&Path>) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    let base = match base_dir {
        Some(dir) => dir.to_path_buf(),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    };
    base.join(path)
}

/// Build the cache identity for `dest`. Local files contribute
/// canonical path + mtime + size so an edit invalidates the entry.
/// Missing files still produce a key (mtime/size 0) so the worker can
/// record [`ImageReason::NotFound`].
pub(crate) fn cache_identity(
    dest: &str,
    base_dir: Option<&Path>,
) -> Result<ImageIdentity, ImageReason> {
    match classify(dest)? {
        ImageSource::Remote { url } => Ok(ImageIdentity::Remote { url }),
        ImageSource::Data { bytes, .. } => {
            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            Ok(ImageIdentity::Data {
                hash: hasher.finalize().into(),
            })
        }
        ImageSource::Local { path } => {
            let resolved = resolve_local(&path, base_dir);
            let canonical = fs::canonicalize(&resolved).unwrap_or(resolved);
            match fs::metadata(&canonical) {
                Ok(meta) => {
                    let mtime_secs = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    Ok(ImageIdentity::Local {
                        path: canonical,
                        mtime_secs,
                        size: meta.len(),
                    })
                }
                Err(_) => Ok(ImageIdentity::Local {
                    path: canonical,
                    mtime_secs: 0,
                    size: 0,
                }),
            }
        }
    }
}

/// SHA-256 cache key for the surface LRU.
pub(crate) fn cache_key(dest: &str, base_dir: Option<&Path>) -> Result<[u8; 32], ImageReason> {
    let identity = cache_identity(dest, base_dir)?;
    let mut hasher = Sha256::new();
    hasher.update(b"image");
    hasher.update([0xff]);
    match identity {
        ImageIdentity::Local {
            path,
            mtime_secs,
            size,
        } => {
            hasher.update(b"local");
            hasher.update([0xff]);
            hasher.update(path_key_bytes(&path));
            hasher.update([0xff]);
            hasher.update(mtime_secs.to_le_bytes());
            hasher.update(size.to_le_bytes());
        }
        ImageIdentity::Data { hash } => {
            hasher.update(b"data");
            hasher.update([0xff]);
            hasher.update(hash);
        }
        ImageIdentity::Remote { url } => {
            hasher.update(b"remote");
            hasher.update([0xff]);
            hasher.update(url.as_bytes());
        }
    }
    Ok(hasher.finalize().into())
}

/// Issue #170: `true` when `dest` is an `http://`/`https://` source —
/// the destinations the `remote_images` setting gates (REQ-004). The
/// surface engine uses it to skip the worker submission and to fail
/// the snapshot immediately when the setting is off.
pub(crate) fn is_remote(dest: &str) -> bool {
    matches!(classify(dest), Ok(ImageSource::Remote { .. }))
}

fn path_key_bytes(path: &Path) -> Vec<u8> {
    // Windows separators and UNC paths normalize before cache keying
    // (SPEC constraints).
    path.to_string_lossy().replace('\\', "/").into_bytes()
}

/// Issue #170: the injected-remote-transport seam (REQ-004's "or
/// injected transport" acceptance criterion). Production is
/// [`ureq_fetch`]; tests pass canned closures through
/// [`load_and_decode_with_remote`]. The guardrails (timeout / body
/// cap / redirect cap) are the transport's job — an injected closure
/// simulates a breach by returning the matching [`ImageReason`].
pub(crate) type RemoteFetch<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, ImageReason>;

/// Load and decode one image source to RGBA8, applying byte and pixel
/// caps. Never panics: every failure is an [`ImageReason`]. The remote
/// branch fetches through the production ureq transport when
/// `remote_images` is on (REQ-004); the setting off degrades with
/// [`ImageReason::RemoteDisabled`] before any socket opens.
pub(crate) fn load_and_decode(
    dest: &str,
    base_dir: Option<&Path>,
    remote_images: bool,
) -> Result<RgbaImage, ImageReason> {
    load_and_decode_with_remote(dest, base_dir, remote_images, &ureq_fetch)
}

/// [`load_and_decode`] with an injected remote transport. The fetch
/// runs here — on the caller's thread, which in production is the
/// surface or PDF-export worker, never the UI thread (REQ-005).
pub(crate) fn load_and_decode_with_remote(
    dest: &str,
    base_dir: Option<&Path>,
    remote_images: bool,
    fetch: RemoteFetch<'_>,
) -> Result<RgbaImage, ImageReason> {
    match classify(dest)? {
        ImageSource::Remote { url } => {
            if !remote_images {
                return Err(ImageReason::RemoteDisabled);
            }
            let bytes = fetch(&url)?;
            // The production transport already streams with the cap;
            // the check keeps an injected oversized body from
            // reaching the decoder (SPEC: remote bodies are
            // size-checked before full decode).
            if bytes.len() > MAX_BYTES {
                return Err(ImageReason::TooLarge {
                    bytes: bytes.len(),
                    pixels: 0,
                });
            }
            decode_bytes(&bytes)
        }
        ImageSource::Data { bytes, .. } => decode_bytes(&bytes),
        ImageSource::Local { path } => {
            let resolved = resolve_local(&path, base_dir);
            // Cap the read at MAX_BYTES + 1 so an oversized local file
            // cannot allocate unboundedly before the cap check below.
            let mut file = fs::File::open(&resolved).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    ImageReason::NotFound
                } else {
                    ImageReason::Io { msg: e.to_string() }
                }
            })?;
            let mut bytes = Vec::new();
            file.by_ref()
                .take((MAX_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|e| ImageReason::Io { msg: e.to_string() })?;
            if bytes.len() > MAX_BYTES {
                return Err(ImageReason::TooLarge {
                    bytes: bytes.len(),
                    pixels: 0,
                });
            }
            decode_bytes(&bytes)
        }
    }
}

/// Issue #170 (REQ-004 / D-07): the production remote transport — the
/// only code in this module that opens a socket. Guardrails: a
/// 10 s timeout, a 10 MB streaming body cap, at most
/// [`MAX_REDIRECTS`] redirect hops with every resolved target
/// re-validated by [`target_is_fetchable`], and no auth/cookies (a
/// fresh anonymous agent; ureq sends no cookies, and the initial URL
/// and every hop are rejected when they carry credentials — issue
/// #170 G2). The `redirects(0)` + manual-follow discipline mirrors
/// [`crate::theme_github`]'s transport so each hop is re-checked
/// instead of followed blindly.
fn ureq_fetch(url: &str) -> Result<Vec<u8>, ImageReason> {
    // G2: the initial URL is held to the same guardrail as every
    // redirect hop; the check runs before the agent exists, so a
    // credential-bearing target never opens a socket. `code: 0` —
    // "fetch failed": the request never reached an HTTP response.
    let initial = url::Url::parse(url).map_err(|_| ImageReason::FetchHttp { code: 0 })?;
    if !target_is_fetchable(&initial) {
        return Err(ImageReason::FetchHttp { code: 0 });
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(REMOTE_TIMEOUT)
        .redirects(0)
        .build();
    let mut current = url.to_string();
    let mut hops = 0usize;
    loop {
        let response = match agent.get(&current).call() {
            Ok(response) => response,
            // 4xx/5xx arrive as errors with the response attached;
            // the status classification below stays the single point.
            Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(transport)) => {
                return Err(classify_transport_error(&transport));
            }
        };
        match response.status() {
            200..=299 => return read_capped(response.into_reader()),
            300..=399 => {
                let location = response
                    .header("location")
                    .map(str::trim)
                    .filter(|location| !location.is_empty());
                let Some(location) = location else {
                    // A 3xx with no usable Location is not followable;
                    // report the status that triggered it.
                    return Err(ImageReason::FetchHttp {
                        code: response.status(),
                    });
                };
                hops += 1;
                if hops > MAX_REDIRECTS {
                    return Err(ImageReason::RedirectLimit);
                }
                current = resolve_redirect(&current, location, response.status())?;
            }
            status => return Err(ImageReason::FetchHttp { code: status }),
        }
    }
}

/// Fetch-target guardrail shared by the initial URL and every
/// redirect hop: http(s) scheme only, and no embedded credentials.
/// `url::Url` exposes userinfo via `username`/`password`; either one
/// present means ureq would carry credentials on the wire, which the
/// "no auth/cookies" rule (REQ-004) forbids (issue #170 G2).
fn target_is_fetchable(url: &url::Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
}

/// Resolve one redirect `Location` against the current URL and
/// re-validate the target with [`target_is_fetchable`]: a redirect
/// must not escape the scheme whitelist (no `file://`, `data:`) nor
/// carry credentials through a 302. An unfetchable target reports the
/// status that triggered it — "fetch failed" (REQ-006).
fn resolve_redirect(current: &str, location: &str, status: u16) -> Result<String, ImageReason> {
    let unfetchable = || ImageReason::FetchHttp { code: status };
    let base = url::Url::parse(current).map_err(|_| unfetchable())?;
    let next = base.join(location).map_err(|_| unfetchable())?;
    if !target_is_fetchable(&next) {
        return Err(unfetchable());
    }
    Ok(next.to_string())
}

/// Map a ureq transport failure onto the closed reason set: ureq
/// surfaces timeouts as an `io::ErrorKind::TimedOut` source (the
/// 10 s guardrail, REQ-004); everything else never reached an HTTP
/// response and maps to `FetchHttp { code: 0 }` — "fetch failed"
/// (REQ-006). The same discrimination [`crate::theme_github`]'s
/// transport applies for its own vocabulary.
fn classify_transport_error(transport: &ureq::Transport) -> ImageReason {
    let timed_out = std::error::Error::source(transport)
        .and_then(|source| source.downcast_ref::<std::io::Error>())
        .is_some_and(|io| io.kind() == std::io::ErrorKind::TimedOut);
    if timed_out {
        ImageReason::FetchTimeout
    } else {
        ImageReason::FetchHttp { code: 0 }
    }
}

/// Stream the response body to the end, aborting as soon as one byte
/// past [`MAX_BYTES`] arrives (REQ-004's body cap — no unbounded
/// buffering; the `theme_github` `read_capped` pattern). A read
/// timeout degrades as [`ImageReason::FetchTimeout`].
fn read_capped(mut reader: impl Read) -> Result<Vec<u8>, ImageReason> {
    let mut body = Vec::new();
    reader
        .by_ref()
        .take(MAX_BYTES.saturating_add(1) as u64)
        .read_to_end(&mut body)
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::TimedOut {
                ImageReason::FetchTimeout
            } else {
                ImageReason::FetchHttp { code: 0 }
            }
        })?;
    if body.len() > MAX_BYTES {
        return Err(ImageReason::TooLarge {
            bytes: body.len(),
            pixels: 0,
        });
    }
    Ok(body)
}

/// Decode PNG, JPEG, WebP, or GIF (first frame — ADR-03, no playback)
/// bytes, or rasterize SVG (ADR-02, via usvg), to RGBA8; downscale
/// past the pixel cap. Issue #170 extends M1's PNG/JPEG set.
pub(crate) fn decode_bytes(bytes: &[u8]) -> Result<RgbaImage, ImageReason> {
    if bytes.len() > MAX_BYTES {
        return Err(ImageReason::TooLarge {
            bytes: bytes.len(),
            pixels: 0,
        });
    }
    // Issue #170 (ADR-02): SVG is text, so the `image` crate's
    // magic-byte probe never sees it — sniff and rasterize first.
    if let Some(svg) = svg_candidate(bytes) {
        return decode_svg(svg);
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ImageReason::Io { msg: e.to_string() })?;
    let format = reader.format().ok_or(ImageReason::UnsupportedFormat)?;
    if format != ImageFormat::Png
        && format != ImageFormat::Jpeg
        && format != ImageFormat::WebP
        && format != ImageFormat::Gif
    {
        return Err(ImageReason::UnsupportedFormat);
    }
    // GIF: `decode` yields frame 0 only (the gif decoder's
    // `next_frame_info` first call — ADR-03); the remaining frames
    // stay behind `into_animation` (OQ-01, deferred).
    let decoded = reader
        .decode()
        .map_err(|_| ImageReason::UnsupportedFormat)?;
    let mut rgba = decoded.into_rgba8();
    let pixels = u64::from(rgba.width()) * u64::from(rgba.height());
    if pixels > MAX_PIXELS {
        rgba = downscale_to_pixel_cap(rgba);
    }
    Ok(rgba)
}

/// Issue #170 (ADR-02): SVG sniffing. A source whose first
/// non-whitespace byte (after an optional UTF-8 BOM) is `<svg` or an
/// `<?xml` declaration is handed to usvg — the parser of record for
/// this tree. A non-SVG XML document fails usvg's parse and degrades
/// as [`ImageReason::UnsupportedFormat`]; raster magic bytes never
/// collide with `<`/`?`.
fn svg_candidate(bytes: &[u8]) -> Option<&[u8]> {
    let mut start = 0;
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        start = 3;
    }
    while start < bytes.len() && matches!(bytes[start], b' ' | b'\t' | b'\r' | b'\n') {
        start += 1;
    }
    let head = &bytes[start..];
    if head.starts_with(b"<svg") || head.starts_with(b"<?xml") {
        Some(head)
    } else {
        None
    }
}

/// Issue #170 (ADR-02): rasterize SVG through usvg + tiny-skia — the
/// same in-tree stack [`crate::plantuml::native`] uses for PlantUML
/// output, including the memoized shared Cousine font database
/// ([`crate::plantuml::native::shared_font_db`]) so SVG text renders
/// offline without a per-decode OS font rescan. The pixmap renders at
/// the SVG's natural size, downscaled through the render transform
/// past the pixel cap (a pathological 100k×100k viewBox never
/// allocates first), then the premultiplied pixels are demultiplied
/// onto the straight-alpha `RgbaImage` contract every other format
/// already honors (D-09: transparency as-is, no matte).
fn decode_svg(bytes: &[u8]) -> Result<RgbaImage, ImageReason> {
    let text = std::str::from_utf8(bytes).map_err(|_| ImageReason::UnsupportedFormat)?;
    let mut opts = resvg::usvg::Options::default();
    // Issue #170 (G1): the memoized shared database — one OS font
    // scan per process, not one per SVG decode.
    opts.fontdb = crate::plantuml::native::shared_font_db();
    let tree =
        resvg::usvg::Tree::from_str(text, &opts).map_err(|_| ImageReason::UnsupportedFormat)?;
    let size = tree.size();
    let width = size.width().ceil().max(1.0) as u32;
    let height = size.height().ceil().max(1.0) as u32;
    let pixels = u64::from(width) * u64::from(height);
    let (scale, target_w, target_h) = if pixels > MAX_PIXELS {
        let s = (MAX_PIXELS as f64 / pixels as f64).sqrt() as f32;
        let tw = ((f64::from(width) * f64::from(s)).floor() as u32).max(1);
        let th = ((f64::from(height) * f64::from(s)).floor() as u32).max(1);
        (s, tw, th)
    } else {
        (1.0, width, height)
    };
    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_w, target_h).ok_or(ImageReason::Io {
        msg: "svg pixmap allocation failed".into(),
    })?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut rgba = RgbaImage::new(target_w, target_h);
    for (src, dst) in pixmap.pixels().iter().zip(rgba.pixels_mut()) {
        let straight = src.demultiply();
        dst.0 = [
            straight.red(),
            straight.green(),
            straight.blue(),
            straight.alpha(),
        ];
    }
    Ok(rgba)
}

fn downscale_to_pixel_cap(rgba: RgbaImage) -> RgbaImage {
    let pixels = u64::from(rgba.width()) * u64::from(rgba.height());
    if pixels <= MAX_PIXELS || rgba.width() == 0 || rgba.height() == 0 {
        return rgba;
    }
    let scale = (MAX_PIXELS as f64 / pixels as f64).sqrt();
    let new_w = ((f64::from(rgba.width()) * scale).floor() as u32).max(1);
    let new_h = ((f64::from(rgba.height()) * scale).floor() as u32).max(1);
    image::imageops::resize(&rgba, new_w, new_h, FilterType::Triangle)
}

/// Convert decoded RGBA into the PDF embed planes (RGB + optional
/// alpha). Fully opaque images omit the alpha plane.
pub(crate) fn rgba_to_pdf_planes(rgba: &RgbaImage) -> (u32, u32, Vec<u8>, Option<Vec<u8>>) {
    let width = rgba.width();
    let height = rgba.height();
    let mut color = Vec::with_capacity((width * height * 3) as usize);
    let mut alpha = Vec::with_capacity((width * height) as usize);
    let mut any_transparent = false;
    for pixel in rgba.pixels() {
        color.push(pixel.0[0]);
        color.push(pixel.0[1]);
        color.push(pixel.0[2]);
        alpha.push(pixel.0[3]);
        if pixel.0[3] != 255 {
            any_transparent = true;
        }
    }
    let alpha = if any_transparent { Some(alpha) } else { None };
    (width, height, color, alpha)
}

fn decode_base64(input: &str) -> Result<Vec<u8>, ()> {
    fn val(c: u8) -> Result<u8, ()> {
        match c {
            b'A'..=b'Z' => Ok(c - b'A'),
            b'a'..=b'z' => Ok(c - b'a' + 26),
            b'0'..=b'9' => Ok(c - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(()),
        }
    }
    let filtered: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if filtered.len() % 4 != 0 {
        return Err(());
    }
    let mut out = Vec::with_capacity(filtered.len() / 4 * 3);
    for chunk in filtered.chunks_exact(4) {
        let pad = chunk.iter().filter(|&&b| b == b'=').count();
        if pad > 2 {
            return Err(());
        }
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let c = if chunk[2] == b'=' { 0 } else { val(chunk[2])? };
        let d = if chunk[3] == b'=' { 0 } else { val(chunk[3])? };
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            out.push((b << 4) | (c >> 2));
        }
        if chunk[3] != b'=' {
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "slate-md-img-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn write_png(path: &Path, w: u32, h: u32, rgba: [u8; 4]) {
        let mut img = RgbaImage::new(w, h);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba(rgba);
        }
        img.save(path).expect("write png");
    }

    #[test]
    fn resolve_saved_doc_uses_document_directory() {
        let dir = temp_dir();
        let resolved = resolve_local(Path::new("pic.png"), Some(&dir));
        assert_eq!(resolved, dir.join("pic.png"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_unsaved_buffer_uses_cwd() {
        let resolved = resolve_local(Path::new("pic.png"), None);
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(resolved, cwd.join("pic.png"));
    }

    #[test]
    fn resolve_absolute_path_stays_absolute() {
        let abs = if cfg!(windows) {
            PathBuf::from(r"C:\tmp\pic.png")
        } else {
            PathBuf::from("/tmp/pic.png")
        };
        let resolved = resolve_local(&abs, Some(Path::new("/other")));
        assert_eq!(resolved, abs);
    }

    #[test]
    fn resolve_parent_traversal_is_allowed() {
        let dir = temp_dir();
        let nested = dir.join("docs");
        fs::create_dir_all(&nested).unwrap();
        let resolved = resolve_local(Path::new("../assets/showcase.png"), Some(&nested));
        assert_eq!(resolved, nested.join("../assets/showcase.png"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_path_decodes_as_not_found() {
        let dir = temp_dir();
        let err = load_and_decode("no-such-image.png", Some(&dir), false).unwrap_err();
        assert_eq!(err, ImageReason::NotFound);
        assert_eq!(err.user_message(), "file not found");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_local_file_is_too_large() {
        let dir = temp_dir();
        let path = dir.join("big.png");
        // One byte over the cap: the capped read stays at MAX_BYTES + 1
        // and the file degrades with TooLarge before decode (REQ-005).
        fs::write(&path, vec![0u8; MAX_BYTES + 1]).expect("write big file");
        let err = load_and_decode("big.png", Some(&dir), false).unwrap_err();
        assert_eq!(
            err,
            ImageReason::TooLarge {
                bytes: MAX_BYTES + 1,
                pixels: 0
            }
        );
        assert_eq!(err.user_message(), "too large");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_key_changes_when_mtime_changes() {
        let dir = temp_dir();
        let path = dir.join("pic.png");
        write_png(&path, 2, 2, [255, 0, 0, 255]);
        let first = cache_key("pic.png", Some(&dir)).unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        write_png(&path, 2, 2, [0, 255, 0, 255]);
        let second = cache_key("pic.png", Some(&dir)).unwrap();
        assert_ne!(first, second, "mtime/size identity must invalidate");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn display_scale_never_upscales() {
        assert_eq!(display_scale(400.0, 800.0), 0.5);
        assert_eq!(display_scale(800.0, 400.0), 1.0);
        assert_eq!(display_scale(400.0, 400.0), 1.0);
    }

    #[test]
    fn every_reason_maps_to_a_closed_message() {
        let allowed = [
            "file not found",
            "unsupported format",
            "too large",
            "remote images disabled",
            "fetch failed",
        ];
        for reason in ImageReason::all_for_test() {
            let msg = reason.user_message();
            assert!(
                allowed.contains(&msg),
                "{reason:?} mapped to unexpected {msg}"
            );
        }
        assert_eq!(ImageReason::NotFound.user_message(), "file not found");
        assert_eq!(
            ImageReason::UnsupportedFormat.user_message(),
            "unsupported format"
        );
        assert_eq!(
            ImageReason::TooLarge {
                bytes: 1,
                pixels: 0
            }
            .user_message(),
            "too large"
        );
        assert_eq!(
            ImageReason::RemoteDisabled.user_message(),
            "remote images disabled"
        );
        assert_eq!(ImageReason::FetchTimeout.user_message(), "fetch failed");
    }

    /// Issue #170 (REQ-004): the setting defaults off — a remote
    /// source degrades with [`ImageReason::RemoteDisabled`] (the M1
    /// contract, now gated by the persisted `remote_images` value
    /// instead of a milestone boundary).
    #[test]
    fn remote_https_is_disabled_when_the_setting_is_off() {
        let err = load_and_decode("https://example.com/a.png", None, false).unwrap_err();
        assert_eq!(err, ImageReason::RemoteDisabled);
        assert_eq!(err.user_message(), "remote images disabled");
    }

    // ----- issue #170: remote fetch behind the setting (REQ-004) -----

    /// A solid-color PNG as bytes — the transport tests need a
    /// decodable body without touching the filesystem.
    fn solid_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut img = RgbaImage::new(w, h);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba(rgba);
        }
        let mut bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .expect("encode png");
        bytes
    }

    /// Setting off → [`ImageReason::RemoteDisabled`] and the
    /// transport is never called: offline-first means no socket
    /// opens without the toggle (ADR-01, SPEC constraints).
    #[test]
    fn remote_off_disables_before_the_transport() {
        let calls = std::cell::Cell::new(0);
        let fetch = |url: &str| -> Result<Vec<u8>, ImageReason> {
            calls.set(calls.get() + 1);
            assert!(url.starts_with("https://"), "the URL rides the job");
            Ok(solid_png(1, 1, [255, 0, 0, 255]))
        };
        let err = load_and_decode_with_remote("https://example.com/a.png", None, false, &fetch)
            .unwrap_err();
        assert_eq!(err, ImageReason::RemoteDisabled);
        assert_eq!(calls.get(), 0, "the transport must not run while off");
    }

    /// Setting on → the injected body decodes to the rendered image
    /// (the acceptance criterion's "injected transport → renders").
    #[test]
    fn remote_on_renders_through_the_injected_transport() {
        let fetch =
            |_url: &str| -> Result<Vec<u8>, ImageReason> { Ok(solid_png(2, 3, [9, 8, 7, 255])) };
        let rgba = load_and_decode_with_remote("https://example.com/a.png", None, true, &fetch)
            .expect("remote render");
        assert_eq!(rgba.dimensions(), (2, 3));
        assert_eq!(rgba.get_pixel(0, 0).0, [9, 8, 7, 255]);
    }

    /// Each guardrail breach maps onto its documented reason: the
    /// timeout, the HTTP status, and the redirect limit all surface
    /// as "fetch failed" (the closed five-string set, REQ-006).
    #[test]
    fn remote_guardrail_breaches_map_to_reasons() {
        let breaches = [
            ImageReason::FetchTimeout,
            ImageReason::FetchHttp { code: 404 },
            // `code: 0` — a transport failure that never reached an
            // HTTP response (DNS, TLS, connection refused).
            ImageReason::FetchHttp { code: 0 },
            ImageReason::RedirectLimit,
        ];
        for reason in breaches {
            let fetch = |_url: &str| -> Result<Vec<u8>, ImageReason> { Err(reason.clone()) };
            let err = load_and_decode_with_remote("https://example.com/a.png", None, true, &fetch)
                .unwrap_err();
            assert_eq!(err, reason);
            assert_eq!(err.user_message(), "fetch failed");
        }
    }

    /// An oversized remote body degrades with "too large" before the
    /// decoder ever sees it (SPEC: remote bodies are size-checked
    /// before full decode; the production transport streams with the
    /// same cap).
    #[test]
    fn remote_oversized_body_degrades_as_too_large() {
        let fetch =
            move |_url: &str| -> Result<Vec<u8>, ImageReason> { Ok(vec![0u8; MAX_BYTES + 1]) };
        let err = load_and_decode_with_remote("https://example.com/a.png", None, true, &fetch)
            .unwrap_err();
        assert_eq!(
            err,
            ImageReason::TooLarge {
                bytes: MAX_BYTES + 1,
                pixels: 0
            }
        );
        assert_eq!(err.user_message(), "too large");
    }

    /// A redirect hop must not carry credentials (issue #170 G2): a
    /// `Location` with userinfo — username, password, or both — is
    /// rejected as "fetch failed" instead of being followed.
    #[test]
    fn redirect_to_credential_url_is_rejected() {
        for location in [
            "https://user:pass@other.example.com/b.png",
            "https://user@other.example.com/b.png",
            "https://:pass@other.example.com/b.png",
        ] {
            let err = resolve_redirect("https://example.com/a.png", location, 302).unwrap_err();
            assert_eq!(err, ImageReason::FetchHttp { code: 302 });
            assert_eq!(err.user_message(), "fetch failed");
        }
    }

    /// A clean relative hop still resolves — the guard rejects only
    /// scheme escapes and embedded credentials.
    #[test]
    fn clean_redirect_hop_still_resolves() {
        let next =
            resolve_redirect("https://example.com/a.png", "/b.png", 302).expect("relative hop");
        assert_eq!(next, "https://example.com/b.png");
    }

    /// The initial URL is held to the same no-credentials rule (issue
    /// #170 G2): the shared guard rejects userinfo, and the production
    /// transport refuses a credential-bearing target before any
    /// socket opens.
    #[test]
    fn initial_url_credential_guard() {
        let cred = url::Url::parse("https://user:pass@example.com/a.png").expect("parses");
        assert!(!target_is_fetchable(&cred));
        let clean = url::Url::parse("https://example.com/a.png").expect("parses");
        assert!(target_is_fetchable(&clean));
        // End-to-end: `ureq_fetch` maps the rejection to "fetch
        // failed" before building the agent.
        let err = ureq_fetch("https://user:pass@example.com/a.png").unwrap_err();
        assert_eq!(err, ImageReason::FetchHttp { code: 0 });
        assert_eq!(err.user_message(), "fetch failed");
    }

    // ----- issue #170: M2 formats (REQ-009) -----

    /// SVG rasterizes through usvg at its natural size (ADR-02): a
    /// 6×4 red rect decodes to (6, 4) carrying the fill color.
    #[test]
    fn svg_decodes_at_natural_size() {
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"6\" height=\"4\"><rect width=\"6\" height=\"4\" fill=\"#ff0000\"/></svg>";
        let rgba = decode_bytes(svg).expect("svg decode");
        assert_eq!(rgba.dimensions(), (6, 4));
        let pixel = rgba.get_pixel(0, 0).0;
        assert_eq!(&pixel[..3], &[255, 0, 0], "fill color");
        assert_eq!(pixel[3], 255);
    }

    /// An SVG past the pixel cap renders downscaled through the
    /// render transform — the cap holds without ever allocating the
    /// oversized pixmap first (the worker's memory bound).
    #[test]
    fn oversized_svg_downscales_to_the_pixel_cap() {
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8000\" height=\"8000\"><rect width=\"8000\" height=\"8000\" fill=\"#00ff00\"/></svg>";
        let rgba = decode_bytes(svg).expect("svg decode");
        let pixels = u64::from(rgba.width()) * u64::from(rgba.height());
        assert!(pixels <= MAX_PIXELS, "cap breached: {pixels}");
        assert!(rgba.width() < 8000 && rgba.height() < 8000);
    }

    /// Issue #171 (REQ-010): a raster past the pixel cap takes the
    /// post-decode resize path — the byte cap already passed (a solid
    /// 4097×4096 PNG is only a few KB), so the worker's memory bound
    /// holds via the downscale instead of a render transform.
    #[test]
    fn oversized_raster_downscales_to_the_pixel_cap() {
        let bytes = solid_png(4097, 4096, [0, 128, 255, 255]);
        let rgba = decode_bytes(&bytes).expect("oversized raster decode");
        let pixels = u64::from(rgba.width()) * u64::from(rgba.height());
        assert!(pixels <= MAX_PIXELS, "cap breached: {pixels}");
        assert!(rgba.width() < 4097 && rgba.height() < 4096);
        // The solid fill survives the Triangle-filter downscale.
        assert_eq!(rgba.get_pixel(0, 0).0, [0, 128, 255, 255]);
    }

    /// WebP decodes through the `image` crate's pure-Rust codec
    /// (issue #170): the lossless encoder round-trips exact colors.
    #[test]
    fn webp_decodes_lossless() {
        let mut img = RgbaImage::new(3, 2);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba([10, 200, 90, 255]);
        }
        let mut bytes = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut bytes)
            .encode(img.as_raw(), 3, 2, image::ExtendedColorType::Rgba8)
            .expect("encode webp");
        assert_eq!(&bytes[..4], b"RIFF", "the magic probe sees RIFF/WEBP");
        let rgba = decode_bytes(&bytes).expect("webp decode");
        assert_eq!(rgba.dimensions(), (3, 2));
        assert_eq!(rgba.get_pixel(1, 1).0, [10, 200, 90, 255]);
    }

    /// GIF renders its **first frame** (ADR-03): a two-frame
    /// animation decodes to frame 0's dimensions and color — never
    /// the later frame, never a playback artifact (OQ-01 deferred).
    #[test]
    fn gif_renders_first_frame_only() {
        use image::codecs::gif::{GifEncoder, Repeat};
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            encoder.set_repeat(Repeat::Finite(1)).expect("repeat");
            // Frame 0: 6×4 red. Frame 1: 6×4 blue — if playback or
            // frame ordering leaked, the color assertion would fail.
            let mut frame0 = vec![0u8; 6 * 4 * 4];
            for px in frame0.chunks_exact_mut(4) {
                px.copy_from_slice(&[255, 0, 0, 255]);
            }
            let mut frame1 = vec![0u8; 6 * 4 * 4];
            for px in frame1.chunks_exact_mut(4) {
                px.copy_from_slice(&[0, 0, 255, 255]);
            }
            encoder
                .encode(&frame0, 6, 4, image::ExtendedColorType::Rgba8)
                .expect("frame 0");
            encoder
                .encode(&frame1, 6, 4, image::ExtendedColorType::Rgba8)
                .expect("frame 1");
        }
        assert_eq!(&bytes[..6], b"GIF89a");
        let rgba = decode_bytes(&bytes).expect("gif decode");
        assert_eq!(rgba.dimensions(), (6, 4), "frame-0 dimensions");
        let pixel = rgba.get_pixel(0, 0).0;
        assert_eq!(&pixel[..3], &[255, 0, 0], "frame-0 color, not frame 1");
    }

    /// Issue #170: the `data:` mime whitelist tracks the decode set —
    /// an `image/svg+xml` data URI classifies and decodes, while an
    /// unknown mime still degrades as unsupported.
    #[test]
    fn data_uri_svg_classifies() {
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"2\" height=\"2\"/>";
        let b64 = encode_base64_for_test(svg);
        let dest = format!("data:image/svg+xml;base64,{b64}");
        let rgba = load_and_decode(&dest, None, false).expect("svg data uri");
        assert_eq!(rgba.dimensions(), (2, 2));
        let bad = format!("data:image/tiff;base64,{b64}");
        assert_eq!(
            load_and_decode(&bad, None, false).unwrap_err(),
            ImageReason::UnsupportedFormat
        );
    }

    #[test]
    fn data_uri_png_decodes() {
        // 1×1 opaque red PNG.
        let png = {
            let mut img = RgbaImage::new(1, 1);
            img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
            let mut bytes = Vec::new();
            img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
                .unwrap();
            bytes
        };
        let b64 = encode_base64_for_test(&png);
        let dest = format!("data:image/png;base64,{b64}");
        let rgba = load_and_decode(&dest, None, false).expect("data uri");
        assert_eq!(rgba.dimensions(), (1, 1));
        assert_eq!(rgba.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }

    /// Issue #171 (REQ-010): a `data:` body past the byte cap is
    /// rejected as `TooLarge` before the image codec sees the decoded
    /// bytes — 14M base64 `A` characters decode to 10.5 MB of zeros,
    /// past the 10 MB cap. (The codec would reject zeros as an
    /// unsupported format, so `TooLarge` proves the cap fires first.)
    #[test]
    fn data_uri_oversized_body_is_too_large_before_decode() {
        let payload = "A".repeat(14_000_000);
        let dest = format!("data:image/png;base64,{payload}");
        let err = load_and_decode(&dest, None, false).unwrap_err();
        assert_eq!(
            err,
            ImageReason::TooLarge {
                bytes: 10_500_000,
                pixels: 0
            }
        );
        assert_eq!(err.user_message(), "too large");
    }

    #[test]
    fn transparent_png_keeps_alpha() {
        let dir = temp_dir();
        let path = dir.join("alpha.png");
        write_png(&path, 2, 2, [10, 20, 30, 0]);
        let rgba = load_and_decode("alpha.png", Some(&dir), false).expect("decode");
        assert_eq!(rgba.get_pixel(0, 0).0[3], 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn jpeg_bytes_decode() {
        let mut img = RgbaImage::new(3, 2);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba([0, 128, 255, 255]);
        }
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Jpeg)
            .expect("encode jpeg");
        let rgba = decode_bytes(&bytes).expect("jpeg");
        assert_eq!(rgba.dimensions(), (3, 2));
    }

    fn encode_base64_for_test(bytes: &[u8]) -> String {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let a = chunk[0];
            let b = if chunk.len() > 1 { chunk[1] } else { 0 };
            let c = if chunk.len() > 2 { chunk[2] } else { 0 };
            out.push(TABLE[(a >> 2) as usize] as char);
            out.push(TABLE[(((a & 0x03) << 4) | (b >> 4)) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(((b & 0x0f) << 2) | (c >> 6)) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(c & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    }
}
