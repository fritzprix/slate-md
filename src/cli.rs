//! Issue #117: command-line argument parsing for `slate-md <path>...`.
//!
//! Pure logic — [`parse_args`] maps the arguments (program name
//! excluded) to a [`CliAction`]; `main` performs the IO (stdout /
//! stderr prints, `process::exit`) and only starts GPUI for
//! [`CliAction::Run`]. No CLI-parser crate (out of scope): the surface
//! is two flags and positional paths.
//!
//! Validation is strict and happens before any window exists: a path
//! must exist, be readable, and be a directory or a Markdown file
//! ([`is_markdown_file`]); anything else is a [`CliAction::Fail`] with
//! a message for stderr (exit 1).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::workspace::is_markdown_file;

/// The startup target a validated CLI path resolves to: the canonical
/// explorer root plus the Markdown file to open, when the path was a
/// file rather than a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliTarget {
    /// Canonical explorer root — the directory itself, or the file's
    /// parent directory.
    pub root: PathBuf,
    /// The Markdown file to open in the document pane (`None` for a
    /// directory path).
    pub file: Option<PathBuf>,
}

/// What `main` should do with the parsed arguments, before GPUI starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    /// Start the shell. `target` is the validated startup target
    /// (`None` = the current empty-state startup); `ignored` lists the
    /// earlier paths a later path won over — `main` reports them on
    /// stderr.
    Run {
        target: Option<CliTarget>,
        ignored: Vec<PathBuf>,
    },
    /// Print [`USAGE`] to stdout and exit 0.
    Help,
    /// Print `<CARGO_PKG_NAME> <CARGO_PKG_VERSION>` to stdout and exit 0.
    Version,
    /// Print the message to stderr and exit 1 — no window opens.
    Fail(String),
}

/// Usage text printed for `-h` / `--help` (stdout, exit 0).
pub const USAGE: &str = "\
slate-md — a lightweight native Markdown editor.

USAGE:
    slate-md [OPTIONS] [PATH]...

OPTIONS:
    -h, --help       Print this help and exit
    -V, --version    Print version and exit

PATH:
    A directory opens as the explorer root; a Markdown file
    (.md / .markdown) opens in the document pane with its parent
    directory as the explorer root. With multiple paths the last one
    wins; the earlier ones are ignored with a notice on stderr.
";

