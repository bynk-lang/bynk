//! #5216: a failed case's report hangs entirely at one level under its `✗`: the predicate, `expected:`
//! and `actual:`, `<subject> was …`, `none held:` with its leaves nested a level deeper, `at`, and a
//! property's counterexample and reproduce lines. Before, only the first line was indented under the
//! `✗` and every later one sat two columns to its left. The re-indent is the human print's alone: the
//! JSON document's `message` and the ndjson stream keep the text they always had.
//!
//! Drives the real `bynk test` CLI; skips loudly where no TypeScript runner exists.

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

fn run(extra: &[&str], out_dir: &str) -> String {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/5216_report_indent");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(out_dir)
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(fixture)
        .arg("--output")
        .arg(&out_root)
        .args(extra)
        .output()
        .expect("run bynk test");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The report with the property's seed (it varies by run) replaced.
fn normalised(out: &str) -> String {
    let mut s = String::new();
    for line in out.lines() {
        let mut line = line.to_string();
        while let Some(i) = line.find("0x") {
            let end = line[i + 2..]
                .find(|c: char| !c.is_ascii_hexdigit())
                .map_or(line.len(), |n| i + 2 + n);
            line.replace_range(i..end, "<seed>");
        }
        s.push_str(&line);
        s.push('\n');
    }
    s
}

#[test]
fn every_line_of_a_failure_hangs_at_one_level_under_its_cross() {
    if !can_run() {
        return;
    }
    let report = normalised(&run(&[], "report-indent"));
    let want = "demo.c:
  ✗ comparison
    expect f(1) == 5
    expected: f(1) == 5
    actual:   2 == 5
    at src/tests/c.test.bynk:3:12
  ✗ is
    expect s is Dot
    s was Circle(radius: 2)
    at src/tests/c.test.bynk:8:12
  ✗ compound or
    expect f(1) == 5 || f(2) == 9
    none held:
      failed: f(1) == 5
      failed: f(2) == 9
    at src/tests/c.test.bynk:12:12
  ✗ compound and
    expect f(1) == 2 && f(2) == 9
    at src/tests/c.test.bynk:16:12
  ✗ a property
    property failed after 1 cases (seed <seed>)
    shrunk counterexample:  n = 0
    expect f(n) == 0
    reproduce: bynk test src/tests/c.test.bynk --seed <seed>
";
    assert!(
        report.contains(want),
        "the report:\n{report}\nexpected it to contain:\n{want}"
    );
}

#[test]
fn the_json_message_is_the_text_it_always_was() {
    if !can_run() {
        return;
    }
    let doc: serde_json::Value =
        serde_json::from_str(&run(&["--format", "json"], "report-indent-json"))
            .expect("a JSON document");
    let cases = doc["suites"][0]["cases"].as_array().unwrap();
    let message = |name: &str| {
        cases
            .iter()
            .find(|c| c["name"] == name)
            .and_then(|c| c["message"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    // The JSON carries the message unindented by the human print: the lines after the first sit at 2.
    let comparison = message("comparison");
    assert!(
        comparison.contains("\n  expected: f(1) == 5\n  actual:   2 == 5\n  at "),
        "{comparison}"
    );
    assert!(!comparison.contains("\n    expected:"), "{comparison}");
}
