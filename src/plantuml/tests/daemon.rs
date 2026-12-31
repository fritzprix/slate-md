//! JVM daemon tests: sections moved verbatim from the `plantuml::tests`
//! module root (issue #232, move-only split) — stderr ERROR detection
//! (issue #168), the `-pipe` framing guard and the engine-level
//! wedge/timeout/respawn flow (issue #189).

use super::*;
// Names the root no longer imports (their only users moved here).
use crate::plantuml::daemon::extract_plantuml_error;
use crate::plantuml::framing::validate_daemon_framing;
use std::time::Instant;

// ----- JVM daemon stderr ERROR detection (issue #168) -----

#[test]
fn extract_plantuml_error_reads_the_probe_verified_block() {
    // Real plantuml 1.2023.12 `-pipe -tpng` stderr for a syntax error:
    // marker line, error-count line, message lines.
    let stderr = "ERROR\n1\nSyntax Error?\nSome diagram description contains errors\n";
    assert_eq!(
        extract_plantuml_error(stderr).as_deref(),
        Some("plantuml: Syntax Error? Some diagram description contains errors")
    );
}

#[test]
fn extract_plantuml_error_reads_include_failures() {
    let stderr =
        "ERROR\n1\ncannot include /tmp/missing.puml\nSome diagram description contains errors\n";
    assert_eq!(
        extract_plantuml_error(stderr).as_deref(),
        Some("plantuml: cannot include /tmp/missing.puml Some diagram description contains errors")
    );
}

#[test]
fn extract_plantuml_error_ignores_clean_stderr() {
    // A valid render's stderr is empty (probe-verified); JVM chatter
    // never matches the bare `ERROR` marker line.
    assert_eq!(extract_plantuml_error(""), None);
    assert_eq!(extract_plantuml_error("WARNING: something\n"), None);
    assert_eq!(extract_plantuml_error("ERROR: not the marker\n"), None);
}

#[test]
fn extract_plantuml_error_handles_a_missing_count_line() {
    assert_eq!(
        extract_plantuml_error("ERROR\nSyntax Error?\n").as_deref(),
        Some("plantuml: Syntax Error?")
    );
}

#[test]
fn extract_plantuml_error_takes_the_first_block_and_stays_bounded() {
    let stderr = "ERROR\n2\nfirst message\nsecond line\nERROR\n1\nlater block\n";
    assert_eq!(
        extract_plantuml_error(stderr).as_deref(),
        Some("plantuml: first message second line")
    );
    let long = format!("ERROR\n1\n{}\n", "x".repeat(500));
    let msg = extract_plantuml_error(&long).expect("a message");
    assert!(msg.chars().count() <= "plantuml: ".chars().count() + 200);
}

#[test]
fn extract_plantuml_error_survives_a_bare_marker() {
    assert_eq!(
        extract_plantuml_error("ERROR\n").as_deref(),
        Some("plantuml: diagram rejected")
    );
}

/// Issue #168: a fake `java -jar plantuml.jar -pipe -tpng` daemon —
/// a POSIX shell script that behaves like PlantUML for exactly the
/// two cases the fix must distinguish: a source containing `error-me`
/// gets the error PNG plus the stderr `ERROR` report (and keeps
/// running), everything else gets a valid PNG with silent stderr.
/// Every spawn appends a line to the log path embedded in the script,
/// so the test can prove the persistent daemon survives a diagram
/// error and is reused.
#[cfg(unix)]
fn write_fake_plantuml_java(dir: &Path, log: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("fake-java");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
# Fake PlantUML daemon (issue #168 test double).
echo "spawn $$" >> "{log}"
buf=""
while IFS= read -r line; do
    buf="$buf$line
"
    case "$line" in
        *"@enduml"*|*"@endtiming"*)
            case "$buf" in
                *"error-me"*)
                    printf '\211PNG\r\n\032\nerror-image-payload'
                    printf '\000\000\000\000IEND\256B\140\202'
                    printf 'ERROR\n1\nSyntax Error?\nSome diagram description contains errors\n' >&2
                    ;;
                *)
                    printf '\211PNG\r\n\032\nvalid-image-payload'
                    printf '\000\000\000\000IEND\256B\140\202'
                    ;;
            esac
            buf=""
            ;;
    esac
