//! #3806, slice 2b: a length bound on a `List`, `Set` or `Map` is enforced at runtime.
//!
//! The fixture's `suite` runs `Lines.of`, `xs is Lines`, and `Json.decode` of a named collection and
//! of a record with an inline-bounded field, through the real CLI. The decoders must count before
//! they decode an element, and report the violation at the collection's own path.
//!
//! The compiler still refuses a collection refinement (`bynk.types.collection_refinement_unavailable`)
//! until the contract and stored-state slices land, so the run opts into the corpus switch,
//! `BYNK_CORPUS_COLLECTION_REFINEMENTS=1`, which only the test build of the compiler honours.

use std::path::PathBuf;
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";
const CORPUS_SWITCH: &str = "BYNK_CORPUS_COLLECTION_REFINEMENTS";

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn have_runner() -> bool {
    tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node")) || tool_exists("npx")
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/collection_refinements")
}

#[test]
fn a_collection_bound_is_enforced_at_runtime() {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return;
    }
    if !have_runner() {
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("no TypeScript runner (tsx or tsc+node) on PATH, but {REQUIRE_ENV} is set");
        }
        eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
        return;
    }
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("collection_refinements-out")
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .env(CORPUS_SWITCH, "1")
        .arg("test")
        .arg(fixture())
        .arg("--output")
        .arg(&out_root)
        .output()
        .expect("run bynk test");
    let mut report = String::from_utf8_lossy(&out.stdout).into_owned();
    report.push_str(&String::from_utf8_lossy(&out.stderr));
    assert!(
        out.status.success() && report.contains("17 passed, 0 failed"),
        "expected every case to pass, got:\n{report}"
    );
}
