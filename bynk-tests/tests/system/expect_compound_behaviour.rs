//! #5217: a failed `expect` over `&&`, `||` or `implies` reports the leaves that failed and the
//! values they read. `--format json` carries them as `failed` and `operands`.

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

fn case(doc: &serde_json::Value, name: &str) -> serde_json::Value {
    doc["suites"]
        .as_array()
        .expect("suites")
        .iter()
        .flat_map(|s| s["cases"].as_array().expect("cases"))
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("case {name:?} is in the document: {doc}"))
        .clone()
}

#[test]
fn a_failed_compound_expect_names_the_failed_leaves_and_their_values() {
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
        .join("expect-compound-out")
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/behaviour/expect_compound"),
        )
        .arg("--output")
        .arg(&out_root)
        .args(["--format", "json"])
        .output()
        .expect("run bynk test");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "a JSON document: {e}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    let message = |name: &str| case(&doc, name)["message"].as_str().unwrap().to_string();

    // The first leaf fails: it is named with its values, and nothing after it is evaluated.
    let first = message("and: the first leaf fails");
    assert!(
        first.contains("failed: holding == 3\n    expected: holding == 3\n    actual:   2 == 3"),
        "{first}"
    );
    assert!(!first.contains("left was"), "{first}");
    assert_eq!(
        case(&doc, "and: the first leaf fails")["failed"],
        serde_json::json!(["holding == 3"])
    );

    // A later leaf fails: the leaf, with the places its operands read.
    let later = message("and: a later leaf fails");
    assert!(later.contains("failed: left + holding == 10"), "{later}");
    assert!(later.contains("actual:   7 == 10"), "{later}");
    assert!(
        later.contains("left was 4") && later.contains("holding was 3"),
        "{later}"
    );
    assert_eq!(
        case(&doc, "and: a later leaf fails")["operands"],
        serde_json::json!([
            {"expr": "left", "value": "4"},
            {"expr": "holding", "value": "3"}
        ])
    );

    // `||`: every disjunct failed.
    let or = message("or: none held");
    assert!(or.contains("none held:"), "{or}");
    assert!(
        or.contains("actual:   0 == 1") && or.contains("actual:   6 == 2"),
        "{or}"
    );
    assert_eq!(
        case(&doc, "or: none held")["failed"],
        serde_json::json!(["a == 1", "b == 2"])
    );

    // `implies`: the antecedent held, the consequent failed.
    let implies = message("implies: the consequent fails");
    assert!(implies.contains("the antecedent held:"), "{implies}");
    assert!(
        implies.contains("failed: left > 0") && implies.contains("actual:   0 > 0"),
        "{implies}"
    );

    // A call is never run again for the report: its leaf is named by its source only.
    let call = message("a call leaf is not run again");
    assert!(call.contains("failed: double(n) == 7"), "{call}");
    assert!(!call.contains("actual:"), "{call}");

    // Nested connectives report the inner failure.
    let nested = message("nested");
    assert!(
        nested.contains("failed: a > 5") && nested.contains("actual:   2 > 5"),
        "{nested}"
    );

    // An `is` binding keeps the plain message and has no `failed`.
    let bound = case(&doc, "an is binding keeps the plain report");
    assert!(
        bound["message"]
            .as_str()
            .unwrap()
            .contains("expect r is Ok(n) && n == 8"),
        "{bound}"
    );
    assert!(bound.get("failed").is_none(), "{bound}");

    // A `Duration` prints as Bynk writes it (#5216), not as its millisecond count.
    let duration = message("a duration leaf prints as Bynk does");
    assert!(
        duration.contains("actual:   3.seconds == 5.seconds"),
        "{duration}"
    );

    // A read the whole claim compared with a literal is still comparable inside the report
    // (TypeScript has narrowed it there): both of these must pass `tsc`.
    let pinned = message("a number the claim pinned compiles");
    assert!(
        pinned.contains("failed: b == 3") && pinned.contains("actual:   2 == 3"),
        "{pinned}"
    );
    assert_eq!(
        case(&doc, "a string the claim pinned compiles")["outcome"],
        "pass"
    );

    // A `property`'s failure keeps the report of the shrunk run, and `failed` in the JSON.
    let property = case(&doc, "a property reports the leaves of a compound expect");
    let text = property["message"].as_str().unwrap();
    assert!(
        text.contains("none held:") && text.contains("failed: n > 5"),
        "{text}"
    );
    assert!(
        text.contains("property failed after") && text.contains("reproduce: bynk test"),
        "{text}"
    );
    assert_eq!(property["failed"], serde_json::json!(["n > 5", "n < 0"]));

    // A pass carries neither.
    let pass = case(&doc, "a passing compound passes");
    assert_eq!(pass["outcome"], "pass");
    assert!(pass.get("failed").is_none() && pass.get("operands").is_none());
}