done
"#,
            log = log.display()
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();
    script
}

#[cfg(unix)]
#[test]
fn jvm_daemon_surfaces_stderr_error_and_reuses_itself() {
    // Issue #168 acceptance: a syntax-invalid diagram routed to the
    // JVM daemon surfaces as RenderFailed with the concise one-line
    // message (the error PNG is not cached), and the next valid
    // diagram renders from the SAME persistent daemon — one spawn
    // for both requests.
    let dir = temp_dir("daemon-stderr");
    let log = dir.join("spawns.log");
    let fake_java = write_fake_plantuml_java(&dir, &log);
    let fake_jar = dir.join("plantuml.jar");
    std::fs::write(&fake_jar, b"not a real jar").unwrap();
    let mut engine = PlantumlEngine::with_probes(Probes {
        java: Some(fake_java),
        dot: false,
        jar_expected: Some(fake_jar.clone()),
        jar: Some(fake_jar),
    });

    // `@starttiming` is `Unsupported` natively, so the worker routes
    // it to the fake daemon (issue #47 routing).
    let bad_src = "@starttiming\nerror-me now\n@endtiming\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), bad_src)], &light_theme());
    match settle_view(&mut engine, bad_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.starts_with("plantuml:"), "unexpected message: {msg}");
            assert!(msg.contains("Syntax Error?"), "unexpected message: {msg}");
        }
        other => panic!("expected RenderFailed for the error diagram, got {other:?}"),
    }

    // The valid diagram must render from the same daemon process.
    let good_src = "@starttiming\nperfectly fine\n@endtiming\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), good_src)], &light_theme());
    match settle_view(&mut engine, good_src, &light_theme()) {
        DiagramView::Image(bytes) => {
            assert!(bytes.starts_with(PNG_SIG), "expected a PNG signature");
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                text.contains("valid-image-payload"),
                "expected the fake valid image"
            );
        }
        other => panic!("expected Image for the valid diagram, got {other:?}"),
    }

    let spawns = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        1,
        "the persistent daemon must be reused after a diagram error, spawns: {spawns:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

// ----- issue #189: the JVM `-pipe` framing guard (pure) -----

#[test]
fn framing_accepts_a_single_matched_block() {
    // The exact framing the jar requires: one @start<kind> closed by
    // the matching @end<kind>.
    assert!(validate_daemon_framing("@startuml\nA->B\n@enduml\n").is_ok());
    assert!(validate_daemon_framing("@starttiming\nf0 is {build 1}\n@endtiming\n").is_ok());
    // Backslash directive variants are directives too.
    assert!(validate_daemon_framing("\\startuml\nA->B\n\\enduml\n").is_ok());
    // The kind match is case-insensitive (the directive keywords
    // themselves stay case-sensitive, exactly as plantuml-core and
    // the jar parse them).
    assert!(validate_daemon_framing("@startuml\nA->B\n@endUml\n").is_ok());
    // A stray non-matching end between the start and the matching end
    // is ignored by the jar (probe-verified) — accepted.
    assert!(
        validate_daemon_framing("@starttiming\nf0 is {build 1}\n@enduml\n@endtiming\n").is_ok()
    );
    // A trailing stray end after the matched pair is harmless.
    assert!(validate_daemon_framing("@startuml\nA->B\n@enduml\n@enduml\n").is_ok());
    // An end directive before any start is ignored.
    assert!(validate_daemon_framing("@enduml\n@startuml\nA->B\n@enduml\n").is_ok());
    // Commented-out markers are not directives; the real pair stands.
    assert!(validate_daemon_framing("' @startuml\n@startuml\nA->B\n@enduml\n").is_ok());
    // An @end inside a block comment does not close the diagram — the
    // real @enduml does.
    assert!(validate_daemon_framing("@startuml\nA->B\n/' @enduml '/\n@enduml\n").is_ok());
}

