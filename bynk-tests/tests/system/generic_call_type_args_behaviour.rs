//! #5034: a call to a generic function keeps its explicit type argument in the emitted TypeScript,
//! so it type-checks where nothing around it fixes the type parameter: the `else` arm of a
//! `let … else match` in an HTTP handler that declares `given Events` sits in the closure that
//! collects the handler's events, and `failure[Board](error)` emitted as `failure(error)` inferred
//! `unknown` there (TS2322, `bynk.codegen.tsc_failed`). The same handler without `given` always
//! compiled. Drives the real `bynk test` CLI against `fixtures/behaviour/5034_generic_call_type_args`,
//! whose type arguments also cover a type from another commons, a refined type, `Option`, the unit
//! type, a function type, and the enclosing generic function's own parameter.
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
fn a_generic_call_with_explicit_type_arguments_type_checks_with_and_without_given() {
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
        .join("tests/fixtures/behaviour/5034_generic_call_type_args");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("generic-call-type-args")
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(&fixture)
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
        !all.contains("TS2322") && !all.contains("tsc reported"),
        "{all}"
    );
    assert!(all.contains("1 passed, 0 failed."), "{all}");
    assert!(out.status.success(), "{all}");
    // The emitted calls carry the author's arguments (the `given Events` handler's is the one that
    // failed `tsc`).
    let ts = std::fs::read_to_string(out_root.join("polls.ts")).expect("the emitted module");
    assert_eq!(ts.matches("failure<Board>(error)").count(), 2, "{ts}");
    for call in [
        "missing<Option<number>>()",
        "missing<Code>()",
        "emptyOf<Tag>()",
    ] {
        assert!(ts.contains(call), "{call} in:\n{ts}");
    }
}
