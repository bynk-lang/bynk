//! S3.3 (#4944): `scripts/ci/ci-command.sh`, the `/ci` command. A write-capable token runs on
//! `issue_comment`, so the authorisation is tested here against a stub `gh`: only a repository writer's
//! exact `/ci`, freshly created and re-read from the API, on an open same-repository pull request whose
//! head has no run, starts anything; every API error fails CLOSED; a denied commenter is told nothing.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/ci/ci-command.sh")
}

fn have_jq() -> bool {
    let ok = Command::new("jq").arg("--version").output().is_ok();
    assert!(ok || !cfg!(target_os = "linux"), "jq is required");
    ok
}

#[derive(Clone)]
struct Case {
    body: String,
    commenter: String,
    user_type: String,
    created: String,
    updated: String,
    issue_url_number: String,
    role: String,
    state: String,
    head_repo: Option<String>,
    head_ref: String,
    runs: String,
    /// Dispatched runs of the head that failed (a guard refusal, say).
    failed_dispatch: usize,
    /// Names of fixtures whose API call errors: comment, perm, pr, runs.
    errors: Vec<&'static str>,
}

impl Case {
    fn ok() -> Self {
        Case {
            body: "/ci".into(),
            commenter: "alice".into(),
            user_type: "User".into(),
            created: "2026-12-03T10:00:00Z".into(),
            updated: "2026-12-03T10:00:00Z".into(),
            issue_url_number: "7".into(),
            role: "write".into(),
            state: "open".into(),
            head_repo: Some("o/r".into()),
            head_ref: "feature/x".into(),
            runs: "0".into(),
            failed_dispatch: 0,
            errors: vec![],
        }
    }
}

struct Outcome {
    success: bool,
    output: String,
    calls: String,
    /// What the script printed (stdout and stderr): the job log.
    log: String,
    dir: PathBuf,
}

impl Drop for Outcome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn setup(tag: &str, c: &Case) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-ci-command-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let jq = |args: &[&str], file: &str| {
        let out = Command::new("jq").arg("-n").args(args).output().unwrap();
        assert!(out.status.success());
        std::fs::write(dir.join(file), out.stdout).unwrap();
    };
    let issue_url = format!(
        "https://api.github.test/repos/o/r/issues/{}",
        c.issue_url_number
    );
    jq(
        &[
            "--arg",
            "b",
            &c.body,
            "--arg",
            "l",
            &c.commenter,
            "--arg",
            "t",
            &c.user_type,
            "--arg",
            "c",
            &c.created,
            "--arg",
            "u",
            &c.updated,
            "--arg",
            "i",
            &issue_url,
            "{body:$b,user:{login:$l,type:$t},created_at:$c,updated_at:$u,issue_url:$i}",
        ],
        "comment.json",
    );
    jq(&["--arg", "r", &c.role, "{role_name:$r}"], "perm.json");
    let repo = c.head_repo.clone().unwrap_or_default();
    jq(
        &[
            "--arg",
            "s",
            &c.state,
            "--arg",
            "r",
            &repo,
            "--arg",
            "f",
            &c.head_ref,
            "--arg",
            "h",
            SHA,
            "--argjson",
            "has",
            if c.head_repo.is_some() {
                "true"
            } else {
                "false"
            },
            "{state:$s,head:{sha:$h,ref:$f,repo:(if $has then {full_name:$r} else null end)}}",
        ],
        "pr.json",
    );
    jq(
        &[
            "--argjson",
            "n",
            &c.runs,
            "--argjson",
            "f",
            &c.failed_dispatch.to_string(),
            "{workflow_runs: ([range($n)|{event:\"pull_request\",conclusion:\"success\"}] + [range($f)|{event:\"workflow_dispatch\",conclusion:\"failure\"}])}",
        ],
        "runs.json",
    );
    for e in &c.errors {
        std::fs::write(dir.join(format!("err_{e}")), "").unwrap();
    }
    let gh = dir.join("gh");
    std::fs::write(
        &gh,
        r#"#!/bin/sh
if [ "$1" = workflow ]; then printf 'workflow %s\n' "$*" >> "$STUB_DIR/calls.log"; exit 0; fi
[ "$1" = api ] || exit 9
case "$2" in
  repos/o/r/issues/comments/*) f=comment ;;
  repos/o/r/collaborators/*/permission) f=perm ;;
  repos/o/r/pulls/*) f=pr ;;
  repos/o/r/actions/workflows/ci.yml/runs*) f=runs ;;
  repos/o/r/issues/*/comments) [ -e "$STUB_DIR/err_reply" ] && { echo "boom" >&2; exit 1; }; printf 'comment %s\n' "$*" >> "$STUB_DIR/calls.log"; exit 0 ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
