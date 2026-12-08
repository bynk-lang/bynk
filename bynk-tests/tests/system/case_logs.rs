//! #5219: `bynk test` keeps a case's Worker logs with the case. A passing case prints none by
//! default, a failing one prints them under its failure, `--logs` prints every case's, and the JSON
//! document and ndjson stream always carry them. The run is byte-for-byte repeatable, because a log
//! no longer races the result line it belongs to.
//!
//! The shape is the issue's: a `system` suite over an HTTP service that logs (`Logger.info` on the
//! decline path, `Logger.error` on the approve path), whose first case used to print its line before
//! or after its result depending on timing. Toolchain-gated like the other behavioural tests.

use std::path::PathBuf;
use std::process::Command;

#[path = "../require/mod.rs"]
mod require;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

const PAYMENTS: &str = r#"context shop.payments

consumes bynk { Logger }

actor Visitor { auth = None }

service charge from http {
  on POST("/charge/:cents") (cents: Int) -> Effect[HttpResult[String]] by Visitor given Logger {
    if cents > 1000 {
      let _ <- Logger.info("processor unavailable")
      BadRequest("declined")
    } else {
      let _ <- Logger.error("charged")
      Ok("ok")
    }
  }
}
"#;

const SUITE: &str = r#"suite shop.payments as system {
  case "fails closed over the wire" {
    let r <- charge.POST("/charge/:cents", 5000) by Visitor
    expect r is BadRequest(_)
  }
  case "approves" {
    let r <- charge.POST("/charge/:cents", 10) by Visitor
    expect r is Ok(_)
  }
  case "a case that fails" {
    let r <- charge.POST("/charge/:cents", 10) by Visitor
    expect r is BadRequest(_)
  }
  case "a case that logs nothing" {
    expect 1 == 1
  }
}
"#;

fn tool_exists(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Whether the run can go ahead: it skips loudly, or fails when the gate is required.
fn runner_available() -> bool {
    // The CLI's runner detection is Unix-only, so Windows skips whatever the gate says.
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return false;
    }
    let have =
        tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node")) || tool_exists("npx");
    if !have {
        if require::is_required(REQUIRE_ENV) {
            panic!("no TypeScript runner on PATH, but {REQUIRE_ENV} is set");
        }
        eprintln!("\n!!! CASE LOGS TESTS SKIPPED !!!\nno TypeScript runner on PATH.\n");
    }
    have
}

fn project(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("case-logs-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/shop")).unwrap();
    std::fs::create_dir_all(dir.join("src/tests")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"lg\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/shop/payments.bynk"), PAYMENTS).unwrap();
    std::fs::write(dir.join("src/tests/payments.test.bynk"), SUITE).unwrap();
    dir
}

/// `bynk test` on the project with `args`: stdout, whatever the exit status (one case fails by design).
fn run(dir: &PathBuf, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(dir)
        .args(args)
        .output()
        .expect("bynk test runs");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    text
}

#[test]
fn a_failing_case_shows_its_logs_and_a_passing_one_shows_none() {
    if !runner_available() {
        return;
    }
    let dir = project("default");
    let out = run(&dir, &[]);
    let expected = "system · shop.payments:
  ✓ fails closed over the wire
  ✓ approves
  ✗ a case that fails
    expect r is BadRequest(_)
  r was {\"tag\":\"Ok\",\"value\":\"ok\"}
  at src/tests/payments.test.bynk:12:12
    logs:
      [error] charged
  ✓ a case that logs nothing

1 passed, 1 failed.";
    // The passing cases' lines (`processor unavailable`, `charged`) appear only under the failure.
    let normalised: String = out
        .lines()
        .skip_while(|l| !l.starts_with("system"))
        .collect::<Vec<_>>()
        .join("\n");
    let want: String = expected.replace("\n\n1 passed, 1 failed.", "");
    assert!(
        normalised.starts_with(&want),
        "the report:\n{out}\nexpected it to start with:\n{want}"
    );
    assert_eq!(out.matches("processor unavailable").count(), 0, "{out}");
    assert_eq!(out.matches("charged").count(), 1, "{out}");
}

#[test]
fn logs_flag_prints_every_cases_logs_under_its_result() {
    if !runner_available() {
        return;
    }
    let dir = project("flag");
    let out = run(&dir, &["--logs"]);
    let want = "  ✓ fails closed over the wire
    logs:
      [log] processor unavailable
  ✓ approves
    logs:
      [error] charged
  ✗ a case that fails";
    assert!(out.contains(want), "{out}");
    // A case that logged nothing has no block.
    assert!(out.contains("  ✓ a case that logs nothing\n"), "{out}");
}

#[test]
fn the_json_document_and_ndjson_stream_carry_every_cases_logs() {
    if !runner_available() {
        return;
    }
    let dir = project("json");
    let doc: serde_json::Value =
        serde_json::from_str(&run(&dir, &["--format", "json"])).expect("a JSON document");
    let cases = doc["suites"][0]["cases"].as_array().unwrap();
    let logs = |name: &str| {
        cases
            .iter()
            .find(|c| c["name"] == name)
            .and_then(|c| c.get("logs"))
            .cloned()
    };
    assert_eq!(
        logs("fails closed over the wire"),
        Some(serde_json::json!([{"level": "log", "text": "processor unavailable"}]))
    );
    assert_eq!(
        logs("approves"),
        Some(serde_json::json!([{"level": "error", "text": "charged"}]))
    );
    assert_eq!(logs("a case that logs nothing"), None, "omitted when empty");

    let stream = run(&dir, &["--format", "ndjson"]);
    // The runner sends a case's lines on a `logs` event ahead of the case's own; the stream folds it
    // into the case event, which keeps the document's shape, with `logs` after `actual`.
    let events: Vec<serde_json::Value> = stream
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .collect();
    assert!(events.iter().all(|e| e["type"] != "logs"), "{stream}");
    let attached = events
        .iter()
        .filter(|e| e["type"] == "case" && e.get("logs").is_some())
        .count();
    assert_eq!(attached, 3, "{stream}");
}

#[test]
fn the_run_is_byte_for_byte_repeatable() {
    if !runner_available() {
        return;
    }
    let dir = project("repeat");
    let first = run(&dir, &["--logs"]);
    for _ in 0..3 {
        assert_eq!(run(&dir, &["--logs"]), first);
    }
    let json = run(&dir, &["--format", "json"]);
    assert_eq!(run(&dir, &["--format", "json"]), json);
}
