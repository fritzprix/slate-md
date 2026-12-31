//! The `image_surface` unit tests, moved verbatim from the module root
//! (issue #228); gated by `#[cfg(test)] mod tests;` at the facade.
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
    let err =
        load_and_decode_with_remote("https://example.com/a.png", None, false, &fetch).unwrap_err();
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
    let fetch = move |_url: &str| -> Result<Vec<u8>, ImageReason> { Ok(vec![0u8; MAX_BYTES + 1]) };
    let err =
        load_and_decode_with_remote("https://example.com/a.png", None, true, &fetch).unwrap_err();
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
    let next = resolve_redirect("https://example.com/a.png", "/b.png", 302).expect("relative hop");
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