/// Parses the command-line arguments (program name excluded) into the
/// [`CliAction`] `main` should perform.
pub fn parse_args(args: &[OsString]) -> CliAction {
    let mut paths: Vec<PathBuf> = Vec::new();
    for arg in args {
        let Some(text) = arg.to_str() else {
            return CliAction::Fail(format!(
                "argument is not valid UTF-8: {}",
                arg.to_string_lossy()
            ));
        };
        match text {
            "-h" | "--help" => return CliAction::Help,
            "-V" | "--version" => return CliAction::Version,
            // A bare `-` is a path (and fails validation like any
            // other); any other dash-prefixed token is an unknown flag.
            _ if text.starts_with('-') && text.len() > 1 => {
                return CliAction::Fail(format!("unknown flag: {text}"));
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let Some(last) = paths.pop() else {
        return CliAction::Run {
            target: None,
            ignored: Vec::new(),
        };
    };
    // Issue #117: with multiple paths every given path is validated and
    // the last one wins — the earlier ones are reported as ignored.
    for path in &paths {
        if let Err(message) = validate(path) {
            return CliAction::Fail(message);
        }
    }
    match validate(&last) {
        Ok(target) => CliAction::Run {
            target: Some(target),
            ignored: paths,
        },
        Err(message) => CliAction::Fail(message),
    }
}

/// Validates one positional path and resolves it to a [`CliTarget`]: a
/// directory becomes the canonical root; a Markdown file becomes
/// `{ parent: canonical root, file: canonical file }`. Anything else —
/// missing, unreadable (probed with `read_dir` / `File::open`, since
/// stat alone succeeds on mode-000 paths), not a directory or Markdown
/// file — is a strict error message for stderr.
fn validate(path: &Path) -> Result<CliTarget, String> {
    let canonical = fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = fs::metadata(&canonical).map_err(|e| format!("{}: {e}", canonical.display()))?;
    if meta.is_dir() {
        // Gatekeeper G1 (PR #120): stat alone succeeds on an unreadable
        // directory (e.g. mode 000), so probe readability — `read_dir`
        // fails strictly before GPUI starts.
        fs::read_dir(&canonical).map_err(|e| format!("{}: {e}", canonical.display()))?;
        Ok(CliTarget {
            root: canonical,
            file: None,
        })
    } else if meta.is_file() && is_markdown_file(&canonical) {
        // Same for unreadable Markdown files: `File::open` fails strictly.
        fs::File::open(&canonical).map_err(|e| format!("{}: {e}", canonical.display()))?;
        let root = match canonical.parent() {
            Some(parent) => parent.to_path_buf(),
            // Unreachable for an absolute canonical path (the parent of
            // `/a.md` is `/`), kept total.
            None => canonical.clone(),
        };
        Ok(CliTarget {
            root,
            file: Some(canonical),
        })
    } else {
        Err(format!(
            "{}: not a directory or a Markdown file (.md/.markdown)",
            path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn temp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("slate-md-cli117-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn os_args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn canon(path: &Path) -> PathBuf {
        fs::canonicalize(path).unwrap()
    }

    /// Issue #117 (acceptance 1): no arguments keeps the current
    /// empty-state startup — a `Run` without a target.
    #[test]
    fn no_args_runs_the_empty_state() {
        assert_eq!(
            parse_args(&[]),
            CliAction::Run {
                target: None,
                ignored: Vec::new()
            }
        );
    }

    /// Issue #117: `-h` / `--help` and `-V` / `--version` are pure
    /// actions — `main` owns the printing and the exit codes.
    #[test]
    fn help_and_version_flags() {
        assert_eq!(parse_args(&os_args(&["--help"])), CliAction::Help);
        assert_eq!(parse_args(&os_args(&["-h"])), CliAction::Help);
        assert_eq!(parse_args(&os_args(&["--version"])), CliAction::Version);
        assert_eq!(parse_args(&os_args(&["-V"])), CliAction::Version);
    }

    /// Issue #117 (acceptance 5): an unknown flag fails before GPUI —
    /// the message names the flag.
    #[test]
    fn unknown_flag_fails() {
        match parse_args(&os_args(&["--nope"])) {
            CliAction::Fail(message) => assert!(message.contains("--nope"), "{message}"),
            other => panic!("expected Fail, got {other:?}"),
        }
    }

    /// Issue #117 (acceptance 2): a directory path becomes the
    /// canonical explorer root with no file to open.
    #[test]
    fn directory_path_becomes_the_root() {
        let root = temp_root("dir");
        match parse_args(&os_args(&[root.to_str().unwrap()])) {
            CliAction::Run { target, ignored } => {
                assert!(ignored.is_empty());
                assert_eq!(
                    target,
                    Some(CliTarget {
                        root: canon(&root),
                        file: None
                    })
                );
            }
            other => panic!("expected Run, got {other:?}"),
        }
        fs::remove_dir_all(&root).ok();
    }

    /// Issue #117 (acceptance 3): a Markdown file path opens the file
    /// with its (canonical) parent as the explorer root.
    #[test]
    fn markdown_file_opens_with_parent_root() {
        let root = temp_root("file");
        let md = root.join("doc.MD"); // uppercase extension still counts
        fs::write(&md, "# hi\n").unwrap();
        match parse_args(&os_args(&[md.to_str().unwrap()])) {
            CliAction::Run { target, ignored } => {
                assert!(ignored.is_empty());
                assert_eq!(
                    target,
                    Some(CliTarget {
                        root: canon(&root),
                        file: Some(canon(&md))
                    })
                );
            }
            other => panic!("expected Run, got {other:?}"),
        }
        fs::remove_dir_all(&root).ok();
    }

    /// Issue #117 (acceptance 5): a non-Markdown file fails with a
    /// strict message — no window would open for it.
    #[test]
    fn non_markdown_file_fails() {
        let root = temp_root("nonmd");
        let txt = root.join("note.txt");
        fs::write(&txt, "plain\n").unwrap();
        match parse_args(&os_args(&[txt.to_str().unwrap()])) {
            CliAction::Fail(message) => assert!(message.contains("note.txt"), "{message}"),
            other => panic!("expected Fail, got {other:?}"),
        }
        fs::remove_dir_all(&root).ok();
    }

    /// Issue #117 (acceptance 5): a missing path fails — the message
    /// names the path.
    #[test]
    fn missing_path_fails() {
        let root = temp_root("missing");
        let absent = root.join("nope.md");
        match parse_args(&os_args(&[absent.to_str().unwrap()])) {
            CliAction::Fail(message) => assert!(message.contains("nope.md"), "{message}"),
            other => panic!("expected Fail, got {other:?}"),
        }
        fs::remove_dir_all(&root).ok();
    }

    /// Issue #117 (acceptance 4): with multiple paths the last one wins
    /// and the earlier ones are reported as ignored (as the raw paths
    /// the user gave — `main` prints them to stderr).
    #[test]
    fn multiple_paths_last_wins() {
        let root = temp_root("multi");
        let a = root.join("a.md");
        let b = root.join("b.md");
        fs::write(&a, "# a\n").unwrap();
        fs::write(&b, "# b\n").unwrap();
        match parse_args(&os_args(&[a.to_str().unwrap(), b.to_str().unwrap()])) {
            CliAction::Run { target, ignored } => {
                assert_eq!(ignored, vec![a]);
                assert_eq!(
                    target,
                    Some(CliTarget {
                        root: canon(&root),
                        file: Some(canon(&b))
                    })
                );
            }
            other => panic!("expected Run, got {other:?}"),
        }
        fs::remove_dir_all(&root).ok();
    }

    /// Issue #117 (gatekeeper G1, PR #120): an unreadable directory or
    /// Markdown file fails strictly — `canonicalize`/`metadata` only
    /// stat and succeed on mode-000 paths. Unix-only: Windows
    /// `set_permissions` does not enforce mode bits.
    #[cfg(unix)]
    #[test]
    fn unreadable_directory_and_file_fail() {
        let root = temp_root("unreadable");
        let md = root.join("doc.md");
        fs::write(&md, "# x\n").unwrap();

        // Unreadable Markdown file: `File::open` hits EACCES.
        fs::set_permissions(&md, fs::Permissions::from_mode(0o000)).unwrap();
        match parse_args(&os_args(&[md.to_str().unwrap()])) {
            CliAction::Fail(message) => assert!(message.contains("doc.md"), "{message}"),
            other => panic!("expected Fail, got {other:?}"),
        }
        fs::set_permissions(&md, fs::Permissions::from_mode(0o644)).unwrap();

        // Unreadable directory: `read_dir` hits EACCES.
        fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).unwrap();
        match parse_args(&os_args(&[root.to_str().unwrap()])) {
            CliAction::Fail(message) => assert!(message.contains("unreadable"), "{message}"),
            other => panic!("expected Fail, got {other:?}"),
        }
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();

        fs::remove_dir_all(&root).ok();
    }
}