#[test]
fn framing_rejects_mismatched_and_unclosed_blocks() {
    // The issue's wedge cases — probe-verified against plantuml.jar
    // 1.2023.12 with a persistent daemon: the jar consumes these
    // without a single stdout byte, and every later request is
    // swallowed behind them.
    let err = validate_daemon_framing("@startumll\nAlice -> Bob\n@enduml\n").unwrap_err();
    assert!(
        err.contains("@startumll") && err.contains("@enduml"),
        "{err}"
    );
    let err = validate_daemon_framing("@startmindmap\n* root\n@enduml\n").unwrap_err();
    assert!(err.contains("@startmindmap"), "{err}");
    let err = validate_daemon_framing("@startgantt\n[A] lasts 1 day\n@enduml\n").unwrap_err();
    assert!(err.contains("@startgantt"), "{err}");
    // Unclosed: no end at all.
    let err = validate_daemon_framing("@startuml\nA->B\n").unwrap_err();
    assert!(err.contains("unclosed") && err.contains("@enduml"), "{err}");
    // A phantom unclosed @start after a closed block (probe-verified:
    // the jar swallows it until EOF, desyncing later requests).
    let err =
        validate_daemon_framing("@starttiming\nf0 is {build 1}\n@endtiming\n@startuml\nA->B\n")
            .unwrap_err();
    assert!(
        err.contains("unclosed") && err.contains("@startuml"),
        "{err}"
    );
    // A bare "@start" (no kind character) is content, not a directive.
    let err = validate_daemon_framing("@start\nA->B\n").unwrap_err();
    assert!(err.contains("no @start"), "{err}");
}

#[test]
fn framing_rejects_multi_block_sources() {
    // Two matched pairs: the jar emits two PNGs but the bounded
    // reader keeps the first — the trailing bytes desync the next
    // request, so the input is rejected (probe-verified).
    let err = validate_daemon_framing("@startuml\nA->B\n@enduml\n@startuml\nC->D\n@enduml\n")
        .unwrap_err();
    assert!(err.contains("multiple"), "{err}");
}

// ----- issue #189: the engine-level wedge/timeout/respawn flow -----

/// Issue #189: a fake `java -jar plantuml.jar -pipe -tpng` whose
/// daemon wedges like the real jar on bad framing — a consumed block
/// containing `wedge-me` is followed by an endless sleep with no PNG
/// and no EOF (the probe-verified jar behavior). Every other matched
/// block gets a valid PNG. Spawns and consumed blocks are logged so
/// tests can prove daemon kill/respawn, native isolation, and job
/// dedupe without a real JVM.
#[cfg(unix)]
fn write_wedge_aware_plantuml_java(dir: &Path, spawn_log: &Path, block_log: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("fake-wedge-java");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
# Fake PlantUML daemon (issue #189 test double).
echo "spawn $$" >> "{spawn_log}"
buf=""
while IFS= read -r line; do
    buf="$buf$line
"
    case "$line" in
        *"@end"*)
            printf '%s\n---\n' "$buf" >> "{block_log}"
            case "$buf" in
                *wedge-me*) exec sleep 30 ;;
                *)
                    printf '\211PNG\r\n\032\nvalid-image-payload'
                    printf '\000\000\000\000IEND\256B\140\202'
                    ;;
            esac
            buf=""
            ;;
    esac
done
"#,
            spawn_log = spawn_log.display(),
            block_log = block_log.display()
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();
    script
}

#[cfg(unix)]
fn wedge_probe_engine(dir: &Path, spawn_log: &Path, block_log: &Path) -> PlantumlEngine {
    let fake_java = write_wedge_aware_plantuml_java(dir, spawn_log, block_log);
    let fake_jar = dir.join("plantuml.jar");
    std::fs::write(&fake_jar, b"not a real jar").unwrap();
    PlantumlEngine::with_probes(Probes {
        java: Some(fake_java),
        dot: false,
        jar_expected: Some(fake_jar.clone()),
        jar: Some(fake_jar),
    })
}

