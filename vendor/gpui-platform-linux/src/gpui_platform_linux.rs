#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

pub use linux::{current_platform, linux_platform};
// Issue #202 (vendored): XIM error classifier re-exported for the app's
// unit tests (Linux/FreeBSD + x11 feature only).
#[cfg(feature = "x11")]
pub use linux::is_fatal_xim_error;
