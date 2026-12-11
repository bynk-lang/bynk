//! #5274: a case can claim that a function refused its `requires` (`expect <call> violates <clause>`),
//! so `bynk test --mutate`'s weakened-`requires` mutant (`>` to `>=` on `cents > 0`) is killed. Without
//! the claim no passing case can tell the weaker rule from the original, and the mutant survives.
//!
//! Drives the real `bynk test --mutate` against `behaviour/mutate_requires_claim`; skips loudly without
//! `tsc` and `node`, as `mutate_behaviour` does.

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
    if !(tool_exists("tsc") && tool_exists("node")) {
        assert!(
            std::env::var(REQUIRE_ENV).is_err(),
            "no tsc+node on PATH, but {REQUIRE_ENV} is set"
        );
        eprintln!("skipping: no tsc+node on PATH");
        return false;
    }
    true
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/behaviour/mutate_requires_claim")
}

/// A copy of the fixture whose suite is `suite`, so each test runs in its own tree.
fn project(name: &str, suite: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let rules = std::fs::read_to_string(fixture().join("src/demo/rules.bynk")).unwrap();
    for (rel, text) in [
        ("src/demo/rules.bynk", rules.as_str()),
        ("src/tests/rules.test.bynk", suite),
    ] {
        let to = dir.join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, text).unwrap();
    }
    dir
}

/// `(line, column, from, to, status)` of each mutant `bynk test --mutate` reports.
fn mutants(project: &PathBuf) -> Vec<(u64, u64, String, String, String)> {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(project)
        .args(["--mutate", "--format", "json"])
        .output()
        .expect("run bynk test --mutate");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "a JSON document: {e}\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    doc["mutation"]["mutants"]
        .as_array()
        .expect("mutants")
        .iter()
        .map(|m| {
            (
                m["line"].as_u64().unwrap(),
                m["column"].as_u64().unwrap(),
                m["from"].as_str().unwrap().to_string(),
                m["to"].as_str().unwrap().to_string(),
                m["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn a_weakened_requires_is_killed_by_a_claim_that_the_function_refuses() {
    if !can_run() {
        return;
    }
    let suite = std::fs::read_to_string(fixture().join("src/tests/rules.test.bynk")).unwrap();
    let all = mutants(&project("mutate-requires-claim", &suite));
    // Line 6 is `requires a_charge_is_positive: cents > 0`; its `>` to `>=` weakens it.
    let weakened: Vec<_> = all.iter().filter(|m| m.0 == 6 && m.3 == ">=").collect();
    assert_eq!(
        weakened.len(),
        1,
        "the weakened requires is generated: {all:?}"
    );
    assert_eq!(weakened[0].4, "killed", "and the claim kills it: {all:?}");
}

#[test]
fn without_the_claim_the_weakened_requires_survives() {
    if !can_run() {
        return;
    }
    let suite = "suite demo.rules {\n  case \"a charge goes through\" {\n    expect fakeCharge(\"o1\", 5) == Ok(5)\n  }\n}\n";
    let all = mutants(&project("mutate-requires-no-claim", suite));
    let weakened: Vec<_> = all.iter().filter(|m| m.0 == 6 && m.3 == ">=").collect();
    assert_eq!(weakened.len(), 1, "{all:?}");
    assert_eq!(
        weakened[0].4, "survived",
        "no passing case can kill it: {all:?}"
    );
}
