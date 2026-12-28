//! #3391: `scripts/ci/release-test-plan.sh` drops the release's test legs that
//! ci.yml already passed on the tagged commit, and fails closed otherwise. A
//! stub `gh` serves canned API answers (one JSON file per URL, run through the
//! script's real `--jq` filter by `jq`). A URL the fixture did not serve is an
//! error, as it would be a lookup that matched nothing, so the fixture models the
//! real API's filters: a push run is on `main`, a merge-queue run on its own
//! `gh-readonly-queue/main/...` branch (#4807).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/ci/release-test-plan.sh")
}

const LINUX: &str = "Test suite (ubuntu-latest)";
const SYSTEM: &str = "System tests (Linux)";
const MAC: &str = "Test suite (macos-latest)";
const WIN: &str = "Test suite (windows-latest)";

fn slug(url: &str) -> String {
    url.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

struct Fixture {
    dir: PathBuf,
}

/// The `jobs` answer for (job, conclusion) pairs; a conclusion of `null` is a job that has not
/// finished.
fn jobs_json(jobs: &[(&str, &str)]) -> String {
    let list: Vec<String> = jobs
        .iter()
        .map(|(n, c)| {
            let c = if *c == "null" {
                "null".to_string()
            } else {
                format!("\"{c}\"")
            };
            format!(r#"{{"name":"{n}","conclusion":{c}}}"#)
        })
        .collect();
    format!(r#"{{"jobs":[{}]}}"#, list.join(","))
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("bynk-release-plan-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gh = dir.join("gh");
        std::fs::write(
            &gh,
            r#"#!/bin/sh
shift # `api`
url=$1; q=""; prev=""
for a in "$@"; do [ "$prev" = "--jq" ] && q=$a; prev=$a; done
f="$STUB_DIR/$(printf %s "$url" | tr -c 'A-Za-z0-9' _).json"
[ -f "$f" ] || exit 1
jq -r "$q" "$f"
# `<url>.next.json`, when present, replaces the answer after this call: a job
# that is running on the first look and has finished on the next.
n="${f%.json}.next.json"
[ -f "$n" ] && mv "$n" "$f"
exit 0
"#,
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Fixture { dir }
    }

    fn put(&self, url: &str, json: &str) {
        std::fs::write(self.dir.join(format!("{}.json", slug(url))), json).unwrap();
    }

    /// A ci.yml run for `sha` under `event`, with the given (job, conclusion) pairs.
    /// A conclusion of `null` is a job that has not finished.
    fn run(&self, sha: &str, event: &str, id: u32, jobs: &[(&str, &str)]) {
        self.run_as(sha, event, id, "completed", jobs);
    }

    /// As [`Self::run`], for a run that is still going: its jobs list has only the jobs created
    /// so far, which is why a job missing from it may yet appear.
    fn running(&self, sha: &str, event: &str, id: u32, jobs: &[(&str, &str)]) {
        self.run_as(sha, event, id, "in_progress", jobs);
    }

    fn run_as(&self, sha: &str, event: &str, id: u32, status: &str, jobs: &[(&str, &str)]) {
        let runs = format!(r#"{{"workflow_runs":[{{"id":{id},"status":"{status}"}}]}}"#);
        if event == "merge_group" {
            // The real API: a queue run's head branch is not `main`, so the
            // `branch=main` filter finds nothing and only the SHA lookup does.
            self.put(
                &format!(
                    "repos/o/r/actions/workflows/ci.yml/runs?head_sha={sha}&event=merge_group&branch=main&per_page=1"
                ),
                r#"{"workflow_runs":[]}"#,
            );
            self.put(
                &format!(
                    "repos/o/r/actions/workflows/ci.yml/runs?head_sha={sha}&event=merge_group&per_page=1"
                ),
                &runs,
            );
        } else {
            self.put(
                &format!(
                    "repos/o/r/actions/workflows/ci.yml/runs?head_sha={sha}&event={event}&branch=main&per_page=1"
                ),
                &runs,
            );
        }
        self.put(
            &format!("repos/o/r/actions/runs/{id}/jobs?per_page=100"),
            &jobs_json(jobs),
        );
    }

    /// What run `id`'s jobs answer from the call after the next one on: the
    /// stub swaps it in once the current answer has been served.
    fn then(&self, id: u32, jobs: &[(&str, &str)]) {
        let url = format!("repos/o/r/actions/runs/{id}/jobs?per_page=100");
        std::fs::write(
            self.dir.join(format!("{}.next.json", slug(&url))),
            jobs_json(jobs),
        )
        .unwrap();
    }

    /// The latest nightly (`schedule`) run on main, with the given jobs.
    fn nightly(&self, jobs: &[(&str, &str)]) {
        self.put(
            "repos/o/r/actions/workflows/ci.yml/runs?event=schedule&branch=main&per_page=1",
            r#"{"workflow_runs":[{"id":99}]}"#,
        );
        let list: Vec<String> = jobs
            .iter()
            .map(|(n, c)| format!(r#"{{"name":"{n}","conclusion":"{c}"}}"#))
            .collect();
        self.put(
            "repos/o/r/actions/runs/99/jobs?per_page=100",
            &format!(r#"{{"jobs":[{}]}}"#, list.join(",")),
        );
    }

    fn commit(&self, sha: &str, subject: &str, author: &str, parent: &str) {
        self.put(
            &format!("repos/o/r/commits/{sha}"),
            &format!(
                r#"{{"commit":{{"message":"{subject}\n\nbody","author":{{"name":"{author}"}}}},"parents":[{{"sha":"{parent}"}}]}}"#
            ),
        );
    }

    /// The `matrix` output, or None when `jq` is unavailable.
    fn plan(&self, event: &str, sha: &str) -> Option<String> {
        self.plan_log(event, sha).map(|(matrix, _)| matrix)
    }

    /// The `matrix` output and what the script wrote to stderr (its waiting notes), or None when
    /// `jq` is unavailable.
    fn plan_log(&self, event: &str, sha: &str) -> Option<(String, String)> {
        if Command::new("jq").arg("--version").output().is_err() {
            if cfg!(target_os = "linux") {
                panic!("jq is required");
            }
            return None;
        }
        let out_file = self.dir.join("out");
        // The script appends, and a test may ask more than once.
        let _ = std::fs::remove_file(&out_file);
        let path = format!("{}:{}", self.dir.display(), std::env::var("PATH").unwrap());
        let out = Command::new("bash")
            .arg(script())
            .env("PATH", path)
            .env("STUB_DIR", &self.dir)
            .env("REPO", "o/r")
            .env("SHA", sha)
            .env("EVENT", event)
            // A bounded wait with no sleep: the stub cannot change over time, so a job that is
            // still running either flips on a later call (`then`) or never does.
            .env("PLAN_MAX_POLLS", "3")
            .env("PLAN_POLL_SECONDS", "0")
            .env("GITHUB_OUTPUT", &out_file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = std::fs::read_to_string(&out_file).unwrap();
        Some((
            text.trim().strip_prefix("matrix=").unwrap().to_string(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ))
    }
}

const ALL: &str = r#"["ubuntu-latest","macos-latest","windows-latest"]"#;

#[test]
fn a_fully_green_push_run_leaves_nothing_to_run() {
    let f = Fixture::new("green");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.run(
        "aaa",
        "push",
        1,
        &[
            (LINUX, "success"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(m, "[]");
    }
}

#[test]
fn only_the_legs_without_a_green_result_run() {
    let f = Fixture::new("partial");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.run(
        "aaa",
        "push",
        1,
        &[
            (LINUX, "success"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "failure"),
        ],
    );
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(m, r#"["windows-latest"]"#);
    }
}

#[test]
fn a_linux_system_tier_gap_runs_every_leg() {
    // The OS legs run `ci-os`, which leans on the Linux system tier for the
    // tsc/node passes: without it they stand in for nothing.
    let f = Fixture::new("nosystem");
    f.commit("aaa", "feat: x", "someone", "p");
    f.run(
        "aaa",
        "push",
        1,
        &[(LINUX, "success"), (MAC, "success"), (WIN, "success")],
    );
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(m, ALL);
    }
}

#[test]
fn no_run_and_lookup_errors_run_every_leg() {
    let f = Fixture::new("norun");
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(m, ALL);
    }
}

#[test]
fn a_manual_dispatch_always_runs_every_leg() {
    let f = Fixture::new("dispatch");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.run(
        "aaa",
        "push",
        1,
        &[
            (LINUX, "success"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    if let Some(m) = f.plan("workflow_dispatch", "aaa") {
        assert_eq!(m, ALL);
    }
}

#[test]
fn the_queue_run_answers_for_jobs_the_push_run_skipped() {
    let f = Fixture::new("queue");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    // The push run has the OS legs; the queue passed the Linux pair instead.
    f.run("aaa", "push", 1, &[(MAC, "success"), (WIN, "success")]);
    f.run(
        "aaa",
        "merge_group",
        2,
        &[(LINUX, "success"), (SYSTEM, "success")],
    );
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(m, "[]");
    }
}

#[test]
fn a_failed_push_leg_is_not_overridden_by_the_queue() {
    let f = Fixture::new("override");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.run(
        "aaa",
        "push",
        1,
        &[
            (LINUX, "failure"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    f.run(
        "aaa",
        "merge_group",
        2,
        &[(LINUX, "success"), (SYSTEM, "success")],
    );
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(m, ALL);
    }
}

#[test]
fn a_stamp_commit_falls_back_to_its_parent_for_jobs_its_run_skipped() {
    let f = Fixture::new("stamp");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit(
        "sss",
        "chore(stamp): assign version",
        "bynk-stamp[bot]",
        "ppp",
    );
    // The stamp's own run is Linux only; the parent's run has the rest.
    f.run("sss", "push", 1, &[(LINUX, "success"), (SYSTEM, "success")]);
    f.run(
        "ppp",
        "push",
        2,
        &[
            (LINUX, "success"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    if let Some(m) = f.plan("push", "sss") {
        assert_eq!(m, "[]");
    }
}

/// The tag of a release that release-cut.yml cut is on a stamp commit with no run of its own.
#[test]
fn a_release_cut_borrows_the_runs_of_the_two_commits_before_it() {
    let f = Fixture::new("cut");
    let bot = "bynk-stamp[bot]";
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("rrr", "chore(stamp): cut the v1.3.0 release", bot, "sss");
    f.commit("sss", "chore(stamp): assign version", bot, "ppp");
    f.commit("ppp", "Something (#1)", "someone", "ooo");
    f.run("sss", "push", 1, &[(LINUX, "success"), (SYSTEM, "success")]);
    let os_legs = |mac| [(MAC, mac), (WIN, "success")];
    f.run("ppp", "push", 2, &os_legs("success"));
    if let Some(m) = f.plan("push", "rrr") {
        assert_eq!(m, "[]");
    }
    // A leg that failed there still runs, and no commit further back is asked.
    f.run("ppp", "push", 2, &os_legs("failure"));
    f.run("ooo", "push", 3, &os_legs("success"));
    if let Some(m) = f.plan("push", "rrr") {
        assert_eq!(m, r#"["macos-latest"]"#);
    }
}

#[test]
fn a_lookalike_stamp_commit_does_not_borrow_its_parents_runs() {
    let f = Fixture::new("lookalike");
    f.commit("sss", "chore(stamp): assign version", "someone-else", "ppp");
    f.run("sss", "push", 1, &[(LINUX, "success"), (SYSTEM, "success")]);
    f.run(
        "ppp",
        "push",
        2,
        &[
            (LINUX, "success"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    if let Some(m) = f.plan("push", "sss") {
        assert_eq!(m, r#"["macos-latest","windows-latest"]"#);
    }
}

#[test]
fn a_failed_job_on_a_stamp_commit_is_not_overridden_by_its_parent() {
    let f = Fixture::new("stampfail");
    f.commit(
        "sss",
        "chore(stamp): assign version",
        "bynk-stamp[bot]",
        "ppp",
    );
    f.run("sss", "push", 1, &[(LINUX, "failure"), (SYSTEM, "success")]);
    f.run(
        "ppp",
        "push",
        2,
        &[
            (LINUX, "success"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    if let Some(m) = f.plan("push", "sss") {
        assert_eq!(m, ALL);
    }
}

#[test]
fn an_in_progress_or_cancelled_job_is_not_a_pass() {
    for (tag, conclusion) in [("inprogress", "null"), ("cancelled", "\"cancelled\"")] {
        let f = Fixture::new(tag);
        f.nightly(&[(MAC, "success"), (WIN, "success")]);
        f.commit("aaa", "feat: x", "someone", "p");
        f.put(
            "repos/o/r/actions/workflows/ci.yml/runs?head_sha=aaa&event=push&branch=main&per_page=1",
            r#"{"workflow_runs":[{"id":1}]}"#,
        );
        f.put(
            "repos/o/r/actions/runs/1/jobs?per_page=100",
            &format!(
                r#"{{"jobs":[{{"name":"{LINUX}","conclusion":"success"}},{{"name":"{SYSTEM}","conclusion":"success"}},{{"name":"{MAC}","conclusion":"success"}},{{"name":"{WIN}","conclusion":{conclusion}}}]}}"#
            ),
        );
        if let Some(m) = f.plan("push", "aaa") {
            assert_eq!(m, r#"["windows-latest"]"#, "{tag}");
        }
    }
}

#[test]
fn a_non_linux_leg_also_needs_a_green_nightly_on_that_os() {
    // ci.yml is green on the commit for every leg, but the full `ci` profile
    // (the tsc/node passes) has not been seen green on Windows by the nightly.
    for (tag, nightly) in [
        ("nonightly", None),
        ("nightlyfail", Some([(MAC, "success"), (WIN, "failure")])),
        ("nightlyrunning", Some([(MAC, "success"), (WIN, "null")])),
    ] {
        let f = Fixture::new(tag);
        f.commit("aaa", "feat: x", "someone", "p");
        f.run(
            "aaa",
            "push",
            1,
            &[
                (LINUX, "success"),
                (SYSTEM, "success"),
                (MAC, "success"),
                (WIN, "success"),
            ],
        );
        let expected = match nightly {
            None => r#"["macos-latest","windows-latest"]"#,
            Some(jobs) => {
                if tag == "nightlyrunning" {
                    f.put(
                        "repos/o/r/actions/workflows/ci.yml/runs?event=schedule&branch=main&per_page=1",
                        r#"{"workflow_runs":[{"id":99}]}"#,
                    );
                    f.put(
                        "repos/o/r/actions/runs/99/jobs?per_page=100",
                        &format!(
                            r#"{{"jobs":[{{"name":"{MAC}","conclusion":"success"}},{{"name":"{WIN}","conclusion":null}}]}}"#
                        ),
                    );
                } else {
                    f.nightly(&jobs);
                }
                r#"["windows-latest"]"#
            }
        };
        if let Some(m) = f.plan("push", "aaa") {
            assert_eq!(m, expected, "{tag}");
        }
    }
}

#[test]
fn the_queue_run_is_found_by_sha_and_event_alone() {
    // #4807: a queue run's head branch is `gh-readonly-queue/main/...`, so a lookup that
    // filters on `branch=main` (which finds the push run) never matches it. Here the queue run
    // is the only source of the Linux pair, as for a commit whose push run skipped them.
    let f = Fixture::new("queuebranch");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.run("aaa", "push", 1, &[(MAC, "success"), (WIN, "success")]);
    f.run(
        "aaa",
        "merge_group",
        2,
        &[(LINUX, "success"), (SYSTEM, "success")],
    );
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(m, "[]");
    }
}

#[test]
fn a_running_job_is_waited_for_and_then_counts_as_it_finished() {
    // #4807: the tag is cut while the push run is still going. A running job reads `pending`
    // (not `ran`), the plan polls, and the answer it then gets decides.
    for (tag, finished, expected) in [("waitpass", "success", "[]"), ("waitfail", "failure", ALL)] {
        let f = Fixture::new(tag);
        f.nightly(&[(MAC, "success"), (WIN, "success")]);
        f.commit("aaa", "feat: x", "someone", "p");
        let jobs = |linux: &'static str| {
            vec![
                (LINUX, linux),
                (SYSTEM, "success"),
                (MAC, "success"),
                (WIN, "success"),
            ]
        };
        f.run("aaa", "push", 1, &jobs("null"));
        f.then(1, &jobs(finished));
        if let Some(m) = f.plan("push", "aaa") {
            assert_eq!(m, expected, "{tag}");
        }
    }
}

#[test]
fn a_job_that_never_finishes_falls_through_and_is_never_a_pass_or_a_failure() {
    // The wait is bounded. With the budget spent the push run does not answer for the job, so
    // the next source does (the queue's green Linux pair here); with no next source the leg
    // runs. Either way a running job is not counted as a pass.
    let f = Fixture::new("neverfinishes");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.run(
        "aaa",
        "push",
        1,
        &[
            (LINUX, "null"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    f.run(
        "aaa",
        "merge_group",
        2,
        &[(LINUX, "success"), (SYSTEM, "success")],
    );
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(
            m, "[]",
            "the queue's green Linux answers once the wait is spent"
        );
    }

    let g = Fixture::new("neverfinishes_noqueue");
    g.nightly(&[(MAC, "success"), (WIN, "success")]);
    g.commit("aaa", "feat: x", "someone", "p");
    g.run(
        "aaa",
        "push",
        1,
        &[
            (LINUX, "null"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    if let Some(m) = g.plan("push", "aaa") {
        assert_eq!(m, ALL, "no other source: every leg runs");
    }
}

#[test]
fn a_failed_job_is_final_even_beside_one_that_is_still_running() {
    // Two jobs of one name (a matrix): one failed, one still running. The failure is final, so
    // there is nothing to wait for; the later answer (a pass) must not be consulted.
    let f = Fixture::new("failedbesidepending");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.run(
        "aaa",
        "push",
        1,
        &[
            (LINUX, "failure"),
            (LINUX, "null"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    f.then(
        1,
        &[
            (LINUX, "success"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "success"),
        ],
    );
    if let Some(m) = f.plan("push", "aaa") {
        assert_eq!(m, ALL);
    }
}

#[test]
fn a_job_not_created_yet_in_a_running_push_run_is_waited_for() {
    // ci.yml creates `test-os` and `test-system` only after the fast gates pass, so a push run a
    // few minutes old does not list them. That is `waiting`, not `none`: the plan polls, and the
    // job, once there, decides. Without the wait the macOS leg would re-run.
    for (tag, appears, expected) in [("appears", true, "[]"), ("neverappears", false, ALL)] {
        let f = Fixture::new(tag);
        f.nightly(&[(MAC, "success"), (WIN, "success")]);
        f.commit("aaa", "feat: x", "someone", "p");
        f.running("aaa", "push", 1, &[]);
        if appears {
            f.then(
                1,
                &[
                    (LINUX, "success"),
                    (SYSTEM, "success"),
                    (MAC, "success"),
                    (WIN, "success"),
                ],
            );
        }
        if let Some((m, log)) = f.plan_log("push", "aaa") {
            assert_eq!(m, expected, "{tag}");
            assert!(log.contains("waiting"), "{tag}: {log}");
        }
    }
}

#[test]
fn a_running_push_run_without_the_linux_pair_lets_the_queue_answer_at_once() {
    // When the queue passed the Linux pair the push run never has it. A running push run that
    // lacks it must not make the plan wait for a job that will not come: the queue's green
    // answers on the first look. (The OS legs are in the push run and passed.)
    let f = Fixture::new("queuenowait");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.running("aaa", "push", 1, &[(MAC, "success"), (WIN, "success")]);
    f.run(
        "aaa",
        "merge_group",
        2,
        &[(LINUX, "success"), (SYSTEM, "success")],
    );
    if let Some((m, log)) = f.plan_log("push", "aaa") {
        assert_eq!(m, "[]");
        assert!(!log.contains("waiting"), "{log}");
    }
}

#[test]
fn a_finished_run_without_the_job_is_not_waited_for() {
    // A run cancelled before it started (status `completed`) never creates its jobs: nothing to
    // wait for, so the leg runs at once.
    let f = Fixture::new("completednojob");
    f.nightly(&[(MAC, "success"), (WIN, "success")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.run("aaa", "push", 1, &[]);
    if let Some((m, log)) = f.plan_log("push", "aaa") {
        assert_eq!(m, ALL);
        assert!(!log.contains("waiting"), "{log}");
    }
}

#[test]
fn a_leg_the_nightly_does_not_clear_is_not_waited_for() {
    // The nightly gates every non-Linux leg: when it did not pass that OS the leg runs whatever
    // the commit's own run says, so a running result is not worth the wait.
    let f = Fixture::new("nightlyfirst");
    f.nightly(&[(MAC, "success"), (WIN, "failure")]);
    f.commit("aaa", "feat: x", "someone", "p");
    f.running(
        "aaa",
        "push",
        1,
        &[
            (LINUX, "success"),
            (SYSTEM, "success"),
            (MAC, "success"),
            (WIN, "null"),
        ],
    );
    if let Some((m, log)) = f.plan_log("push", "aaa") {
        assert_eq!(m, r#"["windows-latest"]"#);
        assert!(!log.contains("waiting"), "{log}");
    }
}