#[cfg(unix)]
#[test]
fn wedged_jvm_job_times_out_kills_the_daemon_and_respawns() {
    // Issue #189 acceptance: a daemon that consumes stdin without
    // emitting a PNG or EOF settles the diagram as RenderFailed
    // within the configured timeout, kills the wedged daemon, and a
    // subsequent valid JVM job spawns a fresh daemon and succeeds.
    let dir = temp_dir("jvm-wedge");
    let spawn_log = dir.join("spawns.log");
    let block_log = dir.join("blocks.log");
    let mut engine = wedge_probe_engine(&dir, &spawn_log, &block_log);
    engine.set_jvm_render_timeout(Duration::from_millis(400));

    // `@starttiming` is natively Unsupported, so the job routes to
    // the daemon; the framing is matched, so the guard passes it.
    let wedge_src = "@starttiming\nwedge-me now\n@endtiming\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), wedge_src)], &light_theme());
    let started = Instant::now();
    match settle_view(&mut engine, wedge_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("timed out"), "unexpected message: {msg}");
        }
        other => panic!("expected a render timeout, got {other:?}"),
    }
    // The 400 ms timeout must fire well inside the settle budget —
    // the unbounded read would have hung here forever.
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "timeout took {:?}",
        started.elapsed()
    );

    // The wedged daemon was killed and a fresh one respawns for the
    // next valid JVM job (one spawn per daemon).
    let good_src = "@starttiming\nperfectly fine\n@endtiming\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), good_src)], &light_theme());
    match settle_view(&mut engine, good_src, &light_theme()) {
        DiagramView::Image(bytes) => {
            assert!(bytes.starts_with(PNG_SIG), "expected a PNG signature");
            assert!(
                String::from_utf8_lossy(&bytes).contains("valid-image-payload"),
                "expected the fake valid image"
            );
        }
        other => panic!("expected Image after respawn, got {other:?}"),
    }
    let spawns = std::fs::read_to_string(&spawn_log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        2,
        "expected kill + respawn (one spawn per daemon), spawns: {spawns:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn wedged_jvm_does_not_block_native_diagrams() {
    // Issue #189 acceptance: a wedged JVM fallback job never delays
    // native plantuml-core diagrams. The JVM timeout stays at its
    // long default; the native diagram must still settle inside the
    // settle_view window — a single serial worker would only reach
    // it after the full 30 s JVM timeout.
    let dir = temp_dir("jvm-native-isolation");
    let spawn_log = dir.join("spawns.log");
    let block_log = dir.join("blocks.log");
    let mut engine = wedge_probe_engine(&dir, &spawn_log, &block_log);

    let wedge_src = "@starttiming\nwedge-me now\n@endtiming\n";
    let blocks = [
        puml_block(Some("plantuml"), wedge_src),
        puml_block(Some("plantuml"), SRC),
    ];
    engine.ensure_requests(&blocks, &light_theme());
    let started = Instant::now();
    match settle_view(&mut engine, SRC, &light_theme()) {
        DiagramView::Image(bytes) => {
            assert!(bytes.starts_with(PNG_SIG), "expected a PNG signature");
        }
        other => {
            panic!("the native diagram did not settle while the JVM was wedged, got {other:?}")
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "native render waited on the JVM, took {:?}",
        started.elapsed()
    );
    // The wedge is still wedged (the JVM worker is occupied) — the
    // native render got through without waiting for it.
    assert!(
        matches!(
            engine.snapshot(&light_theme()).view(wedge_src),
            DiagramView::Pending
        ),
        "the wedged JVM job must still be in flight"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn failed_key_is_not_resubmitted_and_duplicates_collapse() {
    // Issue #189 acceptance: ensure_requests skips keys already in
    // `failed` (no infinite re-submit/kill/respawn loop after a
    // timeout) and deduplicates identical blocks within one call
    // (the daemon sees the block once).
    let dir = temp_dir("jvm-resubmit");
    let spawn_log = dir.join("spawns.log");
    let block_log = dir.join("blocks.log");
    let mut engine = wedge_probe_engine(&dir, &spawn_log, &block_log);
    engine.set_jvm_render_timeout(Duration::from_millis(400));

    let wedge_src = "@starttiming\nwedge-me now\n@endtiming\n";
    // Two IDENTICAL blocks in one document: the dedupe queues one job.
    let blocks = [
        puml_block(Some("plantuml"), wedge_src),
        puml_block(Some("plantuml"), wedge_src),
    ];
    engine.ensure_requests(&blocks, &light_theme());
    assert!(engine.has_pending(), "the job must be in flight");
    match settle_view(&mut engine, wedge_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("timed out"), "unexpected message: {msg}");
        }
        other => panic!("expected a render timeout, got {other:?}"),
    }
    // The daemon saw the block exactly once (dedupe within the call).
    let blocks_logged = std::fs::read_to_string(&block_log).unwrap_or_default();
    assert_eq!(
        blocks_logged.matches("@starttiming").count(),
        1,
        "duplicate blocks must collapse into one job, log: {blocks_logged:?}"
    );
    // A later frame re-submitting the same document must not re-queue
    // the failed key (the old code spun timeout → kill → respawn).
    engine.ensure_requests(&blocks, &light_theme());
    assert!(
        !engine.has_pending(),
        "a failed key must not be re-submitted"
    );
    let spawns = std::fs::read_to_string(&spawn_log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        1,
        "no respawn loop for the failed key, spawns: {spawns:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn bad_framing_fails_before_the_daemon_is_invoked() {
    // Issue #189 acceptance: mismatched and unclosed sources are
    // rejected before anything is written to the persistent -pipe
    // daemon — even while a previous JVM job is wedged, because the
    // guard runs in the dispatcher, not in the occupied JVM worker.
    let dir = temp_dir("jvm-framing");
    let spawn_log = dir.join("spawns.log");
    let block_log = dir.join("blocks.log");
    let mut engine = wedge_probe_engine(&dir, &spawn_log, &block_log);
    // The long default timeout on purpose: if the guard ran behind
    // the wedge in the JVM worker, these jobs would only fail after
    // 30 s — outside the settle_view window.
    let wedge_src = "@starttiming\nwedge-me now\n@endtiming\n";
    let mismatch_src = "@starttiming\nf0 is {build 1}\n@enduml\n";
    engine.ensure_requests(
        &[
            puml_block(Some("plantuml"), wedge_src),
            puml_block(Some("plantuml"), mismatch_src),
        ],
        &light_theme(),
    );
    let started = Instant::now();
    match settle_view(&mut engine, mismatch_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("mismatched"), "unexpected message: {msg}");
        }
        other => panic!("expected an immediate framing rejection, got {other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "framing rejection waited on the daemon, took {:?}",
        started.elapsed()
    );
    // A phantom unclosed @start after a closed block fails the same
    // way while the wedge is still in flight.
    let phantom_src = "@starttiming\nf0 is {build 1}\n@endtiming\n@startuml\nA->B\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), phantom_src)], &light_theme());
    match settle_view(&mut engine, phantom_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("unclosed"), "unexpected message: {msg}");
        }
        other => panic!("expected an immediate framing rejection, got {other:?}"),
    }
    // The daemon was spawned once (for the wedge job) — the rejected
    // jobs never reached it.
    let spawns = std::fs::read_to_string(&spawn_log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        1,
        "rejected jobs must not invoke the daemon, spawns: {spawns:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn poll_clears_pending_when_every_worker_is_gone() {
    // Issue #189 (defensive): if a worker dies unexpectedly and a
    // queued job is lost with it, the result channel disconnects;
    // poll() must clear `pending` so has_pending() cannot stay
    // permanently true — the render-wake poller (issue #151) would
    // otherwise spin forever on a job that will never land.
    let mut engine = PlantumlEngine::with_probes(Probes::default());
    engine.spawn_worker();
    // Simulate a submitted job whose outcome was lost with a dead
    // worker: nothing but the Disconnected arm can clear it.
    engine.pending.insert([7u8; 32]);
    assert!(engine.has_pending());
    // Drop the only job sender: the dispatcher exits, its JVM channel
    // drops, the JVM worker exits — every result sender is gone.
    let tx = engine.tx.take();
    drop(tx);
    for _ in 0..200 {
        engine.poll();
        if !engine.has_pending() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        !engine.has_pending(),
        "the Disconnected arm must clear pending"
    );
}