esac
[ -e "$STUB_DIR/err_$f" ] && { echo "boom" >&2; exit 1; }
q=""; prev=""
for a in "$@"; do [ "$prev" = "--jq" ] && q=$a; prev=$a; done
if [ -n "$q" ]; then jq -r "$q" "$STUB_DIR/$f.json"; else cat "$STUB_DIR/$f.json"; fi
"#,
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn exec(dir: PathBuf, args: &[&str], envs: &[(&str, &str)]) -> Outcome {
    let output = dir.join("output.txt");
    std::fs::write(&output, "").unwrap();
    let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    let mut cmd = Command::new("bash");
    cmd.arg(script())
        .args(args)
        .current_dir(&dir)
        .env("PATH", path)
        .env("STUB_DIR", &dir)
        .env("GH_TOKEN", "x")
        .env("REPO", "o/r")
        .env("GITHUB_OUTPUT", &output);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    Outcome {
        success: out.status.success(),
        output: std::fs::read_to_string(&output).unwrap(),
        calls: std::fs::read_to_string(dir.join("calls.log")).unwrap_or_default(),
        log: format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        dir,
    }
}

fn check(tag: &str, c: &Case) -> Option<Outcome> {
    if !have_jq() {
        return None;
    }
    let dir = setup(tag, c);
    Some(exec(
        dir,
        &["check"],
        &[
            ("COMMENT_ID", "99"),
            ("ACTOR", &c.commenter),
            ("ISSUE_NUMBER", "7"),
        ],
    ))
}

fn approved(o: &Outcome) -> bool {
    o.output.contains("ok=true")
}

#[test]
fn a_writer_may_use_it() {
    for (i, role) in ["admin", "maintain", "write"].iter().enumerate() {
        let mut c = Case::ok();
        c.role = (*role).into();
        let Some(o) = check(&format!("role{i}"), &c) else {
            return;
        };
        assert!(o.success && approved(&o), "{role}: {}", o.output);
        assert!(o.output.contains(&format!("sha={SHA}")) && o.output.contains("pr=7"));
        assert!(o.output.contains("ref=feature/x"));
        assert!(
            o.calls.is_empty(),
            "check writes nothing when it approves: {}",
            o.calls
        );
    }
}

#[test]
fn everyone_else_is_denied_and_told_nothing() {
    for (i, role) in ["read", "triage", "none", "", "deployer"]
        .iter()
        .enumerate()
    {
        let mut c = Case::ok();
        c.role = (*role).into();
        let Some(o) = check(&format!("deny{i}"), &c) else {
            return;
        };
        assert!(!approved(&o), "{role:?} must be denied");
        assert!(
            o.calls.is_empty(),
            "a denied commenter gets no reply: {}",
            o.calls
        );
    }
}

#[test]
fn a_bot_is_denied() {
    let mut c = Case::ok();
    c.user_type = "Bot".into();
    let Some(o) = check("bot", &c) else { return };
    assert!(!approved(&o) && o.calls.is_empty());
}

#[test]
fn only_the_exact_command_counts() {
    for (i, (body, want)) in [
        ("/ci", true),
        (" /ci ", true),
        ("\n/ci\r\n", true),
        ("/CI", false),
        ("/ci now", false),
        ("/cifoo", false),
        ("/ci\n/ci", false),
        ("please /ci", false),
        ("/ci; touch pwned", false),
        ("$(touch pwned)/ci", false),
        ("`touch pwned` /ci", false),
        ("", false),
    ]
    .iter()
    .enumerate()
    {
        let mut c = Case::ok();
        c.body = (*body).into();
        let Some(o) = check(&format!("body{i}"), &c) else {
            return;
        };
        assert_eq!(approved(&o), *want, "{body:?}: {}", o.output);
        assert!(!o.dir.join("pwned").exists(), "{body:?} ran something");
    }
}

#[test]
fn an_edited_comment_is_denied() {
    let mut c = Case::ok();
    c.updated = "2026-12-03T10:05:00Z".into();
    let Some(o) = check("edited", &c) else { return };
    assert!(!approved(&o) && o.calls.is_empty());
}

