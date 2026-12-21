use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};


/// Official PlantUML release index, quoted by the jar-missing hint.
/// Issue #4 change 4 says "offer or perform a one-time download"; this
/// v1 offers the exact expected path plus the official URL (automatic
/// download is deferred — see the PR disclosure).
pub(crate) const PLANTUML_RELEASES_URL: &str = "https://github.com/plantuml/plantuml/releases";

/// Jar file name expected inside the app data directory.
pub(crate) const JAR_FILENAME: &str = "plantuml.jar";

/// App sub-directory below the OS app-data base (`slate-md/plantuml.jar`).
pub(crate) const APP_DIR: &str = "slate-md";

/// Hard cap on stdout bytes scanned for a PNG before the stream counts
/// as garbage (keeps a wedged daemon from growing the buffer forever).
pub(crate) const MAX_SCAN: usize = 4 * 1024 * 1024;

// ----- render config & cache keys (issue #4 change 1) -----

/// First occurrence of `needle` in `hay`, or `None`.
pub(crate) fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

/// Look for an executable named `name` (or `name.exe`) among the
/// directories of `path_var`. Pure w.r.t. the environment: the PATH
/// value is injected, so tests drive it directly without touching the
/// real system.
pub(crate) fn find_on_path(path_var: Option<&OsStr>, name: &str) -> Option<PathBuf> {
    let var = path_var?;
    for dir in env::split_paths(var) {
        for candidate in [dir.join(name), dir.join(format!("{name}.exe"))] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The OS app-data base directory (issue #4 change 4): `%APPDATA%` on
/// Windows, `~/Library/Application Support` on macOS, `$XDG_DATA_HOME`
/// (falling back to `~/.local/share`) elsewhere. Std only — no `dirs`
/// crate for a single join.
pub(crate) fn app_data_base() -> Option<PathBuf> {
    if cfg!(windows) {
        env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
        })
    } else {
        env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("HOME")
                    .map(|h| PathBuf::from(h).join(".local").join("share"))
            })
    }
}

/// Conventional jar location: `<base>/slate-md/plantuml.jar`.
pub(crate) fn jar_path(base: &Path) -> PathBuf {
    base.join(APP_DIR).join(JAR_FILENAME)
}

// ----- views & snapshots -----

/// Injected probe results (test seam): everything the engine would
/// otherwise learn from the real system, so unit tests never need a
/// JVM, Graphviz, or a real jar.
#[derive(Debug, Clone, Default)]
pub(crate) struct Probes {
    /// Resolved `java` executable, if any.
    pub(crate) java: Option<PathBuf>,
    /// `true` when Graphviz `dot` is on `PATH`.
    pub(crate) dot: bool,
    /// Where the jar is expected (app-data convention), even when the
    /// file is absent — the degraded hint quotes this path.
    pub(crate) jar_expected: Option<PathBuf>,
    /// `Some` when `jar_expected` exists.
    pub(crate) jar: Option<PathBuf>,
}
