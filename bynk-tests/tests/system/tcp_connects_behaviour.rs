//! #5419: what a `stub X.withConnection(_) connects { … }` script does, run through the real
//! `bynk test` CLI.
//!
//! - The passing script cases are `5419_tcp_connects`, whose `expected_run.txt` is checked by
//!   `behaviour_fixtures.rs`, which also runs it.
//! - Each way a script can fail the case is `5419_tcp_connects_failures`: the case must fail, and
//!   the message must say where, which is what this pins (`behaviour_fixtures.rs` pins only that
//!   each case fails).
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
fn a_script_that_goes_wrong_fails_the_case_and_says_where() {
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
    let out = run("5419_tcp_connects_failures");
    for (what, message) in [
        // A mismatch names the offset, what was expected and what was written.
        (
            "a write that does not match",
            "step 1 (`write \"PONG\\r\\n\"`) does not match the written bytes at offset 1: expected \"ONG\\r\\n\", the closure wrote \"ING\\r\\n\"",
        ),
        // The window starts at the byte that differs, so a long step still shows what it should
        // have been from there (twenty bytes in, past the sixteen-byte window).
        (
            "a write that differs after the sixteenth byte",
            "does not match the written bytes at offset 20: expected \"baaaaaaaaaaaaaaa\", the closure wrote \"aaaaaaaaaaaaaaaa\"",
        ),
        // A script that runs out is not a silent `close`.
        (
            "a read past the end of the script",
            "the script is exhausted (it has 1 step) and the closure read again",
        ),
        (
            "a write past the end of the script",
            "the closure wrote \"NG\\r\\n\" past the end of the script (it has 1 step) at offset 2",
        ),
        // A script not fully consumed fails, naming the step left.
        (
            "a read left unconsumed",
            "the closure returned with step 2 (`read \"+EXTRA\\r\\n\"`) not consumed",
        ),
        (
            "a write the closure never makes",
            "the closure returned with step 1 (`write \"HELLO\\r\\n\"`) not consumed",
        ),
        (
            "a write before a read the script puts first",
            "but the script expects it to read first: step 1 (`read \"+PONG\\r\\n\"`) is next",
        ),
    ] {
        assert!(
            out.contains(message),
            "{what}: the failure should say `{message}`, got:\n{out}"
        );
    }
    assert!(out.contains("0 passed, 7 failed."), "got:\n{out}");
}
