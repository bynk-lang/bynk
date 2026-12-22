//! The compatibility corpus (`bynk-tests/compat/`, ADR `frozen-compatibility-corpus`): every
//! program frozen at a release still checks, still passes its own tests, and still loads the agent
//! state that release stored. `xtask::compat` does the work; its README says what to do when this
//! fails.
//!
//! Like the other toolchain-driving tests it skips loudly when no TypeScript runner is available;
//! `BYNK_REQUIRE_TSC=1` turns the skip into a failure.

use std::path::{Path, PathBuf};

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

#[test]
fn every_frozen_program_still_works() {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return;
    }
    // The stored-state replay runs the compiled tree, so `tsx` alone is not enough.
    if which::which("tsc").is_err() || which::which("node").is_err() {
        if std::env::var(REQUIRE_ENV).is_ok_and(|v| !v.is_empty()) {
            panic!("no tsc and node on PATH, but {REQUIRE_ENV} is set");
        }
        eprintln!("\n!!! COMPATIBILITY CORPUS SKIPPED !!!\nno tsc and node on PATH.\n");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("compat");
    let bynk = Path::new(env!("CARGO_BIN_EXE_bynk-under-test"));
    let (projects, problems) =
        xtask::compat::run(&root, bynk, &scratch).expect("the corpus can be read");
    assert!(projects > 0, "the corpus is empty");
    assert!(
        problems.is_empty(),
        "{} problem(s); see bynk-tests/compat/README.md\n\n{}",
        problems.len(),
        problems.join("\n\n")
    );
}
