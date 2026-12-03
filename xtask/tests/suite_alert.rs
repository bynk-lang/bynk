//! #4938: `scripts/ci/suite-alert.py` decides what the post-merge suite record says to the CI-health sink, and
//! `ci.yml`'s `suite-alert` jobs hold the limits. The script runs against a stub `gh` (one JSON file per URL); the
//! workflow shape is checked as written. A cancelled or abandoned leg on the newest head MUST alert (the issue says
//! "must alert"), and a superseded run must not: both are pinned here, so nobody can soften either.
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
const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SINK: &str =
    "repos/o/r/issues?labels=ci-health&state=open&sort=created&direction=asc&per_page=30";

struct Fx {
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fx {
    /// A stub `gh` whose `main` is at `head`, and an empty CI-health issue list.
    fn new(tag: &str, head: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("bynk-suite-alert-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gh = dir.join("gh");
        std::fs::write(
            &gh,
            "#!/bin/sh\nshift\nf=\"$STUB_DIR/$(printf %s \"$1\" | tr -c 'A-Za-z0-9' _).json\"\n[ -f \"$f\" ] || { echo \"stub gh: no answer for $1\" >&2; exit 1; }\ncat \"$f\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fx = Fx { dir };
        fx.put(
            "repos/o/r/git/ref/heads/main",
            &format!(r#"{{"object":{{"sha":"{head}"}}}}"#),
        );
        fx.put(SINK, "[]");
        fx
    }

    fn put(&self, url: &str, json: &str) {
        std::fs::write(self.dir.join(format!("{}.json", slug(url))), json).unwrap();
    }

    /// The CI-health issue with the given (author, body) comments.
    fn issue(&self, comments: &[(&str, &str)]) {
        self.put(SINK, r#"[{"number":9}]"#);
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
            "repos/o/r/issues/9/comments?per_page=100",
            &format!("[{}]", list.join(",")),
        );
    }

    /// Runs the script for a record with `conclusion` and `legs` on `sha`; returns the `$GITHUB_OUTPUT` pairs.
    fn run(&self, sha: &str, conclusion: &str, legs: &str) -> BTreeMap<String, String> {
        self.run_with(&[("SHA", sha), ("CONCLUSION", conclusion), ("LEGS", legs)])
    }

    fn run_with(&self, env: &[(&str, &str)]) -> BTreeMap<String, String> {
        let out = self.command(env);
        assert!(
            out.0.status.success(),
            "{}",
            String::from_utf8_lossy(&out.0.stderr)
        );
        out.1
    }

    /// Runs the script; returns its output and the `$GITHUB_OUTPUT` pairs (empty when it wrote none).
    fn command(&self, env: &[(&str, &str)]) -> (std::process::Output, BTreeMap<String, String>) {
        let out_file = self.dir.join("github_output");
        let _ = std::fs::remove_file(&out_file);
        let mut c = Command::new("python3");
        c.arg("-I")
            .arg(root().join("scripts/ci/suite-alert.py"))
            .env("GH", self.dir.join("gh"))
            .env("STUB_DIR", &self.dir)
            .env("GH_REPO", REPO)
            .env("REF", "refs/heads/main")
            .env("RUN_ID", "777")
            .env("DUE_RETRY_SLEEP", "0")
            .env("GITHUB_OUTPUT", &out_file);
        for (k, v) in env {
            c.env(k, v);
        }
        let out = c.output().expect("run suite-alert.py");
        let pairs = std::fs::read_to_string(&out_file)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        (out, pairs)
    }
}

fn marker(state: &str) -> String {
    format!("<!-- ci-health gate=ci-suite-record state={state} -->")
}

/// The sink's comment for this gate: failing, with the alert's own text.
fn own_failure(note: &str) -> String {
    format!(
        "{}\n**`ci-suite-record` is failing**\n\n{note}",
        marker("failing")
    )
}

#[test]
fn a_red_record_on_the_newest_head_alerts_and_names_the_legs() {
    let fx = Fx::new("red", A);
    let out = fx.run(
        A,
        "failure",
        "Test suite (windows/macos) failure, CI green failure",
    );
    assert_eq!(out["gate"], "ci-suite-record");
    assert_eq!(out["state"], "failing");
    assert_eq!(out["url"], "https://github.com/o/r/actions/runs/777");
    assert!(
        out["note"].contains("Suite failed (ci-suite-record)"),
        "{out:?}"
    );
    assert!(
        out["note"].contains("Test suite (windows/macos) failure"),
        "{out:?}"
    );
    assert!(out["note"].contains(&A[..10]), "{out:?}");
}

#[test]
fn a_cancelled_or_abandoned_leg_on_the_newest_head_alerts() {
    // Pinned on purpose (#4938: "must alert"): a leg that never ran is not green, and a record that
    // says so on a head that is still the newest must reach the sink.
    for (leg, state) in [
        ("Test suite (windows/macos)", "cancelled"),
        ("Test suite (windows/macos)", "abandoned"),
    ] {
        let fx = Fx::new(&format!("leg-{state}"), A);
        let out = fx.run(A, "failure", &format!("{leg} {state}, CI green failure"));
        assert_eq!(out["state"], "failing", "{state}: {out:?}");
        assert!(out["note"].contains(state), "{out:?}");
    }
}

#[test]
fn a_superseded_run_reports_nothing_either_way() {
    // A newer push made `main` move on: this run's legs may only have been cancelled by that push, and the
    // newer run reports for itself. Neither a red nor a green record of the old commit says anything.
    let fx = Fx::new("superseded", B);
    assert_eq!(
        fx.run(A, "failure", "Test suite (windows/macos) cancelled")["gate"],
        ""
    );
    fx.issue(&[(BOT, &own_failure("Suite failed (ci-suite-record): earlier"))]);
    assert_eq!(
        fx.run(A, "success", "")["gate"],
        "",
        "an old green must not clear a newer alert"
    );
}

#[test]
fn a_green_head_clears_an_alert_of_its_own_and_only_that() {
    let fx = Fx::new("clear", A);
    let own = own_failure("Suite failed (ci-suite-record): the full suite did not pass");
    fx.issue(&[(BOT, &own)]);
    let out = fx.run(A, "success", "");
    assert_eq!(out["gate"], "ci-suite-record");
    assert_eq!(out["state"], "passing");
    // A failure the gate's other reporters raised, or a forged marker, is not this alert's to clear.
    fx.issue(&[(BOT, &format!("{}\nthe job failed", marker("failing")))]);
    assert_eq!(fx.run(A, "success", "")["gate"], "");
    fx.issue(&[("mallory", &own)]);
    assert_eq!(fx.run(A, "success", "")["gate"], "");
}

#[test]
fn a_newer_push_just_after_an_alert_clears_it_with_its_own_green_record() {
    // Run for A alerted while A was the head. B lands; B's run is green and B is now the head: it clears.
    let fx = Fx::new("newer-clears", A);
    let alert = fx.run(A, "failure", "Test suite (windows/macos) cancelled");
    assert_eq!(alert["state"], "failing");
    fx.put(
        "repos/o/r/git/ref/heads/main",
        &format!(r#"{{"object":{{"sha":"{B}"}}}}"#),
    );
    fx.issue(&[(BOT, &own_failure(&alert["note"]))]);
    let out = fx.run(B, "success", "");
    assert_eq!(out["state"], "passing", "{out:?}");
}

/// A run that must fail: nothing is reported, and the job shows red.
fn fails(fx: &Fx, conclusion: &str, wants: &str) {
    let (out, pairs) = fx.command(&[("SHA", A), ("CONCLUSION", conclusion), ("LEGS", "x")]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "it must fail, not report nothing: {err}"
    );
    assert!(
        err.contains("::error::suite-alert:") && err.contains(wants),
        "{err}"
    );
    assert!(pairs.is_empty(), "no output on a failed read: {pairs:?}");
}

#[test]
fn an_unreadable_head_of_main_fails_the_job_instead_of_reading_as_superseded() {
    // If the head cannot be read, "not the head" would silence a red newest head. It must fail loudly.
    let missing = Fx::new("head-missing", A);
    std::fs::remove_file(
        missing
            .dir
            .join(format!("{}.json", slug("repos/o/r/git/ref/heads/main"))),
    )
    .unwrap();
    fails(&missing, "failure", "");
    let no_sha = Fx::new("head-no-sha", A);
    no_sha.put("repos/o/r/git/ref/heads/main", r#"{"object":{}}"#);
    fails(&no_sha, "failure", "cannot read the head of main");
    let junk = Fx::new("head-junk", A);
    junk.put(
        "repos/o/r/git/ref/heads/main",
        r#"{"object":{"sha":"not-a-sha"}}"#,
    );
    fails(&junk, "failure", "cannot read the head of main");
}

#[test]
fn an_unreadable_sink_fails_a_green_record_instead_of_skipping_the_clear() {
    let fx = Fx::new("sink-missing", A);
    std::fs::remove_file(fx.dir.join(format!("{}.json", slug(SINK)))).unwrap();
    fails(&fx, "success", "");
    // A red record never reads the sink, so an unreadable sink does not stop an alert.
    let (out, pairs) = fx.command(&[("SHA", A), ("CONCLUSION", "failure"), ("LEGS", "x")]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(pairs["state"], "failing");
}

#[test]
fn the_first_green_and_a_neutral_record_make_no_comment() {
    let fx = Fx::new("quiet", A);
    assert_eq!(fx.run(A, "success", "")["gate"], "");
    // A stamp commit whose parent already passed macOS: left to the parent, so it says nothing.
    fx.issue(&[(BOT, &own_failure("Suite failed (ci-suite-record): x"))]);
    assert_eq!(fx.run(A, "neutral", "")["gate"], "");
}

#[test]
fn only_the_push_run_of_main_with_well_formed_values_is_read() {
    let fx = Fx::new("shape", A);
    let red = |sha: &'static str, reff: &'static str, run: &'static str| {
        fx.run_with(&[
            ("SHA", sha),
            ("CONCLUSION", "failure"),
            ("LEGS", "x"),
            ("REF", reff),
            ("RUN_ID", run),
        ])["gate"]
            .clone()
    };
    assert_eq!(red(A, "refs/heads/main", "777"), "ci-suite-record");
    assert_eq!(red(A, "refs/heads/other", "777"), "", "another branch");
    assert_eq!(red("abc123", "refs/heads/main", "777"), "", "a short sha");
    assert_eq!(
        red(A, "refs/heads/main", "7;rm"),
        "",
        "a run id that is not a number"
    );
}

#[test]
fn hostile_leg_text_is_data_and_cut_to_a_plain_charset() {
    let fx = Fx::new("hostile", A);
    let out = fx.run(A, "failure", "x`id`$(id)<script>\"'|&\n::error::boom");
    // Only plain characters survive between "Not green: " and the closing full stop: no markup, quote,
    // command substitution, pipe, newline or workflow command (`::`).
    let note = &out["note"];
    let legs = note
        .split("Not green: ")
        .nth(1)
        .and_then(|rest| rest.split(". The run linked").next())
        .unwrap_or_else(|| panic!("{note}"));
    assert!(
        legs.chars()
            .all(|c| c.is_ascii_alphanumeric() || " (),/._-".contains(c)),
        "{legs:?}"
    );
    assert!(!note.contains("::") && !note.contains('\n'), "{note}");
    assert_eq!(out["url"], "https://github.com/o/r/actions/runs/777");
}

// ---- the record feeds the alert --------------------------------------------------------------------------

/// `suite-record.sh` for a push whose `test-os` leg ended `result`, then the alert on the newest head.
fn alert_for_leg(tag: &str, result: &str) -> BTreeMap<String, String> {
    let needs = format!(
        r#"{{"changes":{{"result":"success"}},"test":{{"result":"success"}},"test-os":{{"result":"{result}"}},"test-system":{{"result":"success"}},"node-floor":{{"result":"success"}},"msrv":{{"result":"success"}},"ci-green":{{"result":"{}"}}}}"#,
        if result == "success" {
            "success"
        } else {
            "failure"
        }
    );
    let rec = Command::new("bash")
        .arg(root().join("scripts/ci/suite-record.sh"))
        .env("NEEDS", needs)
        .env("QUEUE_PASSED", "[]")
        .env("TEST_LINUX", r#"["ubuntu-latest"]"#)
        .env("TEST_OTHER", r#"["windows-latest","macos-latest"]"#)
        .output()
        .unwrap();
    assert!(
        rec.status.success(),
        "{}",
        String::from_utf8_lossy(&rec.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&rec.stdout).unwrap();
    let fx = Fx::new(tag, A);
    fx.run(
        A,
        v["conclusion"].as_str().unwrap(),
        v["failing"].as_str().unwrap(),
    )
}

#[test]
fn a_cancelled_or_abandoned_os_leg_in_the_record_alerts_end_to_end() {
    for result in ["failure", "cancelled", "abandoned"] {
        let out = alert_for_leg(&format!("e2e-{result}"), result);
        assert_eq!(out["state"], "failing", "{result}: {out:?}");
        assert!(
            out["note"].contains(&format!("Test suite (windows/macos) {result}")),
            "{result}: {out:?}"
        );
    }
    assert_eq!(
        alert_for_leg("e2e-green", "success")["gate"],
        "",
        "a green record makes no first comment"
    );
}

// ---- the workflow's limits -------------------------------------------------------------------------------

fn workflow() -> String {
    std::fs::read_to_string(root().join(".github/workflows/ci.yml")).expect("read ci.yml")
}

/// The text of one top-level job of ci.yml (to the next job or comment block).
fn job(text: &str, name: &str) -> String {
    let header = format!("\n  {name}:\n");
    let at = text
        .find(&header)
        .unwrap_or_else(|| panic!("no job {name}"))
        + header.len();
    let rest = &text[at..];
    let end = rest
        .find("\n  # ----")
        .into_iter()
        .chain(rest.find("\n\n  ").filter(|_| true))
        .min()
        .unwrap_or(rest.len());
    rest[..end].to_string()
}

#[test]
fn the_alert_jobs_run_on_the_push_run_of_main_and_only_the_call_of_the_sink_writes() {
    let text = workflow();
    let decide = job(&text, "suite-alert");
    assert!(
        decide.contains("github.event_name == 'push' && github.ref == 'refs/heads/main'"),
        "{decide}"
    );
    assert!(decide.contains("needs: suite-record"), "{decide}");
    assert!(decide.contains("issues: read"), "{decide}");
    assert!(
        !decide.contains(": write"),
        "the decide job must not write:\n{decide}"
    );
    assert!(decide.contains("persist-credentials: false"), "{decide}");
    // The values reach the script through `env:` only, never inside a `run:` block.
    for line in decide
        .lines()
        .filter(|l| l.trim_start().starts_with("run:"))
    {
        assert!(!line.contains("${{"), "{line}");
    }
    let report = job(&text, "suite-alert-report");
    assert!(
        report.contains("uses: ./.github/workflows/ci-health.yml"),
        "{report}"
    );
    assert!(
        report.contains("issues: write") && report.contains("contents: read"),
        "{report}"
    );
    assert_eq!(report.matches(": write").count(), 1, "{report}");
    assert!(
        report.contains("needs.suite-alert.outputs.gate != ''"),
        "{report}"
    );
    assert!(
        text.contains("EXEMPT=\"coverage promote ci-green nightly-report suite-record suite-alert suite-alert-report\""),
        "the alert jobs report the record, so ci-green's audit exempts them"
    );
}

#[test]
fn the_record_job_hands_its_conclusion_and_legs_to_the_alert() {
    let record = job(&workflow(), "suite-record");
    assert!(
        record.contains("conclusion: ${{ steps.record.outputs.conclusion }}"),
        "{record}"
    );
    assert!(
        record.contains("failing: ${{ steps.record.outputs.failing }}"),
        "{record}"
    );
    assert!(record.contains("id: record"), "{record}");
}
