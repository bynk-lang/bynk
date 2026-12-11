//! #5363: a record field typed `Secret` is filled by `Json.decode` from a JSON string, so a token
//! exchange's reply keeps its token a `Secret`; `Secret.of(expr)` makes one of a credential computed
//! at run time. The decoded text reaches no log, failure report or JSON document: a `Secret` prints as
//! `<secret>` wherever a value is shown, here the call record a failed observation lists, as text and
//! as `--format json`.

use std::path::PathBuf;
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";
const TOKEN: &str = "ghs_live_abc123";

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
                .join("tests/fixtures/behaviour/5363_secret_decode"),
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
fn a_decoded_secret_is_a_secret_and_never_reaches_a_failure_report() {
    let Some(text) = run(&[], "secret-decode-human") else {
        return;
    };
    for passed in [
        "a reply's token decodes as a secret",
        "a token that is not a string does not decode",
        "a secret computed at run time is made with Secret.of",
    ] {
        assert!(text.contains(&format!("✓ {passed}")), "{passed}:\n{text}");
    }
    // The observation fails on purpose, and lists the call record with the token as the marker.
    assert!(
        text.contains("recorded: 1 call\n      { cred: {\"token\":\"<secret>\",\"expires\":9} }"),
        "{text}"
    );
    assert!(
        !text.contains(TOKEN),
        "the token text must not appear:\n{text}"
    );
    assert!(!text.contains("abc123"), "no part of it either:\n{text}");
}

#[test]
fn a_decoded_secret_is_not_in_the_json_report_either() {
    let Some(out) = run(&["--format", "json"], "secret-decode-json") else {
        return;
    };
    assert!(out.contains("<secret>"), "{out}");
    assert!(
        !out.contains(TOKEN),
        "the token text must not appear:\n{out}"
    );
    assert!(!out.contains("abc123"), "no part of it either:\n{out}");
}
