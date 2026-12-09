//! #5255: a failed observation lists the calls the harness recorded: how many, and each one's
//! arguments, as the other failure reports print a value. `before` lists the order the calls were
//! issued in, a long list is cut and says so, and a `Secret` or an `Authorization` argument is not
//! listed, as it is not in the record `trace` yields. `--format json` carries the whole list as
//! `actual`, in the printed form.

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

fn run(extra: &[&str], out_dir: &str) -> Option<(String, String)> {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return None;
    }
    if !have_runner() {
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
                .join("tests/fixtures/behaviour/5255_observation_report"),
        )
        .arg("--output")
        .arg(&out_root)
        .args(extra)
        .output()
        .expect("run bynk test");
    Some((
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

#[test]
fn a_failed_observation_lists_the_recorded_calls_and_never_a_secret() {
    let Some((text, err)) = run(&[], "observation-report-human") else {
        return;
    };
    let text = format!("{text}{err}");

    // A count that is not met, and a `with` that matches nothing: the calls, by parameter name.
    assert!(
        text.contains(
            "expect Pay.authorise called once\n    recorded: 2 calls\n      { order: \"o1\", amount: 2500 }\n      { order: \"o2\", amount: 2501 }"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "expect Pay.authorise called once with amount == 7500\n    recorded: 2 calls"
        ),
        "{text}"
    );

    // One call, and none.
    assert!(
        text.contains(
            "expect Stock.reserve never called\n    recorded: 1 call\n      { sku: \"a\" }"
        ),
        "{text}"
    );
    assert!(
        text.contains("expect Pay.refund called\n    recorded: no calls"),
        "{text}"
    );

    // `before`: the order the calls were issued in, and an operation that was never called.
    assert!(
        text.contains(
            "expect Stock.reserve before Pay.authorise\n    recorded, in the order issued:\n      Pay.authorise { order: \"o1\", amount: 2500 }\n      Stock.reserve { sku: \"a\" }\n      Pay.authorise { order: \"o2\", amount: 2501 }"
        ),
        "{text}"
    );
    assert!(
        text.contains("      Stock.reserve { sku: \"a\" }\n      (no calls to Stock.release)"),
        "{text}"
    );

    // A `Secret` and an `Authorization` an operation takes are not listed: the other arguments are.
    // The block of one case: from its name to the next result line.
    let block = |name: &str| -> String {
        let start = text
            .find(name)
            .unwrap_or_else(|| panic!("{name:?} in:\n{text}"));
        let rest = &text[start..];
        let end = rest[name.len()..]
            .find(['✗', '✓'])
            .map_or(rest.len(), |i| i + name.len());
        rest[..end].to_string()
    };
    let top = block("a secret and an authorization are not listed");
    assert!(
        top.contains("recorded: 1 call\n      { user: \"ada\", channel: \"web\" }"),
        "{top}"
    );
    for leaked in ["hunter2", "Bearer", "<secret>", "token:", "bearer:"] {
        assert!(!top.contains(leaked), "{leaked:?} must not appear:\n{top}");
    }

    // A secret held inside another argument (a `Request`'s `authorization`) prints as the fixed
    // marker a secret prints as: its value and its length are not there.
    let nested = block("a secret held inside another argument is not listed");
    assert!(
        nested.contains("\"authorization\":Some(\"<secret>\")"),
        "{nested}"
    );
    for leaked in ["hunter2", "Bearer"] {
        assert!(
            !text.contains(leaked),
            "{leaked:?} must not appear:\n{text}"
        );
    }

    // A long list is cut at twelve, and says how many were cut.
    assert!(
        text.contains("recorded: 15 calls") && text.contains("… 3 more calls"),
        "{text}"
    );
}

#[test]
fn the_json_report_carries_the_whole_list_as_actual() {
    let Some((out, err)) = run(&["--format", "json"], "observation-report-json") else {
        return;
    };
    let doc: serde_json::Value = serde_json::from_str(&out)
        .unwrap_or_else(|e| panic!("a JSON document: {e}\nstdout:\n{out}\nstderr:\n{err}"));
    let case = |name: &str| -> serde_json::Value {
        doc["suites"]
            .as_array()
            .expect("suites")
            .iter()
            .flat_map(|s| s["cases"].as_array().expect("cases"))
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("case {name:?} is in the document"))
            .clone()
    };
    assert_eq!(
        case("a count that is not met lists the calls")["actual"],
        "[{ order: \"o1\", amount: 2500 }, { order: \"o2\", amount: 2501 }]"
    );
    assert_eq!(case("nothing was recorded")["actual"], "[]");
    assert_eq!(
        case("before lists the order issued")["actual"],
        "[Stock.reserve { sku: \"a\" }]"
    );
    assert_eq!(
        case("a secret and an authorization are not listed")["actual"],
        "[{ user: \"ada\", channel: \"web\" }]"
    );

    // The message cuts the list; `actual` does not.
    let long = case("a long list is cut");
    assert!(long["message"].as_str().unwrap().contains("… 3 more calls"));
    assert!(long["actual"].as_str().unwrap().contains("\"o14\""));

    // A secret held inside another argument is the fixed marker; the value is nowhere.
    let nested = case("a secret held inside another argument is not listed");
    let actual = nested["actual"].as_str().unwrap();
    assert!(
        actual.contains("\"authorization\":Some(\"<secret>\")"),
        "{actual}"
    );
    assert!(
        !case("a secret and an authorization are not listed")["actual"]
            .as_str()
            .unwrap()
            .contains("<secret>")
    );

    // No failed leaves, and no secret value anywhere in the document.
    assert!(case("nothing was recorded").get("failed").is_none());
    for leaked in ["hunter2", "Bearer"] {
        assert!(!out.contains(leaked), "{leaked:?} must not appear:\n{out}");
    }
}
