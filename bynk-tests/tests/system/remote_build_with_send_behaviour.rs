//! #5270: `bynk test --against <name>` on a `system` suite over a handler that sends (`detach`)
//! failed `tsc` with TS2393 ("Duplicate function implementation"): the in-process settle helper
//! (`__bynkSettle(deps, call)`, `send.ts`) and the remote build's retry helper
//! (`__bynkSettle(attempt)`, `settle.ts`) shared a name in one module. The retry helper is
//! `__bynkSettleAttempt` now. Drives the real `bynk test` CLI against
//! `fixtures/behaviour/5270_remote_build_with_send`, whose target is a port nothing listens on: the
//! build type-checks and the case reaches its request, which then fails to connect.
//!
//! Skips on Windows and, loudly, when no TypeScript runner is on `PATH`; `BYNK_REQUIRE_TSC`
//! makes the skip a failure.

use std::path::PathBuf;
use std::process::Command;

#[path = "../require/mod.rs"]
mod require;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

fn have_runner() -> bool {
    let has = |name: &str| {
        Command::new(if cfg!(windows) { "where" } else { "which" })
            .arg(name)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    has("tsx") || (has("tsc") && has("node")) || has("npx")
}

#[test]
fn a_remote_build_over_a_handler_that_sends_type_checks() {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return;
    }
    if !have_runner() {
        if require::is_required(REQUIRE_ENV) {
            panic!("no TypeScript runner on PATH, but {REQUIRE_ENV} is set");
        }
        eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
        return;
    }
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/5270_remote_build_with_send");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("remote-build-with-send")
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(&fixture)
        .arg("--against")
        .arg("local")
        .arg("--output")
        .arg(&out_root)
        .output()
        .expect("run bynk test");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !all.contains("TS2393") && !all.contains("tsc_failed") && !all.contains("tsc reported"),
        "the remote build type-checks:\n{all}"
    );
    // It got as far as the request, which finds nothing listening.
    assert!(
        all.contains("✗ the route answers at the system tier") && all.contains("fetch failed"),
        "{all}"
    );
    assert!(all.contains("0 passed, 1 failed."), "{all}");
}
