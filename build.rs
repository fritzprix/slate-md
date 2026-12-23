//! Build script: embeds the Windows application icon (issue #54).
//!
//! GPUI's Windows platform loads icon resource ID 1 from the executable
//! for the window icon (`gpui_platform_windows` 0.3.0
//! `src/platform.rs:1741-1754`) and falls back to a generic icon when
//! the load fails (`src/platform.rs:269-270`), so embedding the new
//! logo as resource ID 1 is what makes the title bar, the taskbar, and
//! Explorer show it.
//!
//! The gate reads `CARGO_CFG_TARGET_OS` (the *target*, not the host),
//! so Linux and macOS builds never invoke a resource compiler and the
//! `winresource` build-dependency costs them nothing but a compile.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=assets/slate-md-icon.ico");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }
    // Issue #54: `set_icon` registers the .ico as resource ID 1, the id
    // gpui_platform_windows looks up for the window icon.
    if let Err(e) = winresource::WindowsResource::new()
        .set_icon("assets/slate-md-icon.ico")
        .compile()
    {
        panic!("failed to embed the Windows app icon: {e}");
    }
}