//! S0.3 (#4881): `scripts/ci/due-check.py` is the dead-man's switch of D9/D10. A stub `gh` serves
//! canned API answers (one JSON file per URL); the script reads a fixture `gates.toml` and workflow
//! files from a temp root. Also checks the shape of `due.yml` against the workflow as written.
#![cfg(unix)]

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

const NOW: &str = "2026-12-02T12:00:00Z";
const REPO: &str = "o/r";

struct Fx {
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fx {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("bynk-due-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".github/workflows")).unwrap();
        let gh = dir.join("gh");
        std::fs::write(
            &gh,
            "#!/bin/sh\nshift\n# A POST (`-X POST url -f ...`) is logged and answered with {}.\nfor a in \"$@\"; do [ \"$a\" = -X ] && { printf '%s\\n' \"$*\" >> \"$STUB_DIR/posts.log\"; if [ -f \"$STUB_DIR/post.fail\" ] && printf '%s' \"$*\" | grep -q \"$(cat \"$STUB_DIR/post.fail\")\"; then echo 'HTTP 422: Workflow does not have workflow_dispatch trigger' >&2; exit 1; fi; echo '{}'; exit 0; }; done\nf=\"$STUB_DIR/$(printf %s \"$1\" | tr -c 'A-Za-z0-9' _).json\"\n[ -f \"$f.fail1\" ] && { rm \"$f.fail1\"; echo 'unexpected end of JSON input' >&2; exit 1; }\n[ -f \"$f\" ] || { echo \"stub gh: no answer for $1\" >&2; exit 1; }\ncat \"$f\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fx = Fx { dir };
        // No CI-health issue yet unless a test makes one.
        fx.put(
            &format!("repos/{REPO}/issues?labels=ci-health&state=open&sort=created&direction=asc&per_page=30"),
            "[]",
        );
        fx
    }

    fn put(&self, url: &str, json: &str) {
        std::fs::write(self.dir.join(format!("{}.json", slug(url))), json).unwrap();
    }

    fn gates(&self, toml: &str) {
        std::fs::write(self.dir.join(".github/gates.toml"), toml).unwrap();
    }

    fn workflow(&self, name: &str, scheduled: bool) {
        let on = if scheduled {
            "on:\n  schedule:\n    - cron: \"0 7 * * *\"\n  workflow_dispatch:\n"
        } else {
            "on:\n  push:\n"
        };
        std::fs::write(
            self.dir.join(format!(".github/workflows/{name}")),
            format!("name: x\n{on}jobs:\n  j:\n    runs-on: x\n"),
        )
        .unwrap();
    }

    /// The workflow `file` was registered at `created`.
    fn registered(&self, file: &str, created: &str) {
        self.put(
            &format!("repos/{REPO}/actions/workflows/{file}"),
            &format!(r#"{{"created_at":"{created}"}}"#),
        );
    }

    /// The last completed scheduled run of `file`, `updated` (or none when `None`).
    /// With no run, the workflow is old (registered long ago) unless a test says otherwise.
    fn last_run(&self, file: &str, updated: Option<&str>) {
        if updated.is_none() {
            self.registered(file, "2026-01-01T00:00:00Z");
        }
        let body = match updated {
            Some(t) => format!(
                r#"{{"workflow_runs":[{{"created_at":"{t}","updated_at":"2026-12-02T11:59:00Z","html_url":"https://x/run/{file}"}}]}}"#
            ),
            None => r#"{"workflow_runs":[]}"#.to_string(),
        };
        self.put(
            &format!("repos/{REPO}/actions/workflows/{file}/runs?event=schedule&status=completed&per_page=1"),
            &body,
        );
    }

    /// The CI-health issue with the given (author, body) comments. An older open pull request
    /// carrying the label comes first in the list, as the issues endpoint lists them too.
    fn issue(&self, comments: &[(&str, &str)]) {
        self.put(
            &format!("repos/{REPO}/issues?labels=ci-health&state=open&sort=created&direction=asc&per_page=30"),
            r#"[{"number":3,"pull_request":{}},{"number":9}]"#,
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
        // Served as two pages, as `gh api --paginate --slurp` does, to prove they are flattened.
        let (first, rest) = list.split_at(list.len().min(1));
        self.put(
            &format!("repos/{REPO}/issues/9/comments?per_page=100"),
            &format!("[[{}],[{}]]", first.join(","), rest.join(",")),
        );
    }

    fn run(&self) -> serde_json::Value {
        let out = Command::new("python3")
            .arg("-I")
            .arg(root().join("scripts/ci/due-check.py"))
            .env("GH", self.dir.join("gh"))
            .env("STUB_DIR", &self.dir)
            .env("GH_REPO", REPO)
            .env("NOW", NOW)
            .env("DUE_ROOT", &self.dir)
            .env("DUE_RETRY_SLEEP", "0")
            .output()
            .expect("run due-check.py");
        assert!(
            out.status.success(),
            "script failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("script prints JSON")
    }
}

fn gate(id: &str, workflow: &str, cadence: &str) -> String {
    format!(
        "[gate.\"{id}\"]\nowner = \"a\"\ncadence = \"{cadence}\"\nblocking = false\nalerts = \"ci-health\"\nworkflow = \".github/workflows/{workflow}\"\njobs = [\"j\"]\n\n"
    )
}

fn names(v: &serde_json::Value, key: &str) -> Vec<String> {
    v[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["gate"].as_str().unwrap().to_string())
        .collect()
}

fn marker(gate: &str, state: &str) -> String {
    format!("<!-- ci-health gate={gate} state={state} -->")
}

const BOT: &str = "github-actions[bot]";

#[test]
fn a_scheduled_workflow_with_no_run_is_overdue_on_the_first_look() {
    let fx = Fx::new("none");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", None);
    let r = fx.run();
    assert_eq!(names(&r, "overdue"), ["sweep"]);
    assert!(
        r["overdue"][0]["note"]
            .as_str()
            .unwrap()
            .contains("Quiet scheduler (due.yml): no scheduled run found")
    );
    assert!(names(&r, "recovered").is_empty());
}

#[test]
fn the_limit_is_twice_the_cadence() {
    // Daily: 48 h. NOW is 12:00 on 2 December.
    let fx = Fx::new("limit");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", Some("2026-11-30T13:00:00Z")); // 47 h ago
    assert!(names(&fx.run(), "overdue").is_empty());
    fx.last_run("sweep.yml", Some("2026-11-30T11:00:00Z")); // 49 h ago
    assert_eq!(names(&fx.run(), "overdue"), ["sweep"]);
    // Weekly: 14 days.
    let fx = Fx::new("weekly");
    fx.gates(&gate("score", "score.yml", "weekly"));
    fx.workflow("score.yml", true);
    fx.last_run("score.yml", Some("2026-11-19T00:00:00Z")); // 13.5 days
    assert!(names(&fx.run(), "overdue").is_empty());
    fx.last_run("score.yml", Some("2026-11-17T00:00:00Z")); // 15.5 days
    assert_eq!(names(&fx.run(), "overdue"), ["score"]);
}

#[test]
fn gates_without_a_cron_or_a_periodic_cadence_are_not_watched() {
    let fx = Fx::new("skip");
    fx.gates(&format!(
        "{}{}{}",
        gate("evented", "evented.yml", "daily"),
        gate("merge", "merge.yml", "per-merge"),
        gate("dispatch", "dispatch.yml", "on-dispatch")
    ));
    fx.workflow("evented.yml", false); // daily cadence but no schedule trigger left
    fx.workflow("merge.yml", true);
    fx.workflow("dispatch.yml", true);
    // No run is served for any of them: the script must not even ask.
    let r = fx.run();
    assert!(names(&r, "overdue").is_empty() && names(&r, "recovered").is_empty());
}

#[test]
fn a_gate_already_reported_quiet_is_not_reported_again() {
    let fx = Fx::new("idem");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", None);
    let body = format!(
        "{}\n**`sweep` is failing**\n\nQuiet scheduler (due.yml): no scheduled run found",
        marker("sweep", "failing")
    );
    fx.issue(&[(BOT, &body)]);
    assert!(names(&fx.run(), "overdue").is_empty());
}

#[test]
fn a_quiet_gate_that_runs_again_is_reported_recovered() {
    let fx = Fx::new("recover");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", Some("2026-12-02T06:00:00Z"));
    let body = format!(
        "{}\n**`sweep` is failing**\n\nQuiet scheduler (due.yml): no scheduled run found",
        marker("sweep", "failing")
    );
    fx.issue(&[(BOT, &body)]);
    let r = fx.run();
    assert_eq!(names(&r, "recovered"), ["sweep"]);
    assert!(names(&r, "overdue").is_empty());
}

#[test]
fn a_failure_the_gate_reported_itself_is_never_cleared() {
    // The sweep's own job failed (no quiet tag), though its schedule is running.
    let fx = Fx::new("own-failure");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", Some("2026-12-02T06:00:00Z"));
    let body = format!(
        "{}\n**`sweep` is failing**\n\nthe job failed",
        marker("sweep", "failing")
    );
    fx.issue(&[(BOT, &body)]);
    let r = fx.run();
    assert!(names(&r, "recovered").is_empty() && names(&r, "overdue").is_empty());
}

#[test]
fn a_comment_by_anyone_else_is_ignored() {
    let fx = Fx::new("author");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", None);
    // A forged "already reported" marker from a user does not silence the alert.
    let body = format!("{}\nQuiet scheduler (due.yml)", marker("sweep", "failing"));
    fx.issue(&[("mallory", &body)]);
    assert_eq!(names(&fx.run(), "overdue"), ["sweep"]);
}

#[test]
fn a_lookup_error_fails_the_script_rather_than_reading_as_nothing_overdue() {
    let fx = Fx::new("error");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    // No answer for the runs lookup: the stub exits 1.
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .env("GH", fx.dir.join("gh"))
        .env("STUB_DIR", &fx.dir)
        .env("GH_REPO", REPO)
        .env("NOW", NOW)
        .env("DUE_ROOT", &fx.dir)
        .env("DUE_RETRY_SLEEP", "0")
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn a_workflow_registered_a_minute_ago_is_not_overdue_before_its_cron_has_fired() {
    let fx = Fx::new("new-workflow");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", None);
    fx.registered("sweep.yml", "2026-12-02T11:59:00Z");
    assert!(names(&fx.run(), "overdue").is_empty());
    // Registered longer ago than the limit, still with no run: caught.
    fx.registered("sweep.yml", "2026-11-28T00:00:00Z");
    let r = fx.run();
    assert_eq!(names(&r, "overdue"), ["sweep"]);
    assert!(
        r["overdue"][0]["note"]
            .as_str()
            .unwrap()
            .contains("since the workflow was registered")
    );
}

#[test]
fn one_api_hiccup_is_retried_and_does_not_fail_the_scan() {
    let fx = Fx::new("hiccup");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", Some("2026-12-02T06:00:00Z"));
    // The runs lookup fails once (the stub removes the marker as it fails).
    let url = format!(
        "repos/{REPO}/actions/workflows/sweep.yml/runs?event=schedule&status=completed&per_page=1"
    );
    std::fs::write(fx.dir.join(format!("{}.json.fail1", slug(&url))), "").unwrap();
    let r = fx.run();
    assert!(names(&r, "overdue").is_empty());
}

#[test]
fn the_age_is_when_the_scheduler_started_the_run_not_when_it_was_last_touched() {
    // `updated_at` is fresh (a manual re-run) but the scheduled run itself is old.
    let fx = Fx::new("created");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", Some("2026-11-20T00:00:00Z"));
    assert_eq!(names(&fx.run(), "overdue"), ["sweep"]);
}

#[test]
fn a_comment_past_the_first_page_and_an_older_pull_request_do_not_hide_a_report() {
    let fx = Fx::new("pages");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", None);
    let other = format!("{}\n**`fuzz` is failing**", marker("fuzz", "failing"));
    let mine = format!(
        "{}\n**`sweep` is failing**\n\nQuiet scheduler (due.yml): no scheduled run found",
        marker("sweep", "failing")
    );
    // The sweep report is on the second page; a labelled pull request (#3) is listed first.
    fx.issue(&[(BOT, &other), (BOT, &mine)]);
    assert!(
        names(&fx.run(), "overdue").is_empty(),
        "already reported: not reported again"
    );
}

#[test]
fn a_scan_that_works_again_clears_its_own_failure_report() {
    let fx = Fx::new("scan-recover");
    fx.gates(&gate("sweep", "sweep.yml", "daily"));
    fx.workflow("sweep.yml", true);
    fx.last_run("sweep.yml", Some("2026-12-02T06:00:00Z"));
    let body = format!(
        "{}\n**`due` is failing**\n\nScan failed (due.yml): the scan did not complete",
        marker("due", "failing")
    );
    fx.issue(&[(BOT, &body)]);
    assert_eq!(names(&fx.run(), "recovered"), ["due"]);
}

#[test]
fn every_watched_gate_is_a_daily_or_weekly_gate_whose_workflow_has_a_cron() {
    // The real repository: a regex that missed a schedule would silently stop watching its gate.
    let gates = xtask::gates::load(&root()).expect("gates.toml");
    let mut expected: Vec<String> = gates
        .iter()
        .filter(|(_, g)| {
            matches!(g.cadence.as_str(), "daily" | "weekly") && g.alerts == "ci-health"
        })
        .filter(|(_, g)| {
            std::fs::read_to_string(root().join(&g.workflow))
                .unwrap()
                .contains("cron:")
        })
        .map(|(id, _)| id.clone())
        .collect();
    expected.sort();
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .arg("--watched")
        .env("DUE_ROOT", root())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut got: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
    got.sort();
    assert_eq!(got, expected);
    assert!(
        got.len() >= 5,
        "the repository has scheduled gates: {got:?}"
    );
}

/// S3.4 (#4897): CodeQL and Scorecard run on a schedule only, so a paused schedule is the one way they
/// go quiet. They must be among the watched gates, or nothing would say so.
#[test]
fn the_scans_are_watched_so_a_paused_one_alerts() {
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .arg("--watched")
        .env("DUE_ROOT", root())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let got: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
    for scan in ["codeql", "codeql-emitted", "scorecard"] {
        assert!(
            got.iter().any(|g| g == scan),
            "{scan} must be watched by due.yml: {got:?}"
        );
    }
}

/// due.yml without its comment lines, so a note about `ci.yml` is not read as a dependency.
fn due_yml() -> String {
    let text =
        std::fs::read_to_string(root().join(".github/workflows/due.yml")).expect("read due.yml");
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn due_yml_has_its_own_triggers_a_non_cancelling_group_and_no_dependency_on_the_suite() {
    let t = due_yml();
    assert!(t.contains("\n  push:\n    branches: [main]"), "{t}");
    assert!(t.contains("\n  pull_request:"), "{t}");
    // Never cancels, and a pull request run cannot share a group with `main`'s runs: a newer pending
    // run replaces an older one in the same group, so PR traffic would cancel main's scans.
    assert!(
        t.contains(
            "group: due-${{ github.event_name == 'pull_request' && github.ref || 'main' }}\n  cancel-in-progress: false"
        ),
        "{t}"
    );
    assert!(
        !t.contains("workflow_run"),
        "due.yml must not be triggered by the suite"
    );
    assert!(!t.contains("ci.yml"), "due.yml must not depend on ci.yml");
    assert!(
        !t.contains("schedule:"),
        "due.yml must not itself rest on a cron"
    );
    // Nothing moves off cron; the dispatch job (S3.2) is checked on its own below.
    assert!(!t.contains("workflow_dispatch:\n    inputs"), "{t}");
}

#[test]
fn due_yml_permissions_are_least_privilege() {
    let t = due_yml();
    assert!(t.contains("\npermissions: {}\n"), "no workflow-level grant");
    let writes: Vec<&str> = t
        .lines()
        .filter(|l| l.trim().ends_with(": write") || l.contains(": write #"))
        .collect();
    // `issues: write` only on the seven jobs that call the sink, which needs it, plus the sweep job (S3.3),
    // which opens or comments on the "CI runs missing" issue; and `actions: write` on the dispatch job
    // alone (checked below), never on the sweep, which only reports.
    let issues = writes
        .iter()
        .filter(|l| l.trim() == "issues: write")
        .count();
    let actions = writes
        .iter()
        .filter(|l| l.trim().starts_with("actions: write"))
        .count();
    assert_eq!((issues, actions, writes.len()), (8, 1, 9), "{writes:?}");
}

#[test]
fn due_yml_skips_the_reports_on_a_fork_pull_request() {
    let t = due_yml();
    assert_eq!(
        t.matches("github.event.pull_request.head.repo.full_name == github.repository")
            .count(),
        3,
        "all report jobs must skip a fork's pull_request run, whose token is read-only"
    );
}

#[test]
fn due_yml_scans_the_default_branch_and_reports_its_own_failure() {
    let t = due_yml();
    assert!(
        t.contains("ref: ${{ github.event.repository.default_branch }}\n          path: watched"),
        "a pull request event is only a heartbeat: watch what is on the default branch"
    );
    // The script comes from this run's own checkout (it need not exist on main yet) and reads the
    // watched tree.
    assert!(
        t.contains("DUE_ROOT: watched") && t.contains("run: python3 -I scripts/ci/due-check.py"),
        "{t}"
    );
    assert!(t.contains("report-scan-failure:"), "{t}");
    assert!(t.contains("needs.scan.result == 'failure'"), "{t}");
    assert!(t.contains("gate: due\n      state: failing"), "{t}");
}

/// A fixture root with `.github/due.toml` listing `workflows`, each with a gate of the given cadence.
fn dispatch_fixture(tag: &str, workflows: &[(&str, &str)]) -> Fx {
    let fx = Fx::new(tag);
    let list: Vec<String> = workflows.iter().map(|(w, _)| format!("\"{w}\"")).collect();
    std::fs::write(
        fx.dir.join(".github/due.toml"),
        format!("[dispatch]\nworkflows = [{}]\n", list.join(", ")),
    )
    .unwrap();
    let gates: String = workflows
        .iter()
        .map(|(w, cadence)| gate(w.trim_end_matches(".yml"), w, cadence))
        .collect();
    fx.gates(&gates);
    fx
}

/// The latest run of `wf` (any trigger and state) created at `created`, or none.
fn latest_run(fx: &Fx, wf: &str, created: Option<&str>) {
    let body = match created {
        Some(t) => {
            format!(r#"{{"workflow_runs":[{{"created_at":"{t}","status":"in_progress"}}]}}"#)
        }
        None => r#"{"workflow_runs":[]}"#.to_string(),
    };
    fx.put(
        &format!("repos/{REPO}/actions/workflows/{wf}/runs?branch=main&per_page=1"),
        &body,
    );
}

fn due_mode(fx: &Fx, mode: &str) -> serde_json::Value {
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .arg(mode)
        .env("GH", fx.dir.join("gh"))
        .env("STUB_DIR", &fx.dir)
        .env("GH_REPO", REPO)
        .env("NOW", NOW)
        .env("DUE_ROOT", &fx.dir)
        .env("DUE_RETRY_SLEEP", "0")
        .output()
        .expect("run due-check.py");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("script prints JSON")
}

fn posts(fx: &Fx) -> String {
    std::fs::read_to_string(fx.dir.join("posts.log")).unwrap_or_default()
}

#[test]
fn a_workflow_whose_last_run_is_older_than_its_window_is_started_with_via_due() {
    let fx = dispatch_fixture(
        "dispatch",
        &[("fuzz.yml", "daily"), ("trends.yml", "weekly")],
    );
    latest_run(&fx, "fuzz.yml", Some("2026-12-01T06:00:00Z")); // 30 h ago: due
    latest_run(&fx, "trends.yml", Some("2026-11-30T12:00:00Z")); // 2 days ago: inside 7 days
    let r = due_mode(&fx, "--dispatch");
    let started: Vec<&str> = r["dispatched"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["workflow"].as_str().unwrap())
        .collect();
    assert_eq!(started, ["fuzz.yml"]);
    let p = posts(&fx);
    assert!(
        p.contains("repos/o/r/actions/workflows/fuzz.yml/dispatches"),
        "{p}"
    );
    assert!(
        p.contains("inputs[via]=due") && p.contains("ref=main"),
        "{p}"
    );
    assert!(
        !p.contains("trends.yml"),
        "a weekly workflow inside its window is not started:\n{p}"
    );
}

#[test]
fn a_run_in_any_state_counts_so_a_workflow_is_started_at_most_once_per_window() {
    // The cron (or an earlier due.yml run) is still in progress: it is the window's run.
    let fx = dispatch_fixture("once", &[("fuzz.yml", "daily")]);
    latest_run(&fx, "fuzz.yml", Some("2026-12-02T11:00:00Z"));
    let r = due_mode(&fx, "--dispatch");
    assert!(r["dispatched"].as_array().unwrap().is_empty());
    assert_eq!(posts(&fx), "");
}

#[test]
fn a_listed_workflow_with_no_run_yet_is_started() {
    let fx = dispatch_fixture("norun", &[("audit.yml", "daily")]);
    latest_run(&fx, "audit.yml", None);
    let r = due_mode(&fx, "--dispatch");
    assert_eq!(r["dispatched"][0]["workflow"], "audit.yml");
    assert_eq!(r["dispatched"][0]["reason"], "no run yet");
}

#[test]
fn a_listed_workflow_without_a_periodic_gate_is_an_error() {
    let fx = dispatch_fixture("nogate", &[("fuzz.yml", "per-merge")]);
    latest_run(&fx, "fuzz.yml", None);
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .arg("--dispatch")
        .env("GH", fx.dir.join("gh"))
        .env("STUB_DIR", &fx.dir)
        .env("GH_REPO", REPO)
        .env("NOW", NOW)
        .env("DUE_ROOT", &fx.dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no daily or weekly gate"));
    assert_eq!(
        posts(&fx),
        "",
        "nothing is started on a configuration error"
    );
}

#[test]
fn the_triggers_of_recent_runs_are_told_apart() {
    let fx = dispatch_fixture("compare", &[("fuzz.yml", "daily")]);
    fx.put(
        &format!("repos/{REPO}/actions/workflows/fuzz.yml/runs?branch=main&per_page=100"),
        r#"{"workflow_runs":[
            {"created_at":"2026-12-02T06:00:00Z","event":"workflow_dispatch","display_title":"fuzz (due.yml)","conclusion":"success"},
            {"created_at":"2026-12-02T03:14:00Z","event":"schedule","display_title":"fuzz","conclusion":"success"},
            {"created_at":"2026-12-01T09:00:00Z","event":"workflow_dispatch","display_title":"fuzz","conclusion":"failure"}]}"#,
    );
    let r = due_mode(&fx, "--compare");
    let triggers: Vec<&str> = r["runs"]["fuzz.yml"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["trigger"].as_str().unwrap())
        .collect();
    assert_eq!(triggers, ["due", "cron", "manual"]);
}

#[test]
fn every_dispatched_workflow_can_be_started_with_via_and_has_a_periodic_gate() {
    // The real repository: a listed workflow that cannot take `via=due`, or has no cadence, would break the dispatch.
    let text = std::fs::read_to_string(root().join(".github/due.toml")).expect("due.toml");
    let doc: toml::Table = text.parse().expect("due.toml parses");
    let listed: Vec<String> = doc["dispatch"]["workflows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(listed.len() >= 4, "{listed:?}");
    let gates = xtask::gates::load(&root()).expect("gates.toml");
    for wf in &listed {
        let y = std::fs::read_to_string(root().join(".github/workflows").join(wf))
            .unwrap_or_else(|e| panic!("{wf}: {e}"));
        assert!(
            y.contains("workflow_dispatch:"),
            "{wf} has no workflow_dispatch trigger"
        );
        assert!(y.contains("      via:\n"), "{wf} has no `via` input");
        assert!(
            y.contains("run-name:") && y.contains("inputs.via == 'due'"),
            "{wf} does not echo `via` into its run name"
        );
        assert!(
            gates
                .values()
                .any(|g| g.workflow.ends_with(wf)
                    && matches!(g.cadence.as_str(), "daily" | "weekly")),
            "{wf} has no daily or weekly gate"
        );
    }
}

#[test]
fn only_the_dispatch_job_holds_actions_write_and_a_pull_request_cannot_reach_it() {
    let t = due_yml();
    let grants = t
        .lines()
        .filter(|l| l.trim().starts_with("actions: write"))
        .count();
    assert_eq!(
        grants, 1,
        "`actions: write` belongs to the dispatch job alone"
    );
    let job = t.split("\n  dispatch:\n").nth(1).expect("a dispatch job");
    assert!(
        job.contains("if: github.event_name == 'push' || (github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main')"),
        "the dispatch job must run only for a push to main or a manual start on main:\n{job}"
    );
    assert!(
        !job.contains("pull_request"),
        "a pull request must not reach the dispatch job"
    );
}

#[test]
fn one_workflow_failing_to_start_does_not_stop_the_others_and_fails_the_job() {
    let fx = dispatch_fixture("partial", &[("fuzz.yml", "daily"), ("audit.yml", "daily")]);
    // `audit.yml` is not registered yet: its lookup has no answer (the stub fails it).
    latest_run(&fx, "fuzz.yml", Some("2026-11-20T00:00:00Z"));
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .arg("--dispatch")
        .env("GH", fx.dir.join("gh"))
        .env("STUB_DIR", &fx.dir)
        .env("GH_REPO", REPO)
        .env("NOW", NOW)
        .env("DUE_ROOT", &fx.dir)
        .env("DUE_RETRY_SLEEP", "0")
        .output()
        .unwrap();
    assert!(!out.status.success(), "a failed start must fail the job");
    assert!(
        posts(&fx).contains("fuzz.yml/dispatches"),
        "the other workflow was still started"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("audit.yml"));
}

#[test]
fn a_compare_of_a_workflow_not_registered_yet_still_prints() {
    let fx = dispatch_fixture("compare-new", &[("audit.yml", "daily")]);
    let r = due_mode(&fx, "--compare");
    assert_eq!(r["runs"]["audit.yml"], serde_json::json!([]));
}

#[test]
fn a_rejected_start_does_not_stop_the_others_and_fails_the_job() {
    let fx = dispatch_fixture(
        "post-fails",
        &[("audit.yml", "daily"), ("fuzz.yml", "daily")],
    );
    latest_run(&fx, "audit.yml", Some("2026-11-20T00:00:00Z"));
    latest_run(&fx, "fuzz.yml", Some("2026-11-20T00:00:00Z"));
    // The `dispatches` call for audit.yml is refused (a 422, say, for an undeclared input).
    std::fs::write(fx.dir.join("post.fail"), "audit.yml/dispatches").unwrap();
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .arg("--dispatch")
        .env("GH", fx.dir.join("gh"))
        .env("STUB_DIR", &fx.dir)
        .env("GH_REPO", REPO)
        .env("NOW", NOW)
        .env("DUE_ROOT", &fx.dir)
        .env("DUE_RETRY_SLEEP", "0")
        .output()
        .unwrap();
    assert!(!out.status.success(), "a rejected start must fail the job");
    let p = posts(&fx);
    assert!(
        p.contains("fuzz.yml/dispatches"),
        "the other workflow was still started:\n{p}"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("audit.yml") && err.contains("422"), "{err}");
}

#[test]
fn a_feature_branch_run_does_not_count_toward_the_window() {
    // The lookup is for runs on `main` only: a fixture served only for that URL proves it.
    let fx = dispatch_fixture("branch", &[("fuzz.yml", "daily")]);
    latest_run(&fx, "fuzz.yml", Some("2026-11-20T00:00:00Z"));
    // A feature-branch run an hour ago would be served at the unfiltered URL; it must not be asked for.
    fx.put(
        &format!("repos/{REPO}/actions/workflows/fuzz.yml/runs?per_page=1"),
        r#"{"workflow_runs":[{"created_at":"2026-12-02T11:00:00Z"}]}"#,
    );
    let r = due_mode(&fx, "--dispatch");
    assert_eq!(r["dispatched"][0]["workflow"], "fuzz.yml");
}

#[test]
fn a_dispatch_that_works_again_clears_its_own_failure_report() {
    let fx = dispatch_fixture("dispatch-recover", &[("fuzz.yml", "daily")]);
    latest_run(&fx, "fuzz.yml", Some("2026-12-02T06:00:00Z")); // inside the window: nothing to start
    let body = format!(
        "{}\n**`due` is failing**\n\nDispatch failed (due.yml): starting did not complete",
        marker("due", "failing")
    );
    fx.issue(&[(BOT, &body)]);
    let r = due_mode(&fx, "--dispatch");
    assert_eq!(names(&r, "recovered"), ["due"]);
    // A scan failure report is not the dispatch's to clear.
    let fx = dispatch_fixture("dispatch-recover-scan", &[("fuzz.yml", "daily")]);
    latest_run(&fx, "fuzz.yml", Some("2026-12-02T06:00:00Z"));
    let body = format!(
        "{}\n**`due` is failing**\n\nScan failed (due.yml): the scan did not complete",
        marker("due", "failing")
    );
    fx.issue(&[(BOT, &body)]);
    assert!(names(&due_mode(&fx, "--dispatch"), "recovered").is_empty());
}

#[test]
fn the_dispatch_failure_is_reported_and_its_compare_step_survives_a_failed_start() {
    let t = due_yml();
    assert!(
        t.contains("report-dispatch-failure:") && t.contains("report-dispatch-recovered:"),
        "{t}"
    );
    assert!(t.contains("needs.dispatch.result == 'failure'"), "{t}");
    let job = t.split("\n  dispatch:\n").nth(1).unwrap();
    assert!(
        job.contains("if: ${{ !cancelled() }}"),
        "the compare step must run after a failed start:\n{job}"
    );
}

/// S0.5 follow-up (#4907): the weekly FLAKY digest is started by `due.yml` and nothing else starts it on a
/// clock. Pin the wiring and the least-privilege shape the digest was reviewed with.
#[test]
fn the_flaky_digest_is_started_weekly_by_due_with_least_privilege() {
    let due: toml::Table = std::fs::read_to_string(root().join(".github/due.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let listed: Vec<&str> = due["dispatch"]["workflows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        listed.contains(&"ci-flaky.yml"),
        "due.toml must start ci-flaky.yml: {listed:?}"
    );

    // A weekly gate: the window due.yml starts it by is the gate's cadence (7 days).
    let gates = xtask::gates::load(&root()).expect("gates.toml");
    let gate = gates.get("ci-flaky").expect("the ci-flaky gate");
    assert_eq!(gate.cadence, "weekly");
    assert_eq!(gate.alerts, "ci-health");
    assert!(!gate.blocking);

    let y = std::fs::read_to_string(root().join(".github/workflows/ci-flaky.yml")).unwrap();
    // Started with only `via`, so the other inputs' defaults are the weekly digest: 7 days, 3 retries.
    let dispatch = y
        .split("  workflow_dispatch:\n")
        .nth(1)
        .and_then(|s| s.split("  workflow_call:\n").next())
        .expect("a workflow_dispatch block");
    for (input, default) in [("days", "7"), ("max_retries", "3")] {
        let block = dispatch
            .split(&format!("      {input}:\n"))
            .nth(1)
            .unwrap_or_else(|| panic!("input {input}"));
        assert!(
            block.contains(&format!("default: \"{default}\"")),
            "{input} must default to {default}:\n{block}"
        );
    }
    // No clock of its own: a schedule that goes quiet is what due.yml exists to catch. The test is the scan's
    // own (`has_schedule` in due-check.py looks for `cron:`), so the flow-style `on: {schedule: ...}` counts too.
    assert!(
        !y.lines()
            .any(|l| !l.trim_start().starts_with('#') && l.contains("cron:")),
        "ci-flaky.yml must not carry a cron of its own"
    );

    // The digest only reads; only the report job may write issues.
    let digest = y
        .split("\n  digest:\n")
        .nth(1)
        .and_then(|s| s.split("\n  report:\n").next())
        .expect("a digest job");
    assert!(digest.contains("contents: read"));
    assert!(
        !digest.contains(": write"),
        "the digest job must not hold a write permission:\n{digest}"
    );
    let report = y.split("\n  report:\n").nth(1).expect("a report job");
    assert_eq!(report.matches("issues: write").count(), 1);
    assert!(
        !report.contains("actions: write") && !report.contains("contents: write"),
        "the report job writes issues and nothing else:\n{report}"
    );
}

#[test]
fn the_sweep_reports_its_own_failure_and_clears_only_its_own_report() {
    let t = due_yml();
    assert!(
        t.contains("report-sweep-failure:") && t.contains("report-sweep-recovered:"),
        "{t}"
    );
    assert!(t.contains("needs.sweep.result == 'failure'"), "{t}");
    assert!(t.contains("needs.sweep.result == 'success'"), "{t}");
    assert!(
        t.contains("note: \"Sweep failed (due.yml):"),
        "the failure note carries the tag its recovery looks for"
    );
    assert!(
        t.contains("python3 -I scripts/ci/due-check.py --sweep-recovered"),
        "{t}"
    );

    // A sweep failure report on `due` is cleared by a sweep that works again.
    let fx = Fx::new("sweep-recover");
    let body = format!(
        "{}\n**`due` is failing**\n\nSweep failed (due.yml): the look did not complete",
        marker("due", "failing")
    );
    fx.issue(&[(BOT, &body)]);
    assert_eq!(
        names(&due_mode(&fx, "--sweep-recovered"), "recovered"),
        ["due"]
    );

    // A scan or dispatch failure on the same gate is not the sweep's to clear.
    for other in [
        "Scan failed (due.yml): the scan did not complete",
        "Dispatch failed (due.yml): starting did not complete",
    ] {
        let fx = Fx::new("sweep-recover-other");
        let body = format!(
            "{}\n**`due` is failing**\n\n{other}",
            marker("due", "failing")
        );
        fx.issue(&[(BOT, &body)]);
        assert!(names(&due_mode(&fx, "--sweep-recovered"), "recovered").is_empty());
    }

    // A passing `due` gate has nothing to clear.
    let fx = Fx::new("sweep-recover-passing");
    let body = format!("{}\n**`due` is passing**", marker("due", "passing"));
    fx.issue(&[(BOT, &body)]);
    assert!(names(&due_mode(&fx, "--sweep-recovered"), "recovered").is_empty());
}

/// One run of a workflow, as the runs endpoint gives it.
fn run_json(created: &str, event: &str, title: &str, conclusion: &str) -> String {
    format!(
        r#"{{"created_at":"{created}","event":"{event}","display_title":"{title}","conclusion":"{conclusion}"}}"#
    )
}

fn compare_fixture(tag: &str, since: &str, runs: &[String]) -> Fx {
    let fx = dispatch_fixture(tag, &[("fuzz.yml", "daily")]);
    std::fs::write(
        fx.dir.join(".github/due.toml"),
        format!("[dispatch]\nworkflows = [\"fuzz.yml\"]\n[compare]\nsince = \"{since}\"\n"),
    )
    .unwrap();
    fx.put(
        &format!("repos/{REPO}/actions/workflows/fuzz.yml/runs?branch=main&per_page=100"),
        &format!(r#"{{"workflow_runs":[{}]}}"#, runs.join(",")),
    );
    fx
}

#[test]
fn the_comparison_counts_lateness_and_duplicates_by_trigger() {
    // since 2 Dec 00:00; NOW is the fixture's clock. A cron run before the start is context only; the
    // due start 25 h after it is 1 h late; the cron run 20 min after the due start is a duplicate.
    let runs = [
        run_json("2026-12-02T01:20:00Z", "schedule", "fuzz", "failure"),
        run_json(
            "2026-12-02T01:00:00Z",
            "workflow_dispatch",
            "fuzz (due.yml)",
            "success",
        ),
        run_json("2026-12-01T00:00:00Z", "schedule", "fuzz", "success"),
    ];
    let fx = compare_fixture("cmp-count", "2026-12-02T00:00:00Z", &runs);
    let r = due_mode(&fx, "--compare");
    let a = &r["report"]["fuzz.yml"];
    assert_eq!(
        a["runs"], 2,
        "the run before the start is context only: {a}"
    );
    assert_eq!(a["by_trigger"]["due"]["runs"], 1);
    assert_eq!(a["by_trigger"]["cron"]["runs"], 1);
    assert_eq!(a["by_trigger"]["cron"]["failed"], 1);
    assert_eq!(a["lags_hours"], serde_json::json!([1.0]), "{a}");
    assert_eq!(a["duplicates"].as_array().unwrap().len(), 1, "{a}");
    assert_eq!(a["duplicates"][0]["minutes_after_due"], 20);
    assert!(a["violations"].as_array().unwrap().is_empty(), "{a}");
}

#[test]
fn a_due_start_inside_the_window_of_the_previous_run_is_a_violation() {
    let runs = [
        run_json(
            "2026-12-02T10:00:00Z",
            "workflow_dispatch",
            "fuzz (due.yml)",
            "success",
        ),
        run_json("2026-12-02T03:00:00Z", "schedule", "fuzz", "success"),
    ];
    let fx = compare_fixture("cmp-violation", "2026-12-02T00:00:00Z", &runs);
    let r = due_mode(&fx, "--compare");
    let v = r["report"]["fuzz.yml"]["violations"].as_array().unwrap();
    assert_eq!(v.len(), 1, "{r}");
    assert_eq!(v[0]["hours_after_previous"], 7.0);
}

#[test]
fn more_than_two_windows_with_no_run_is_a_gap_between_runs() {
    // NOW is 12-02 12:00. A 96 h hole between two runs, then a last run 3 h ago: one gap, no tail.
    let runs = [
        run_json("2026-12-02T09:00:00Z", "schedule", "fuzz", "success"),
        run_json("2026-11-28T09:00:00Z", "schedule", "fuzz", "success"),
    ];
    let fx = compare_fixture("cmp-gap", "2026-11-28T00:00:00Z", &runs);
    let r = due_mode(&fx, "--compare");
    let g = r["report"]["fuzz.yml"]["gaps"].as_array().unwrap();
    assert_eq!(g.len(), 1, "{r}");
    assert_eq!(g[0]["from"], "2026-11-28T09:00:00Z");
    assert_eq!(g[0]["to"], "2026-12-02T09:00:00Z");
}

#[test]
fn a_quiet_tail_to_now_is_a_gap() {
    // The last run is 3 days (more than two windows) before NOW: the tail is the gap.
    let runs = [run_json(
        "2026-11-29T09:00:00Z",
        "schedule",
        "fuzz",
        "success",
    )];
    let fx = compare_fixture("cmp-tail", "2026-11-29T00:00:00Z", &runs);
    let r = due_mode(&fx, "--compare");
    let g = r["report"]["fuzz.yml"]["gaps"].as_array().unwrap();
    assert_eq!(g.len(), 1, "{r}");
    assert_eq!(g[0]["to"], "now");
    assert_eq!(g[0]["from"], "2026-11-29T09:00:00Z");
}

#[test]
fn a_workflow_with_no_run_since_the_start_is_a_gap_from_the_start() {
    // Never ran at all, or the fetch failed (an empty list): measured from `since`, not read as "0 gaps".
    let fx = compare_fixture("cmp-none", "2026-11-25T00:00:00Z", &[]);
    let r = due_mode(&fx, "--compare");
    let g = r["report"]["fuzz.yml"]["gaps"].as_array().unwrap();
    assert_eq!(g.len(), 1, "{r}");
    assert_eq!(g[0]["from"], "2026-11-25T00:00:00Z");
    assert_eq!(g[0]["to"], "now");
}

#[test]
fn the_stretch_from_the_start_to_the_first_run_counts_for_the_gap_check() {
    // No run before `since`; the first run is 3 days after it.
    let runs = [run_json(
        "2026-11-28T09:00:00Z",
        "schedule",
        "fuzz",
        "success",
    )];
    let fx = compare_fixture("cmp-first", "2026-11-25T00:00:00Z", &runs);
    let r = due_mode(&fx, "--compare");
    let g = r["report"]["fuzz.yml"]["gaps"].as_array().unwrap();
    assert!(
        g.iter()
            .any(|x| x["from"] == "2026-11-25T00:00:00Z" && x["to"] == "2026-11-28T09:00:00Z"),
        "{r}"
    );
}

#[test]
fn lateness_is_measured_from_the_start_when_the_workflow_was_already_overdue() {
    // The previous run is 10 days before `since` (overdue for 9 days by go-live); the due start is 2 h after
    // `since`. Late by 2 h, not by 9 days and 2 h.
    let runs = [
        run_json(
            "2026-12-02T02:00:00Z",
            "workflow_dispatch",
            "fuzz (due.yml)",
            "success",
        ),
        run_json("2026-11-22T00:00:00Z", "schedule", "fuzz", "success"),
    ];
    let fx = compare_fixture("cmp-overdue", "2026-12-02T00:00:00Z", &runs);
    let r = due_mode(&fx, "--compare");
    assert_eq!(
        r["report"]["fuzz.yml"]["lags_hours"],
        serde_json::json!([2.0]),
        "{r}"
    );
    // ...and the stretch before `since` is not charged to the gap check either.
    assert!(
        r["report"]["fuzz.yml"]["gaps"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{r}"
    );
}

#[test]
fn a_cron_run_just_before_a_due_start_is_a_race_not_a_violation() {
    // A cron run created 30 s before the due start landed between the dispatch's check and its POST.
    let runs = [
        run_json(
            "2026-12-02T09:00:30Z",
            "workflow_dispatch",
            "fuzz (due.yml)",
            "success",
        ),
        run_json("2026-12-02T09:00:00Z", "schedule", "fuzz", "success"),
    ];
    let fx = compare_fixture("cmp-race", "2026-12-02T00:00:00Z", &runs);
    let r = due_mode(&fx, "--compare");
    assert!(
        r["report"]["fuzz.yml"]["violations"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{r}"
    );
}

#[test]
fn a_workflow_start_of_its_own_excludes_the_runs_before_it() {
    // Default start 12-02 00:00; fuzz.yml joined at 12-02 06:00. The cron run at 03:00 is not counted.
    let runs = [
        run_json(
            "2026-12-02T07:00:00Z",
            "workflow_dispatch",
            "fuzz (due.yml)",
            "success",
        ),
        run_json("2026-12-02T03:00:00Z", "schedule", "fuzz", "success"),
    ];
    let fx = compare_fixture("cmp-own", "2026-12-02T00:00:00Z", &runs);
    std::fs::write(
        fx.dir.join(".github/due.toml"),
        "[dispatch]\nworkflows = [\"fuzz.yml\"]\n[compare]\nsince = \"2026-12-02T00:00:00Z\"\n[compare.workflow_since]\n\"fuzz.yml\" = \"2026-12-02T06:00:00Z\"\n",
    )
    .unwrap();
    let r = due_mode(&fx, "--compare");
    let a = &r["report"]["fuzz.yml"];
    assert_eq!(
        a["runs"], 1,
        "the run before the workflow's own start is not counted: {a}"
    );
    assert_eq!(a["by_trigger"]["cron"]["runs"], 0, "{a}");
    assert_eq!(a["since"], "2026-12-02T06:00:00+00:00");
}

#[test]
fn a_comparison_that_cannot_be_built_warns_and_does_not_fail_the_dispatch_job() {
    // A `since` without an offset makes the times naive; comparing them with the API's aware times raises.
    let runs = [run_json(
        "2026-12-02T09:00:00Z",
        "schedule",
        "fuzz",
        "success",
    )];
    let fx = compare_fixture("cmp-broken", "2026-12-02T00:00:00", &runs);
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .arg("--compare")
        .env("GH", fx.dir.join("gh"))
        .env("STUB_DIR", &fx.dir)
        .env("GH_REPO", REPO)
        .env("NOW", NOW)
        .env("DUE_ROOT", &fx.dir)
        .env("DUE_RETRY_SLEEP", "0")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("::warning::due-check: the comparison could not be built"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn the_comparison_prints_as_markdown_and_per_workflow_starts_apply() {
    let runs = [run_json(
        "2026-12-02T09:00:00Z",
        "workflow_dispatch",
        "fuzz (due.yml)",
        "success",
    )];
    let fx = compare_fixture("cmp-md", "2026-12-02T00:00:00Z", &runs);
    let out = Command::new("python3")
        .arg("-I")
        .arg(root().join("scripts/ci/due-check.py"))
        .args(["--compare", "--markdown"])
        .env("GH", fx.dir.join("gh"))
        .env("STUB_DIR", &fx.dir)
        .env("GH_REPO", REPO)
        .env("NOW", NOW)
        .env("DUE_ROOT", &fx.dir)
        .env("DUE_RETRY_SLEEP", "0")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let md = String::from_utf8_lossy(&out.stdout);
    assert!(
        md.contains("### Periodic workflows: cron-started vs due.yml-started runs"),
        "{md}"
    );
    assert!(
        md.contains("| `fuzz.yml` | 2026-12-02 00:00 | 24 h | 0 (0) | 1 (0) |"),
        "{md}"
    );
}

#[test]
fn the_real_due_toml_gives_the_comparison_its_start() {
    let text = std::fs::read_to_string(root().join(".github/due.toml")).expect("due.toml");
    let doc: toml::Table = text.parse().expect("due.toml parses");
    assert!(
        doc["compare"]["since"]
            .as_str()
            .unwrap()
            .starts_with("2026-12-02T11:26")
    );
    assert!(
        doc["compare"]["workflow_since"]["ci-flaky.yml"]
            .as_str()
            .unwrap()
            .starts_with("2026-12-02T12:43")
    );
}
