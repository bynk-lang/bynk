//! #4919: `scripts/ci/run-report.py` decides what a finished periodic run says to the CI-health sink, and
//! `ci-health-runs.yml` holds the hard limits of a `workflow_run` workflow. The script runs against a stub `gh`
//! (one JSON file per URL) and a fixture `gates.toml`; the workflow shape is checked as written.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn slug(url: &str) -> String {
    url.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

const REPO: &str = "o/r";
const BOT: &str = "github-actions[bot]";

struct Fx {
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fx {
    fn new(tag: &str, gates: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("bynk-run-report-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".github")).unwrap();
        std::fs::write(dir.join(".github/gates.toml"), gates).unwrap();
        let gh = dir.join("gh");
        std::fs::write(
            &gh,
            "#!/bin/sh\nshift\nf=\"$STUB_DIR/$(printf %s \"$1\" | tr -c 'A-Za-z0-9' _).json\"\n[ -f \"$f\" ] || { echo \"stub gh: no answer for $1\" >&2; exit 1; }\ncat \"$f\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fx = Fx { dir };
        fx.put(
            &format!("repos/{REPO}/issues?labels=ci-health&state=open&sort=created&direction=asc&per_page=30"),
            "[]",
        );
        fx
    }

    fn put(&self, url: &str, json: &str) {
        std::fs::write(self.dir.join(format!("{}.json", slug(url))), json).unwrap();
    }

    /// The CI-health issue with the given (author, body) comments.
    fn issue(&self, comments: &[(&str, &str)]) {
        self.put(
            &format!("repos/{REPO}/issues?labels=ci-health&state=open&sort=created&direction=asc&per_page=30"),
            r#"[{"number":9}]"#,
        );
        let list: Vec<String> = comments
            .iter()
            .map(|(a, b)| {
                format!(
                    r#"{{"user":{{"login":"{a}"}},"body":{}}}"#,
                    serde_json::to_string(b).unwrap()
                )
            })
            .collect();
        self.put(
            &format!("repos/{REPO}/issues/9/comments?per_page=100"),
            &format!("[{}]", list.join(",")),
        );
    }

    /// Runs the script with the event's values; returns the `$GITHUB_OUTPUT` pairs.
    fn run(&self, env: &[(&str, &str)]) -> BTreeMap<String, String> {
        let out_file = self.dir.join("github_output");
        let _ = std::fs::remove_file(&out_file);
        let mut c = Command::new("python3");
        c.arg("-I")
            .arg(root().join("scripts/ci/run-report.py"))
            .env("GH", self.dir.join("gh"))
            .env("STUB_DIR", &self.dir)
            .env("GH_REPO", REPO)
            .env("DUE_ROOT", &self.dir)
            .env("DUE_RETRY_SLEEP", "0")
            .env("GITHUB_OUTPUT", &out_file);
        for (k, v) in env {
            c.env(k, v);
        }
        let out = c.output().expect("run run-report.py");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::read_to_string(&out_file)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
}

const GATES: &str = r#"
[gate."fuzz"]
owner = "a"
cadence = "daily"
blocking = false
alerts = "ci-health"
workflow = ".github/workflows/fuzz.yml"
jobs = ["fuzz"]

[gate."ci-green"]
owner = "a"
cadence = "per-merge"
blocking = true
alerts = "pull-request"
workflow = ".github/workflows/ci.yml"
jobs = ["ci-green"]

[gate."ci-nightly"]
owner = "a"
cadence = "daily"
blocking = false
alerts = "ci-health"
workflow = ".github/workflows/ci.yml"
jobs = ["nightly-report"]

[gate."release"]
owner = "a"
cadence = "on-dispatch"
blocking = false
alerts = "ci-health"
workflow = ".github/workflows/release.yml"
jobs = ["release"]
"#;

/// A finished scheduled run of `fuzz.yml` on main in this repository, concluding `conclusion`.
fn fuzz_run(conclusion: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("RUN_PATH", ".github/workflows/fuzz.yml"),
        ("RUN_CONCLUSION", conclusion),
        ("RUN_EVENT", "schedule"),
        ("RUN_BRANCH", "main"),
        ("RUN_REPO", REPO),
        ("RUN_ID", "555"),
    ]
}

fn marker(gate: &str, state: &str) -> String {
    format!("<!-- ci-health gate={gate} state={state} -->")
}

#[test]
fn a_failing_scheduled_run_alerts_and_a_later_pass_clears_it() {
    let fx = Fx::new("cycle", GATES);
    let out = fx.run(&fuzz_run("failure"));
    assert_eq!(out["gate"], "fuzz");
    assert_eq!(out["state"], "failing");
    assert_eq!(out["url"], "https://github.com/o/r/actions/runs/555");
    assert!(
        out["note"].contains("<!-- ci-health-runs: run failed -->")
            && out["note"].starts_with("The scheduled run of `fuzz` concluded failure"),
        "{out:?}"
    );
    // The sink now shows the failure with this reporter's tag; the next pass clears it.
    let body = format!(
        "{}\n**`fuzz` is failing**\n\n{}",
        marker("fuzz", "failing"),
        out["note"]
    );
    fx.issue(&[(BOT, &body)]);
    let out = fx.run(&fuzz_run("success"));
    assert_eq!(out["gate"], "fuzz");
    assert_eq!(out["state"], "passing");
}

#[test]
fn the_passing_note_does_not_carry_the_tag_and_an_earlier_visible_tag_still_clears() {
    let fx = Fx::new("legacy", GATES);
    // A failure raised before the tag moved into an HTML comment (its note opened with the visible tag).
    let old = format!(
        "{}\n**`fuzz` is failing**\n\nRun failed (ci-health-runs): the scheduled run of `fuzz` concluded failure; the run linked above says why.",
        marker("fuzz", "failing")
    );
    fx.issue(&[(BOT, &old)]);
    let out = fx.run(&fuzz_run("success"));
    assert_eq!(out["state"], "passing");
    // What a person reads on the recovered gate: no tag, nothing about how it is found.
    assert_eq!(out["note"], "The run of `fuzz` passed.");
    // A comment of the new form clears too (the cycle test covers it with the note as written).
    let new = format!(
        "{}\n**`fuzz` is failing**\n\nit failed <!-- ci-health-runs: run failed -->",
        marker("fuzz", "failing")
    );
    fx.issue(&[(BOT, &new)]);
    assert_eq!(fx.run(&fuzz_run("success"))["state"], "passing");
}

#[test]
fn timed_out_and_startup_failures_alert_too() {
    let fx = Fx::new("kinds", GATES);
    for c in ["timed_out", "startup_failure"] {
        assert_eq!(fx.run(&fuzz_run(c))["state"], "failing", "{c}");
    }
}

#[test]
fn a_first_success_makes_no_comment() {
    // The sink knows nothing of the gate: a success is not reported, so no "passing again" appears from nowhere.
    let fx = Fx::new("first-pass", GATES);
    assert_eq!(fx.run(&fuzz_run("success"))["gate"], "");
}

#[test]
fn a_failure_this_reporter_did_not_raise_is_never_cleared() {
    let fx = Fx::new("untagged", GATES);
    // The gate's own job (or due.yml's quiet-schedule check) reported it: a later success is not this reporter's to clear.
    for note in [
        "the job failed",
        "Quiet scheduler (due.yml): no scheduled run found",
    ] {
        let body = format!(
            "{}\n**`fuzz` is failing**\n\n{note}",
            marker("fuzz", "failing")
        );
        fx.issue(&[(BOT, &body)]);
        assert_eq!(fx.run(&fuzz_run("success"))["gate"], "", "{note}");
    }
    // And a forged marker by anyone but the sink is ignored.
    let body = format!(
        "{}\n<!-- ci-health-runs: run failed -->",
        marker("fuzz", "failing")
    );
    fx.issue(&[("mallory", &body)]);
    assert_eq!(fx.run(&fuzz_run("success"))["gate"], "");
}

#[test]
fn cancelled_runs_and_unwatched_runs_report_nothing() {
    let fx = Fx::new("nothing", GATES);
    assert_eq!(fx.run(&fuzz_run("cancelled"))["gate"], "");
    let mut other_branch = fuzz_run("failure");
    other_branch.retain(|(k, _)| *k != "RUN_BRANCH");
    other_branch.push(("RUN_BRANCH", "feature"));
    assert_eq!(fx.run(&other_branch)["gate"], "", "a run of another branch");
    let mut fork = fuzz_run("failure");
    fork.retain(|(k, _)| *k != "RUN_REPO");
    fork.push(("RUN_REPO", "mallory/r"));
    assert_eq!(fx.run(&fork)["gate"], "", "a run of a fork");
    let mut push = fuzz_run("failure");
    push.retain(|(k, _)| *k != "RUN_EVENT");
    push.push(("RUN_EVENT", "pull_request"));
    assert_eq!(fx.run(&push)["gate"], "", "a run started by a pull request");
}

#[test]
fn a_run_started_by_due_counts_as_a_dispatch() {
    let fx = Fx::new("dispatch", GATES);
    let mut run = fuzz_run("failure");
    run.retain(|(k, _)| *k != "RUN_EVENT");
    run.push(("RUN_EVENT", "workflow_dispatch"));
    assert_eq!(fx.run(&run)["state"], "failing");
}

#[test]
fn only_a_periodic_single_gate_workflow_is_reported() {
    let fx = Fx::new("scope", GATES);
    // ci.yml has several gates (and its own reports), release.yml is on-dispatch, and an unknown file has no gate.
    for path in [
        ".github/workflows/ci.yml",
        ".github/workflows/release.yml",
        ".github/workflows/nope.yml",
    ] {
        let mut run = fuzz_run("failure");
        run.retain(|(k, _)| *k != "RUN_PATH");
        run.push(("RUN_PATH", path));
        assert_eq!(fx.run(&run)["gate"], "", "{path}");
    }
}

#[test]
fn hostile_values_are_data_never_copied_into_the_outputs() {
    let fx = Fx::new("hostile", GATES);
    // A path that is not a workflow file, a run id that is not a number: nothing is reported, nothing echoed.
    for (key, bad) in [
        ("RUN_PATH", ".github/workflows/../../etc/x;y.yml"),
        ("RUN_ID", "1; echo pwned"),
    ] {
        let mut run = fuzz_run("failure");
        run.retain(|(k, _)| *k != key);
        run.push((key, bad));
        let out = fx.run(&run);
        assert_eq!(out["gate"], "", "{bad}");
        assert!(out.values().all(|v| !v.contains("pwned")), "{out:?}");
    }
    // A conclusion outside the list is not reported either.
    assert_eq!(fx.run(&fuzz_run("failure\nstate=passing"))["gate"], "");
}

// ---- the workflow's hard limits ----------------------------------------------------------------------

fn workflow() -> String {
    std::fs::read_to_string(root().join(".github/workflows/ci-health-runs.yml"))
        .expect("read ci-health-runs.yml")
}

/// The workflow without comment lines.
fn code() -> String {
    workflow()
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_workflow_holds_no_permissions_of_its_own_and_only_calls_of_the_sink_write() {
    let t = code();
    assert!(
        t.contains("\npermissions: {}\n"),
        "workflow-level permissions must be empty"
    );
    // Three jobs call the sink (a run's report and the reporter's own failure and recovery); each holds
    // `issues: write` and `contents: read` and nothing more. `decide` never writes.
    let mut jobs: Vec<String> = Vec::new();
    for line in t.lines() {
        let top =
            line.starts_with("  ") && !line.starts_with("   ") && line.trim_end().ends_with(':');
        if top {
            jobs.push(String::new());
        }
        if let Some(j) = jobs.last_mut() {
            j.push_str(line);
            j.push('\n');
        }
    }
    let writers: Vec<&String> = jobs.iter().filter(|j| j.contains(": write")).collect();
    assert_eq!(writers.len(), 3, "{writers:?}");
    for w in &writers {
        assert!(w.contains("uses: ./.github/workflows/ci-health.yml"), "{w}");
        assert_eq!(w.matches(": write").count(), 1, "{w}");
        assert!(w.contains("contents: read"), "{w}");
        assert!(
            !w.contains("pull-requests") && !w.contains("actions:"),
            "{w}"
        );
    }
    let decide = t
        .split("\n  decide:\n")
        .nth(1)
        .unwrap()
        .split("\n  report:\n")
        .next()
        .unwrap();
    assert!(
        !decide.contains(": write"),
        "decide must not write:\n{decide}"
    );
}

#[test]
fn the_reporter_reports_its_own_failure_and_recovery_with_its_own_tag() {
    let t = code();
    let failure = t
        .split("\n  report-self-failure:\n")
        .nth(1)
        .expect("a self-failure job");
    let failure = failure
        .split("\n  report-self-recovered:\n")
        .next()
        .unwrap();
    assert!(
        failure.contains("needs: decide") && failure.contains("failure()"),
        "{failure}"
    );
    assert!(failure.contains("gate: ci-health-runs") && failure.contains("state: failing"));
    assert!(failure.contains("<!-- ci-health-runs: reporter failed -->"));
    let recovered = t
        .split("\n  report-self-recovered:\n")
        .nth(1)
        .expect("a self-recovered job");
    assert!(
        recovered.contains("needs.decide.outputs.self_clear == 'true'"),
        "{recovered}"
    );
    assert!(recovered.contains("state: passing"));
    // Nothing in either job reads the triggering run's event.
    assert!(!failure.contains("workflow_run") && !recovered.contains("workflow_run"));
}

#[test]
fn only_the_reporters_own_failure_is_cleared_by_a_clean_run() {
    let fx = Fx::new("self-clear", GATES);
    let own = format!(
        "{}\n**`ci-health-runs` is failing**\n\ndecide failed <!-- ci-health-runs: reporter failed -->",
        marker("ci-health-runs", "failing")
    );
    fx.issue(&[(BOT, &own)]);
    assert_eq!(fx.run(&fuzz_run("cancelled"))["self_clear"], "true");
    // A failure raised before the tag moved into an HTML comment (its note opened with the visible tag)
    // still clears: exactly the case of a reporter failure that is open when this merges.
    let earlier = format!(
        "{}\n**`ci-health-runs` is failing**\n\nReporter failed (ci-health-runs): decide failed",
        marker("ci-health-runs", "failing")
    );
    fx.issue(&[(BOT, &earlier)]);
    assert_eq!(fx.run(&fuzz_run("cancelled"))["self_clear"], "true");
    // Another reporter's failure of that gate, or a forged marker, is not cleared.
    let other = format!("{}\nthe job failed", marker("ci-health-runs", "failing"));
    fx.issue(&[(BOT, &other)]);
    assert_eq!(fx.run(&fuzz_run("cancelled"))["self_clear"], "");
    fx.issue(&[("mallory", &own)]);
    assert_eq!(fx.run(&fuzz_run("cancelled"))["self_clear"], "");
}

#[test]
fn nothing_of_the_triggering_run_is_ever_checked_out() {
    let t = code();
    for step in t.split("uses: actions/checkout@").skip(1) {
        let with = step.split("\n      - ").next().unwrap();
        assert!(
            with.contains("ref: ${{ github.event.repository.default_branch }}"),
            "a checkout must be of the default branch:\n{with}"
        );
        assert!(with.contains("persist-credentials: false"), "{with}");
        assert!(!with.contains("workflow_run"), "{with}");
    }
    for forbidden in [
        "head_sha",
        "pull_request.head",
        "workflow_run.head_commit",
        "workflow_run.pull_requests",
    ] {
        assert!(!t.contains(forbidden), "{forbidden} must not appear");
    }
}

#[test]
fn event_values_reach_the_script_through_env_only() {
    let t = code();
    // Inside `run:` blocks no `${{ }}` of the event may appear; the only uses are env values and `if:`.
    let mut in_run = false;
    let mut run_indent = 0;
    for line in t.lines() {
        let indent = line.len() - line.trim_start().len();
        if in_run && !line.trim().is_empty() && indent <= run_indent {
            in_run = false;
        }
        if in_run {
            assert!(
                !line.contains("${{"),
                "an expression inside a `run:` block: {line}"
            );
        }
        if line.trim_start().starts_with("run:") {
            // A one-line `run: ...` is the block itself; `run: |` opens a multi-line one.
            assert!(!line.contains("${{"), "an expression in {line}");
            in_run = line.trim_end().ends_with('|');
            run_indent = indent;
        }
    }
    for line in t
        .lines()
        .filter(|l| l.contains("github.event.workflow_run"))
    {
        let l = line.trim_start();
        let ok = l.starts_with("if:") || l.chars().next().is_some_and(|c| c.is_ascii_uppercase());
        assert!(ok, "a workflow_run value outside `if:` and `env:`: {line}");
    }
}

#[test]
fn it_acts_only_on_this_repositorys_main() {
    let t = code();
    let decide_if = t
        .lines()
        .find(|l| {
            l.trim_start()
                .starts_with("if: github.event.workflow_run.head_repository.full_name")
        })
        .expect("the decide job's condition");
    for need in [
        "head_repository.full_name == github.repository",
        "head_branch == 'main'",
        "workflow_run.event == 'schedule'",
        "workflow_run.event == 'workflow_dispatch'",
    ] {
        assert!(decide_if.contains(need), "{need} missing: {decide_if}");
    }
}

#[test]
fn the_trigger_list_is_exactly_the_periodic_single_gate_workflows() {
    // A new periodic workflow with a gate but not in the list would go unwatched.
    let gates = xtask::gates::load(&root()).expect("gates.toml");
    let mut expected: Vec<String> = Vec::new();
    for (id, g) in &gates {
        // A gate that a job of the workflow reports itself is not the run's gate.
        let same = gates
            .values()
            .filter(|o| o.workflow == g.workflow && !o.self_reported)
            .count();
        let _ = id;
        if same == 1
            && !g.self_reported
            && matches!(g.cadence.as_str(), "daily" | "weekly")
            && g.alerts == "ci-health"
        {
            let text = std::fs::read_to_string(root().join(&g.workflow)).unwrap();
            let name = text
                .lines()
                .find_map(|l| l.strip_prefix("name:"))
                .expect("a workflow name")
                .trim()
                .trim_matches('"')
                .to_string();
            expected.push(name);
        }
    }
    expected.sort();
    let t = workflow();
    let list = t
        .split("workflows:\n")
        .nth(1)
        .unwrap()
        .split("    types:")
        .next()
        .unwrap();
    let mut got: Vec<String> = list
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- "))
        .map(|n| n.trim_matches('"').to_string())
        .collect();
    got.sort();
    assert_eq!(got, expected);
    assert!(got.len() >= 8, "{got:?}");
}
