//! #5214: the runner attacks a contract whose parameters are composites (a record, a sum, a list, an
//! `Option`, a nesting of them), not only primitives. A false `ensures` over a record parameter is
//! caught with a case count, the seed and a shrunk counterexample, and `--seed` reproduces the run.
//! (The passing composite attacks are the `positive/5214_composite_contract_attack` fixture, run by
//! `behaviour_fixtures`.)
//!
//! Drives the real `bynk test` CLI; skips loudly where no TypeScript runner exists, as
//! `contract_behaviour` does (`BYNK_REQUIRE_TSC=1` turns the skip into a failure).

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

fn run(seed: &str, out_dir: &str) -> String {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/5214_composite_violation");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(out_dir)
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(fixture)
        .arg("--output")
        .arg(&out_root)
        .arg("--seed")
        .arg(seed)
        .output()
        .expect("run bynk test");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    s
}

#[test]
fn a_false_ensures_over_a_record_parameter_is_caught_with_a_seed_and_a_counterexample() {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return;
    }
    if !(tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node")) || tool_exists("npx")) {
        assert!(
            std::env::var(REQUIRE_ENV).is_err(),
            "no TypeScript runner on PATH, but {REQUIRE_ENV} is set"
        );
        eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
        return;
    }
    let first = run("0x5f3a", "composite-violation-a");
    assert!(
        first.contains("✗ contract total"),
        "the attack is a failing case:\n{first}"
    );
    assert!(first.contains("property failed after"), "{first}");
    assert!(first.contains("(seed 0x5f3a)"), "{first}");
    assert!(
        first.contains("contract violated: postcondition `small` of total"),
        "the guard names the clause:\n{first}"
    );
    let counterexample = |s: &str| {
        s.lines()
            .find(|l| l.contains("shrunk counterexample:"))
            .map(str::to_string)
    };
    let line = counterexample(&first).expect("a shrunk counterexample line");
    assert!(
        line.contains(r#"l = { qty: "#) && line.contains(r#", cents: "#),
        "the record is shown with its fields:\n{line}"
    );

    // The same seed gives the same counterexample.
    let second = run("0x5f3a", "composite-violation-b");
    assert_eq!(counterexample(&second), Some(line));
}
