//! S3.1 (#4862): `scripts/ci/suite-record.sh` derives the `Suite record (full)` check run from
//! the post-merge run's jobs, and ci.yml wires it to the push run of `main` only, with
//! `checks: write` on that one job. The script is run on stubbed `needs` data; the workflow
//! shape is checked against ci.yml as written.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

const MSRV: &str = "MSRV (cargo check on declared rust-version)";
const SYSTEM: &str = "System tests (Linux)";

/// `needs` JSON from (job, result) pairs.
fn needs(rows: &[(&str, &str)]) -> String {
    let body: Vec<String> = rows
        .iter()
        .map(|(k, r)| format!(r#""{k}":{{"result":"{r}"}}"#))
        .collect();
    format!("{{{}}}", body.join(","))
}

const ALL_GREEN: [(&str, &str); 6] = [
    ("test", "success"),
    ("test-os", "success"),
    ("test-system", "success"),
    ("node-floor", "success"),
    ("msrv", "success"),
    ("ci-green", "success"),
];

/// Runs the script; returns (conclusion, summary).
fn record(needs_json: &str, queue: &str, linux: &str, other: &str) -> (String, String) {
    let out = Command::new("bash")
        .arg(root().join("scripts/ci/suite-record.sh"))
        .env("NEEDS", needs_json)
        .env("QUEUE_PASSED", queue)
        .env("TEST_LINUX", linux)
        .env("TEST_OTHER", other)
        .env("RUN_ID", "42")
        .env("RUN_ATTEMPT", "2")
        .env("SHA", "abc123")
        .output()
        .expect("run suite-record.sh");
    assert!(
        out.status.success(),
        "script failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("script prints JSON");
    (
        v["conclusion"].as_str().unwrap().to_string(),
        v["summary"].as_str().unwrap().to_string(),
    )
}

fn plain(rows: &[(&str, &str)]) -> (String, String) {
    record(
        &needs(rows),
        "[]",
        r#"["ubuntu-latest"]"#,
        r#"["windows-latest","macos-latest"]"#,
    )
}

fn with(job: &str, result: &str) -> Vec<(String, String)> {
    ALL_GREEN
        .iter()
        .map(|(k, r)| {
            (
                k.to_string(),
                if *k == job { result } else { r }.to_string(),
            )
        })
        .collect()
}

fn plain_with(job: &str, result: &str) -> (String, String) {
    let rows = with(job, result);
    let refs: Vec<(&str, &str)> = rows.iter().map(|(k, r)| (k.as_str(), r.as_str())).collect();
    plain(&refs)
}

#[test]
fn every_leg_passing_is_green_and_the_summary_names_the_run_and_legs() {
    let (c, s) = plain(&ALL_GREEN);
    assert_eq!(c, "success");
    for want in [
        "abc123",
        "run 42",
        "attempt 2",
        "System tests (Linux) | ci | passed",
        "CI green | - | success",
    ] {
        assert!(s.contains(want), "{want:?} missing from:\n{s}");
    }
}

#[test]
fn any_leg_that_did_not_pass_makes_the_record_red() {
    for job in [
        "test",
        "test-os",
        "test-system",
        "node-floor",
        "msrv",
        "ci-green",
    ] {
        for bad in ["failure", "cancelled", "abandoned", "skipped"] {
            let (c, s) = plain_with(job, bad);
            assert_eq!(c, "failure", "{job} {bad}: {s}");
        }
    }
}

#[test]
fn a_leg_missing_from_needs_is_red() {
    let rows: Vec<(&str, &str)> = ALL_GREEN
        .iter()
        .copied()
        .filter(|(k, _)| *k != "test-os")
        .collect();
    let (c, s) = plain(&rows);
    assert_eq!(c, "failure");
    assert!(s.contains("missing"), "{s}");
}

#[test]
fn a_skip_the_merge_queue_covers_counts_and_is_recorded_as_queue() {
    let rows = with("msrv", "skipped");
    let refs: Vec<(&str, &str)> = rows.iter().map(|(k, r)| (k.as_str(), r.as_str())).collect();
    let queue = format!(r#"["{MSRV}","{SYSTEM}"]"#);
    let (c, s) = record(
        &needs(&refs),
        &queue,
        r#"["ubuntu-latest"]"#,
        r#"["windows-latest"]"#,
    );
    assert_eq!(c, "success", "{s}");
    assert!(s.contains(&format!("{MSRV} | - | queue")), "{s}");
}

#[test]
fn queue_cover_does_not_excuse_a_leg_that_ran_and_failed() {
    let rows = with("msrv", "failure");
    let refs: Vec<(&str, &str)> = rows.iter().map(|(k, r)| (k.as_str(), r.as_str())).collect();
    let (c, _) = record(&needs(&refs), &format!(r#"["{MSRV}"]"#), "[]", "[]");
    assert_eq!(c, "failure");
}

#[test]
fn the_linux_test_leg_is_covered_only_by_its_own_name_in_queue_passed() {
    let rows = with("test", "skipped");
    let refs: Vec<(&str, &str)> = rows.iter().map(|(k, r)| (k.as_str(), r.as_str())).collect();
    let covered = r#"["Test suite (ubuntu-latest)"]"#;
    let (c, s) = record(&needs(&refs), covered, "[]", r#"["windows-latest"]"#);
    assert_eq!(c, "success", "{s}");
    assert!(s.contains("Test suite (ubuntu-latest) | ci | queue"), "{s}");
    // An empty Linux list alone is not cover.
    let (c, _) = record(&needs(&refs), "[]", "[]", r#"["windows-latest"]"#);
    assert_eq!(c, "failure");
}

#[test]
fn a_stamp_commit_with_the_os_legs_left_to_its_parent_is_neutral_not_queue_cover() {
    // `test-os` is skipped with an empty `test_other`: the parent passed macOS.
    let rows = with("test-os", "skipped");
    let refs: Vec<(&str, &str)> = rows.iter().map(|(k, r)| (k.as_str(), r.as_str())).collect();
    let (c, s) = record(&needs(&refs), "[]", r#"["ubuntu-latest"]"#, "[]");
    assert_eq!(c, "neutral", "{s}");
    assert!(
        s.contains("Test suite (windows/macos) | ci-os | parent"),
        "{s}"
    );
    assert!(!s.contains("| queue"), "must not claim queue cover:\n{s}");
    // A skipped OS job with legs planned is not the parent's cover.
    let (c, _) = record(
        &needs(&refs),
        "[]",
        r#"["ubuntu-latest"]"#,
        r#"["windows-latest"]"#,
    );
    assert_eq!(c, "failure");
}

#[test]
fn a_failed_changes_job_is_red_and_claims_no_cover() {
    // `changes` failed: its outputs are empty strings and the test legs were skipped.
    let rows = [
        ("test", "skipped"),
        ("test-os", "skipped"),
        ("test-system", "skipped"),
        ("node-floor", "skipped"),
        ("msrv", "skipped"),
        ("ci-green", "failure"),
    ];
    let (c, s) = record(&needs(&rows), "", "", "");
    assert_eq!(c, "failure", "{s}");
    assert!(!s.contains("| queue") && !s.contains("| parent"), "{s}");
    // Even if `ci-green` were green, unknown outputs are never read as cover.
    let mut rows = rows;
    rows[5] = ("ci-green", "success");
    let (c, s) = record(&needs(&rows), "", "", "");
    assert_eq!(c, "failure", "{s}");
}

#[test]
fn the_summary_records_the_profile_each_leg_ran() {
    let (_, s) = plain(&ALL_GREEN);
    assert!(s.contains("Test suite (windows/macos) | ci-os |"), "{s}");
    assert!(s.contains("System tests (Linux) | ci |"), "{s}");
    assert!(s.contains("ci-os"), "{s}");
}

fn workflow() -> String {
    std::fs::read_to_string(root().join(".github/workflows/ci.yml")).expect("read ci.yml")
}

/// The text of one top-level job (from `  name:` to the next top-level job or section rule).
fn job(text: &str, name: &str) -> String {
    let header = format!("\n  {name}:\n");
    let start = text
        .find(&header)
        .unwrap_or_else(|| panic!("no job {name}"))
        + 1;
    let rest = &text[start + header.len() - 1..];
    let end = rest
        .find("\n  # ----")
        .or_else(|| rest.find("\n  ci-green:"))
        .unwrap_or(rest.len());
    rest[..end].to_string()
}

#[test]
fn the_record_job_runs_only_on_pushes_to_main_and_alone_holds_checks_write() {
    let text = workflow();
    let j = job(&text, "suite-record");
    assert!(
        j.contains("github.event_name == 'push' && github.ref == 'refs/heads/main'"),
        "suite-record must run on the push run of main only:\n{j}"
    );
    assert!(j.contains("checks: write"), "{j}");
    assert!(
        j.contains("name: Suite record") || j.contains("\"Suite record (full)\""),
        "{j}"
    );
    let grants = text.lines().filter(|l| l.trim() == "checks: write").count();
    assert_eq!(
        grants, 1,
        "`checks: write` belongs to the suite-record job alone"
    );
    assert!(
        text.contains("EXEMPT=\"coverage promote ci-green nightly-report suite-record suite-alert suite-alert-report\""),
        "suite-record must be exempt in ci-green's audit (it reports ci-green)"
    );
}