#[test]
fn the_commenter_and_pull_request_must_match_the_event() {
    let mut c = Case::ok();
    c.commenter = "mallory".into();
    let Some(o) = ({
        // The event names "alice" but the API's comment is by mallory.
        let dir = setup("actor", &c);
        Some(exec(
            dir,
            &["check"],
            &[
                ("COMMENT_ID", "99"),
                ("ACTOR", "alice"),
                ("ISSUE_NUMBER", "7"),
            ],
        ))
    }) else {
        return;
    };
    assert!(!approved(&o));
    let mut c = Case::ok();
    c.issue_url_number = "8".into();
    let Some(o) = check("issue", &c) else { return };
    assert!(
        !approved(&o),
        "a comment on another issue is not this one's command"
    );
}

#[test]
fn an_api_error_fails_closed() {
    for e in ["comment", "perm", "pr", "runs"] {
        let mut c = Case::ok();
        c.errors = vec![e];
        let Some(o) = check(&format!("err-{e}"), &c) else {
            return;
        };
        assert!(!o.success, "{e}: an API error must fail the job");
        assert!(!approved(&o), "{e}: must not approve");
        // A refused token must say WHICH call it was, as an annotation, so the next 403 is unambiguous.
        let named = match e {
            "comment" => "read the comment",
            "perm" => "read the commenter's repository permission",
            "pr" => "read the pull request",
            _ => "list the head's ci.yml runs",
        };
        assert!(
            o.log
                .contains(&format!("::error::ci-command: {named} failed")),
            "{e}: the failing call is named: {}",
            o.log
        );
    }
}

#[test]
fn a_failed_reply_names_itself_and_fails_closed() {
    // A fork gets a reply; the reply call is refused (as a token without the right scope would be).
    let mut c = Case::ok();
    c.head_repo = Some("fork/r".into());
    c.errors = vec!["reply"];
    let Some(o) = check("replyerr", &c) else {
        return;
    };
    assert!(!o.success && !approved(&o), "{}", o.log);
    assert!(
        o.log
            .contains("::error::ci-command: reply on the pull request failed"),
        "{}",
        o.log
    );
}

#[test]
fn a_fork_a_closed_pull_request_and_a_head_with_a_run_are_refused_with_a_reply() {
    let mut c = Case::ok();
    c.head_repo = Some("fork/r".into());
    let Some(o) = check("fork", &c) else { return };
    assert!(!approved(&o) && o.calls.contains("fork"), "{}", o.calls);

    let mut c = Case::ok();
    c.head_repo = None;
    let Some(o) = check("deleted-fork", &c) else {
        return;
    };
    assert!(!approved(&o), "a null head repo is a fork");

    let mut c = Case::ok();
    c.state = "closed".into();
    let Some(o) = check("closed", &c) else { return };
    assert!(!approved(&o) && o.calls.contains("not open"), "{}", o.calls);

    let mut c = Case::ok();
    c.runs = "2".into();
    let Some(o) = check("hasrun", &c) else { return };
    assert!(
        !approved(&o) && o.calls.contains("already has a"),
        "{}",
        o.calls
    );
}

#[test]
fn a_failed_dispatch_run_does_not_block_another_command() {
    // The guard refused a dispatch (the branch moved): re-running it fails again, so `/ci` must start anew.
    let mut c = Case::ok();
    c.failed_dispatch = 2;
    let Some(o) = check("faileddispatch", &c) else {
        return;
    };
    assert!(approved(&o), "{}", o.output);
    // ...but a failed run of any other event still counts, and so does a live dispatch (n = 1 here).
    let mut c = Case::ok();
    c.runs = "1".into();
    c.failed_dispatch = 2;
    let Some(o) = check("livepluseds", &c) else {
        return;
    };
    assert!(
        !approved(&o) && o.calls.contains("already has a"),
        "{}",
        o.calls
    );
}

