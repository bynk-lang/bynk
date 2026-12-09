//! #5254: a suite on an adapter observes a capability call as a context's does. The observation
//! recorder (`__obs`) was declared only for a context or commons target, so every `expect Cap.op
//! called …` in an adapter's suite was TS2304 ("Cannot find name '__obs'"). Drives the real
//! `bynk test` CLI against `fixtures/behaviour/5254_adapter_observation`: the observations that hold
//! pass, and the two that do not fail the case with a report rather than crashing the build.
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
fn an_adapter_suite_observes_a_capability_call() {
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
        .join("tests/fixtures/behaviour/5254_adapter_observation");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("adapter-observation")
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
        !all.contains("TS2304") && !all.contains("__obs") && !all.contains("tsc reported"),
        "the build type-checks:\n{all}"
    );
    for passing in [
        "✓ an observed platform call passes",
        "✓ an observation with a predicate on the argument passes",
        "✓ the adapter's own capability is observed too",
    ] {
        assert!(all.contains(passing), "{all}");
    }
    // An observation that does not hold fails its case with the report, not a crash.
    assert!(
        all.contains("✗ an observation that does not hold fails the case")
            && all.contains("expect Secrets.get called 0 times"),
        "{all}"
    );
    assert!(
        all.contains("✗ a predicate that does not hold fails the case")
            && all.contains("expect Secrets.get called once with name == \"OTHER\""),
        "{all}"
    );
    assert!(all.contains("3 passed, 2 failed."), "{all}");
    assert!(!out.status.success(), "{all}");
}
