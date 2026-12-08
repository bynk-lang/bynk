//! #5214: a contracted function the runner does not attack is listed, with why. The
//! runner attacks a contract whose parameters are primitives (or refined primitives); a
//! record, sum, list or `Option` parameter, a method and a parameter the generator cannot
//! inhabit leave the function guard-only: its `ensures` are asserted at the calls a test
//! makes, and nowhere else. Before this the run said nothing, so the limit went unseen.
//!
//! The listing is not a case: it is not run, not counted, and absent under `--case`. The
//! document carries it as a suite's `guard_only` (additive: a suite with none omits it).

use std::path::PathBuf;
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour")
        .join(name)
}

fn bynk(args: &[&str], project: &str, out_dir: &str) -> (bool, String, String) {
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(out_dir)
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(fixture(project))
        .arg("--output")
        .arg(&out_root)
        .args(args)
        .output()
        .expect("run bynk test");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Skips (loudly) where `bynk test` cannot run the emitted tests, as `contract_behaviour` does.
fn can_run() -> bool {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return false;
    }
    if tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node")) || tool_exists("npx") {
        return true;
    }
    assert!(
        std::env::var(REQUIRE_ENV).is_err(),
        "no TypeScript runner on PATH, but {REQUIRE_ENV} is set"
    );
    eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
    false
}

/// Every guard-only function the fixture declares, with the reason the line gives: what the
/// generator cannot draw, and a method. The record, sum, list and `Option` ones are attacked.
const EXPECTED: &[(&str, &str)] = &[
    ("contract Qty.double", "a method"),
    (
        "contract nextRun",
        "a parameter the generator cannot inhabit (`Schedule`: a `Cron` refinement has no generator)",
    ),
    (
        "contract viaResult",
        "a parameter the generator cannot inhabit (`Result[Int, String]` has no generator)",
    ),
];

#[test]
fn discovery_lists_every_unattacked_contract_with_its_reason_and_not_as_a_case() {
    let (ok, stdout, stderr) = bynk(
        &["--no-run", "--format", "json"],
        "5214_guard_only",
        "guard-only-discover",
    );
    assert!(ok, "discovery failed:\n{stdout}{stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("a JSON document");
    let suite = &doc["suites"][0];

    let listed: Vec<(&str, &str)> = suite["guard_only"]
        .as_array()
        .expect("a guard_only list")
        .iter()
        .map(|g| (g["name"].as_str().unwrap(), g["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(listed, EXPECTED, "the list, in name order");

    // The listed ones are not cases; the attacked ones are, beside the one written case.
    let cases: Vec<&str> = suite["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        cases,
        [
            "the contracted functions answer",
            "contract area",
            "contract orZero",
            "contract sum",
            "contract times",
            "contract total"
        ]
    );
}

#[test]
fn a_function_with_no_ensures_and_an_attacked_one_are_not_listed() {
    let (_, stdout, _) = bynk(
        &["--no-run", "--format", "json"],
        "5214_guard_only",
        "guard-only-unlisted",
    );
    assert!(
        !stdout.contains("contract plain"),
        "no `ensures`, no contract:\n{stdout}"
    );
    assert!(
        !stdout.contains("\"name\": \"contract times\",\n          \"reason\""),
        "an attacked contract is not guard-only:\n{stdout}"
    );
}

#[test]
fn a_suite_whose_contracts_are_all_attacked_has_no_guard_only_key() {
    // `contract_fail` has one contract, over a primitive: attacked.
    let (_, stdout, _) = bynk(
        &["--no-run", "--format", "json"],
        "contract_fail",
        "guard-only-none",
    );
    assert!(
        stdout.contains("contract dec"),
        "the attack is discovered:\n{stdout}"
    );
    assert!(
        !stdout.contains("guard_only"),
        "the key is absent when empty:\n{stdout}"
    );
}

#[test]
fn the_run_prints_the_lines_after_the_cases_and_counts_none_of_them() {
    if !can_run() {
        return;
    }
    let (ok, stdout, stderr) = bynk(&[], "5214_guard_only", "guard-only-run");
    assert!(ok, "the run passes:\n{stdout}{stderr}");
    assert!(
        stdout.contains("  ✓ the contracted functions answer"),
        "{stdout}"
    );
    assert!(
        stdout.contains("  ✓ contract times"),
        "the attack is a case:\n{stdout}"
    );
    for (name, reason) in EXPECTED {
        assert!(
            stdout.contains(&format!("  \u{b7} {name} (guard only: {reason})")),
            "missing the line for {name}:\n{stdout}"
        );
    }
    // Six cases ran; the three guard-only lines are not among them.
    assert!(stdout.contains("6 passed, 0 failed."), "{stdout}");
}

#[test]
fn the_json_run_carries_the_list_and_the_counts_are_unchanged() {
    if !can_run() {
        return;
    }
    let (ok, stdout, stderr) = bynk(
        &["--format", "json"],
        "5214_guard_only",
        "guard-only-run-json",
    );
    assert!(ok, "the run passes:\n{stdout}{stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("a JSON document");
    assert_eq!(doc["passed"], 6);
    assert_eq!(doc["failed"], 0);
    let listed = doc["suites"][0]["guard_only"]
        .as_array()
        .expect("a guard_only list");
    assert_eq!(listed.len(), EXPECTED.len());
}

#[test]
fn a_case_filter_narrows_the_run_to_the_named_case_and_drops_the_listing() {
    if !can_run() {
        return;
    }
    let (ok, stdout, stderr) = bynk(
        &["--case", "the contracted functions answer"],
        "5214_guard_only",
        "guard-only-case",
    );
    assert!(ok, "the filtered run passes:\n{stdout}{stderr}");
    assert!(!stdout.contains("guard only"), "{stdout}");
    assert!(stdout.contains("1 passed, 0 failed."), "{stdout}");
}

#[test]
fn a_case_filtered_json_run_still_carries_the_list() {
    if !can_run() {
        return;
    }
    // The document describes the suite, not the cases that ran, so the list is there under
    // `--case`; only the printed line is left out (see the test above).
    let (ok, stdout, stderr) = bynk(
        &[
            "--case",
            "the contracted functions answer",
            "--format",
            "json",
        ],
        "5214_guard_only",
        "guard-only-case-json",
    );
    assert!(ok, "the filtered run passes:\n{stdout}{stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("a JSON document");
    assert_eq!(doc["passed"], 1);
    let listed = doc["suites"][0]["guard_only"]
        .as_array()
        .expect("a guard_only list");
    assert_eq!(listed.len(), EXPECTED.len());
}