#[test]
fn a_dispatch_the_branch_cannot_take_is_reported_on_the_pull_request() {
    if !have_jq() {
        return;
    }
    let dir = setup("d-fail", &Case::ok());
    std::fs::write(dir.join("gh-fail"), "").unwrap();
    // A `gh` whose `workflow run` fails (422: the branch's ci.yml has no workflow_dispatch).
    let stub = dir.join("gh");
    let body = std::fs::read_to_string(&stub).unwrap().replacen(
        "if [ \"$1\" = workflow ]; then printf 'workflow %s\\n' \"$*\" >> \"$STUB_DIR/calls.log\"; exit 0; fi",
        "if [ \"$1\" = workflow ]; then echo 'HTTP 422' >&2; exit 1; fi",
        1,
    );
    std::fs::write(&stub, body).unwrap();
    let o = exec(
        dir,
        &["dispatch"],
        &[
            ("PR", "7"),
            ("ISSUE_NUMBER", "7"),
            ("SHA", SHA),
            ("REF", "old"),
        ],
    );
    assert!(!o.success, "the job must fail");
    assert!(
        o.log.contains("::error::ci-command: start ci.yml failed"),
        "the failed start is named: {}",
        o.log
    );
    assert!(
        o.calls.contains("predates"),
        "the writer is told why: {}",
        o.calls
    );
}

#[test]
fn a_failed_dispatch_is_named_even_when_its_reply_is_refused() {
    if !have_jq() {
        return;
    }
    let dir = setup("d-fail-noreply", &Case::ok());
    std::fs::write(dir.join("err_reply"), "").unwrap();
    let stub = dir.join("gh");
    let body = std::fs::read_to_string(&stub).unwrap().replacen(
        "if [ \"$1\" = workflow ]; then printf 'workflow %s\\n' \"$*\" >> \"$STUB_DIR/calls.log\"; exit 0; fi",
        "if [ \"$1\" = workflow ]; then echo 'HTTP 422' >&2; exit 1; fi",
        1,
    );
    std::fs::write(&stub, body).unwrap();
    let o = exec(
        dir,
        &["dispatch"],
        &[
            ("PR", "7"),
            ("ISSUE_NUMBER", "7"),
            ("SHA", SHA),
            ("REF", "old"),
        ],
    );
    assert!(!o.success, "the job must fail");
    // The start's failure is named before the reply is tried, so a refused reply cannot hide it.
    for named in ["start ci.yml failed", "reply on the pull request failed"] {
        assert!(
            o.log.contains(&format!("::error::ci-command: {named}")),
            "{named}: {}",
            o.log
        );
    }
}

#[test]
fn a_branch_name_that_is_not_a_plain_ref_is_refused() {
    for (i, r) in ["--upload-pack=x", "a..b", "a b", "a;b", "$(x)"]
        .iter()
        .enumerate()
    {
        let mut c = Case::ok();
        c.head_ref = (*r).into();
        let Some(o) = check(&format!("ref{i}"), &c) else {
            return;
        };
        assert!(!approved(&o), "{r:?}");
    }
}

fn dispatch(tag: &str, pr: &str, issue: &str, sha: &str, r#ref: &str) -> Option<Outcome> {
    if !have_jq() {
        return None;
    }
    let dir = setup(tag, &Case::ok());
    Some(exec(
        dir,
        &["dispatch"],
        &[
            ("PR", pr),
            ("ISSUE_NUMBER", issue),
            ("SHA", sha),
            ("REF", r#ref),
        ],
    ))
}

#[test]
fn dispatch_starts_ci_for_exactly_the_approved_commit() {
    let Some(o) = dispatch("d-ok", "7", "7", SHA, "feature/x") else {
        return;
    };
    assert!(o.success, "{}", o.calls);
    assert!(
        o.calls.contains(&format!(
            "workflow run ci.yml --repo o/r --ref feature/x -f pr=7 -f sha={SHA}"
        )),
        "{}",
        o.calls
    );
}

#[test]
fn dispatch_refuses_bad_values_and_starts_nothing() {
    for (i, (pr, issue, sha, r)) in [
        ("7", "8", SHA, "x"),
        ("07", "07", SHA, "x"),
        ("7", "7", "abc", "x"),
        ("7", "7", "0123456789ABCDEF0123456789ABCDEF01234567", "x"),
        ("7", "7", SHA, "--x"),
        ("7", "7", SHA, "a..b"),
        ("7", "7", SHA, "a b"),
    ]
    .iter()
    .enumerate()
    {
        let Some(o) = dispatch(&format!("d-bad{i}"), pr, issue, sha, r) else {
            return;
        };
        assert!(!o.success, "case {i} should fail");
        assert!(!o.calls.contains("workflow run"), "case {i} started a run");
    }
}
