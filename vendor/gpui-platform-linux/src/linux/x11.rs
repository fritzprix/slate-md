mod client;
mod clipboard;
mod display;
mod event;
mod window;
mod xim_handler;

pub(crate) use client::*;
// Issue #202 (vendored): expose the XIM error classifier (private module)
// so `linux.rs` can re-export it for the app's unit tests.
pub use client::is_fatal_xim_error;
pub(crate) use clipboard::wait_for_clipboard_handovers;
pub(crate) use display::*;
pub(crate) use event::*;
pub(crate) use window::*;
pub(crate) use xim_handler::*;
