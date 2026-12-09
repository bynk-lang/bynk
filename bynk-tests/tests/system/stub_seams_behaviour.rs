//! #5253: what a `stub` reaches, run through the real `bynk test` CLI.
//!
//! - At `integration` a `stub` of a capability only a consumed adapter's provider is given reaches
//!   the binding (fixture `5253_adapter_given_stub`; its `expected_run.txt` is checked by
//!   `behaviour_fixtures.rs`, which also runs it).
//! - At `unit` an adapter capability no case stubs fails with the named "not stubbed" error, not a
//!   `TypeError` (fixtures `5253_unstubbed_adapter_capability` and `…_nothing_stubbed`), whether or not another case in the
//!   suite stubs it.
//!
//! Like the other toolchain-driving tests it skips loudly when no TypeScript runner is available;
//! `BYNK_REQUIRE_TSC=1` turns the skip into a failure.

use std::path::PathBuf;
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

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

fn run(fixture: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/positive/{fixture}"));
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("out-{fixture}"))
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(&root)
        .arg("--output")
        .arg(&out_root)
        .output()
        .expect("run bynk test");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    s
}

#[test]
fn an_unstubbed_adapter_capability_fails_with_the_named_error() {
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
    // One suite where another case stubs the capability, and one where nothing does (no stub class
    // exists then, which used to leave a bare `undefined` and a `TypeError`).
    for (fixture, passed) in [
        ("5253_unstubbed_adapter_capability", "1 passed, 1 failed."),
        (
            "5253_unstubbed_adapter_capability_nothing_stubbed",
            "0 passed, 1 failed.",
        ),
    ] {
        let out = run(fixture);
        assert!(
            out.contains(
                "Greeter.hello is not stubbed, and the capability has no provider in this test"
            ),
            "{fixture}: the unstubbed case should name the capability and the fix, got:\n{out}"
        );
        assert!(
            !out.contains("TypeError"),
            "{fixture}: a harness crash names neither, got:\n{out}"
        );
        assert!(out.contains(passed), "{fixture}: got:\n{out}");
    }
}
