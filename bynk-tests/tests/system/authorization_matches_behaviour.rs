//! #5365: a suite asserts on the credential a request carries with `Authorization.matches` (constant
//! time, as `Secret.matches` is) or, inside a case, `reveal()`. A failed check lists the call with
//! the credential as `<secret>`, never its text.

use std::path::PathBuf;
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";
const TOKEN: &str = "ghs_test";

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn run(extra: &[&str], out_dir: &str) -> Option<String> {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return None;
    }
    if !(tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node")) || tool_exists("npx")) {
        assert!(
            std::env::var(REQUIRE_ENV).is_err(),
            "no TypeScript runner on PATH, but {REQUIRE_ENV} is set"
        );
        eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
        return None;
    }
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(out_dir)
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/behaviour/5365_authorization_matches"),
        )
        .arg("--output")
        .arg(&out_root)
        .args(extra)
        .output()
        .expect("run bynk test");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Some(text)
}

#[test]
fn a_suite_asserts_on_the_credential_with_matches_and_reveal() {
    let Some(text) = run(&[], "authorization-matches-human") else {
        return;
    };
    for passed in [
        "the request carries the credential",
        "a different credential is not a match",
        "two credentials compare in a context",
        "reveal reads the credential inside a case",
    ] {
        assert!(text.contains(&format!("✓ {passed}")), "{passed}:\n{text}");
    }
    // The case that fails on purpose lists the call, and the credential is the marker.
    assert!(
        text.contains("✗ a failed credential check lists the call and never the credential"),
        "{text}"
    );
    assert!(
        text.contains("\"authorization\":Some(\"<secret>\")"),
        "{text}"
    );
    // The credential the case builds to compare with is as secret as the one the request carries.
    for leaked in [TOKEN, "ghs_other", "Bearer "] {
        assert!(
            !text.contains(leaked),
            "the credential must not appear ({leaked}):\n{text}"
        );
    }
}

#[test]
fn the_credential_is_not_in_the_json_report_either() {
    let Some(out) = run(&["--format", "json"], "authorization-matches-json") else {
        return;
    };
    assert!(out.contains("<secret>"), "{out}");
    for leaked in [TOKEN, "ghs_other", "Bearer "] {
        assert!(
            !out.contains(leaked),
            "the credential must not appear ({leaked}):\n{out}"
        );
    }
}
