//! #5555: `scripts/ci/rerun-unallocated.sh` re-runs a `CI` run on `main` that failed only because
//! GitHub never gave a job a runner, and never one in which a job ran and failed. A stub `gh` answers
//! the lookups with fixtures through the script's real `--jq` filters and records the re-run.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// One job of the run: `ran` says whether it got a runner and ran a step.
fn job(name: &str, conclusion: Option<&str>, ran: bool) -> String {
    let conclusion = conclusion.map_or("null".to_string(), |c| format!("\"{c}\""));
    let (runner, steps) = if ran {
        (7, r#"[{"name":"s"}]"#)
    } else {
        (0, "[]")
    };
    format!(r#"{{"name":"{name}","conclusion":{conclusion},"runner_id":{runner},"steps":{steps}}}"#)
}

struct Run<'a> {
    mode: &'a str,
    event: &'a str,
    attempt: &'a str,
    /// `None` makes the lookup fail.
    jobs: Option<Vec<String>>,
    newest: &'a str,
}

impl Default for Run<'_> {
    fn default() -> Self {
        Run {
            mode: "rerun",
            event: "schedule",
            attempt: "1",
            jobs: Some(dropped_macos()),
            newest: "42",
        }
    }
}

/// The nightly of 21 December 2026: the macOS leg dropped, coverage over its limit, `CI green` red.
fn dropped_macos() -> Vec<String> {
    vec![
        job("Test suite (ubuntu-latest)", Some("success"), true),
        job("Test suite (macos-latest)", Some("cancelled"), false),
        job("Coverage (report-only)", Some("cancelled"), true),
        job("CI green", Some("failure"), true),
        job("Report a failed nightly", None, true),
    ]
}

impl Run<'_> {
    /// (the answer on stdout, the reason on stderr, the writes the stub saw); `None` without `jq`.
    fn go(&self, tag: &str) -> Option<(String, String, String)> {
        let jq = Command::new("jq").arg("--version").output().is_ok();
        assert!(jq || !cfg!(target_os = "linux"), "jq is required");
        if !jq {
            return None;
        }
        let dir = std::env::temp_dir().join(format!("bynk-ci-rerun-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(jobs) = &self.jobs {
            let text = format!(r#"{{"jobs":[{}]}}"#, jobs.join(","));
            std::fs::write(dir.join("jobs.json"), text).unwrap();
        }
        let runs = format!(r#"{{"workflow_runs":[{{"id":{}}}]}}"#, self.newest);
        std::fs::write(dir.join("runs.json"), runs).unwrap();
        let gh = dir.join("gh");
        std::fs::write(
            &gh,
            r#"#!/bin/sh
q=""; prev=""
for a in "$@"; do [ "$prev" = "--jq" ] && q=$a; prev=$a; done
case "$*" in
  *"--method POST"*) printf '%s\n' "$*" >> "$STUB_DIR/calls.log" ;;
  *"/actions/runs/42/jobs"*) [ -f "$STUB_DIR/jobs.json" ] || exit 1; jq -r "$q" "$STUB_DIR/jobs.json" ;;
  *"/workflows/ci.yml/runs?branch=main&event=push"*) jq -r "$q" "$STUB_DIR/runs.json" ;;
  *) exit 1 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
        let out = Command::new("bash")
            .arg(root().join("scripts/ci/rerun-unallocated.sh"))
            .arg(self.mode)
            .env("PATH", path)
            .env("STUB_DIR", &dir)
            .env("GH_REPO", "o/r")
            .env("RUN_ID", "42")
            .env("RUN_ATTEMPT", self.attempt)
            .env("RUN_EVENT", self.event)
            .env_remove("MAX_ATTEMPTS")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "script failed: {err}");
        let calls = std::fs::read_to_string(dir.join("calls.log")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        let answer = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Some((answer, err, calls))
    }

    fn refuses(&self, tag: &str, reason: &str) {
        let Some((answer, err, calls)) = self.go(tag) else {
            return;
        };
        assert_eq!(answer, "no", "{err}");
        assert!(err.contains(reason), "{err}");
        assert!(calls.is_empty(), "{calls}");
    }
}

