//! #3898 slice 5b: behavioural proof, at the `system` tier on the Workers target, that an agent's
//! emission is written to its outbox in the handler's commit, flushed to the subscriber's queue, and
//! handled by the subscriber, which the fixture observes through a second agent's count.
//!
//! The runtime tests (`runtime/test/outbox.test.ts`) cover the outbox itself (crash after commit,
//! partial flush, overlapping flushes); this drives the generated code end to end through the real
//! `bynk test` CLI. Like the other toolchain-driving tests it skips loudly when no TypeScript runner
//! is available; `BYNK_REQUIRE_TSC=1` turns the skip into a failure (CI).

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

fn can_run() -> bool {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return false;
    }
    if !(tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node")) || tool_exists("npx")) {
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("no TypeScript runner (tsx or tsc+node) on PATH, but {REQUIRE_ENV} is set");
        }
        eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
        return false;
    }
    true
}

#[test]
fn an_agents_emission_reaches_its_subscriber_through_the_outbox() {
    if !can_run() {
        return;
    }
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/behaviour/agent_outbox");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("agent-outbox")
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(&fixture)
        .arg("--output")
        .arg(&out_root)
        .args(["--format", "json"])
        .output()
        .expect("run bynk test");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "the fixture's suite passes:\n{stdout}\n{stderr}"
    );
    let doc: serde_json::Value =
        serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("a JSON document: {e}\n{stdout}"));
    assert_eq!(doc["passed"], 1, "{doc}");
    assert_eq!(doc["failed"], 0, "{doc}");
}
