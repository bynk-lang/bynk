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
            "#!/bin/sh\nshift\nf=\"$STUB_DIR/$(printf %s \"$1\" | tr -c 'A-Za-z0-9' _).json\"\n[ -f \"$f.fail1\" ] && { rm \"$f.fail1\"; echo 'unexpected end of JSON input' >&2; exit 1; }\n[ -f \"$f\" ] || { echo \"stub gh: no answer for $1\" >&2; exit 1; }\ncat \"$f\"\n",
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
    // Nothing is dispatched or moved off cron in this slice.
    assert!(
        !t.contains("workflow_dispatch:\n    inputs") && !t.contains("actions: write"),
        "{t}"
    );
}

#[test]
fn due_yml_permissions_are_least_privilege() {
    let t = due_yml();
    assert!(t.contains("\npermissions: {}\n"), "no workflow-level grant");
    let writes: Vec<&str> = t
        .lines()
        .filter(|l| l.trim().ends_with(": write") || l.contains(": write #"))
        .collect();
    // `issues: write` only on the three jobs that call the sink, which needs it.
    assert_eq!(writes.len(), 3, "{writes:?}");
    assert!(
        writes.iter().all(|l| l.trim() == "issues: write"),
        "{writes:?}"
    );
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