#[test]
fn a_leg_that_never_got_a_runner_is_re_run() {
    for event in ["schedule", "push"] {
        let run = Run {
            event,
            ..Run::default()
        };
        let Some((answer, err, calls)) = run.go(&format!("due-{event}")) else {
            return;
        };
        assert_eq!(answer, "yes", "{err}");
        assert!(
            err.contains("never given a runner: Test suite (macos-latest)"),
            "{err}"
        );
        assert_eq!(
            calls.trim(),
            "api --method POST repos/o/r/actions/runs/42/rerun-failed-jobs"
        );
    }
}

#[test]
fn an_abandoned_leg_counts_as_never_placed() {
    let run = Run {
        jobs: Some(vec![job(
            "Test suite (macos-latest)",
            Some("abandoned"),
            false,
        )]),
        ..Run::default()
    };
    let Some((answer, err, _)) = run.go("abandoned") else {
        return;
    };
    assert_eq!(answer, "yes", "{err}");
}

#[test]
fn check_answers_without_re_running() {
    let run = Run {
        mode: "check",
        ..Run::default()
    };
    let Some((answer, err, calls)) = run.go("check") else {
        return;
    };
    assert_eq!(answer, "yes", "{err}");
    assert!(calls.is_empty(), "{calls}");
}

#[test]
fn a_job_that_ran_and_failed_is_never_re_run() {
    for (tag, conclusion) in [
        ("failed", "failure"),
        ("timeout", "timed_out"),
        ("cut", "cancelled"),
    ] {
        let mut jobs = dropped_macos();
        jobs.push(job("System tests (Linux)", Some(conclusion), true));
        Run {
            jobs: Some(jobs),
            ..Run::default()
        }
        .refuses(tag, "failed: System tests (Linux)");
    }
}

#[test]
fn a_red_gate_with_no_dropped_job_is_not_re_run() {
    Run {
        jobs: Some(vec![job("CI green", Some("failure"), true)]),
        ..Run::default()
    }
    .refuses("gate", "no job failed");
}

#[test]
fn it_stops_at_the_last_attempt() {
    Run {
        attempt: "4",
        ..Run::default()
    }
    .refuses("last", "attempt 4 of 4");
}

#[test]
fn an_unreadable_run_is_not_re_run() {
    Run {
        jobs: None,
        ..Run::default()
    }
    .refuses("unreadable", "could not be read");
}

#[test]
fn a_push_run_main_has_moved_past_is_left_alone() {
    Run {
        event: "push",
        newest: "43",
        ..Run::default()
    }
    .refuses("newer", "newer run (43)");
}

#[test]
fn a_pull_request_run_is_left_to_its_author() {
    Run {
        event: "pull_request",
        ..Run::default()
    }
    .refuses("pr", "pull_request");
}

/// The jobs the script leaves out are named in `ci.yml`: a rename there must reach the script.
#[test]
fn the_jobs_it_does_not_count_exist() {
    let ci = std::fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    let script = std::fs::read_to_string(root().join("scripts/ci/rerun-unallocated.sh")).unwrap();
    for name in ["CI green", "Coverage (report-only)"] {
        assert!(ci.contains(&format!("\n    name: {name}\n")), "{name}");
        assert!(script.contains(&format!(".name != \"{name}\"")), "{name}");
    }
}

/// `workflow_run` holds a write token for any run: only the default branch's scripts are checked out,
/// and the run's values reach the shell through `env:` alone.
#[test]
fn the_workflow_runs_only_default_branch_code_for_runs_on_main() {
    let text = std::fs::read_to_string(root().join(".github/workflows/ci-rerun.yml")).unwrap();
    assert!(text.contains("\npermissions: {}\n"));
    assert!(text.contains("ref: ${{ github.event.repository.default_branch }}"));
    assert!(text.contains("head_repository.full_name == github.repository"));
    assert!(text.contains("head_branch == 'main'"));
    let run = text.lines().filter(|l| l.trim().starts_with("run:"));
    assert_eq!(
        run.map(str::trim).collect::<Vec<_>>(),
        ["run: bash scripts/ci/rerun-unallocated.sh rerun"]
    );
}
