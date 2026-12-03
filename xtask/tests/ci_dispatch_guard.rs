//! S3.3 (#4944): `scripts/ci/dispatch-guard.sh`, the first check of a dispatched `ci.yml` run, refuses
//! to let a run report checks for any commit but the one it was asked for. A real git checkout and a
//! stub `gh` answer the script, so each refusal is exercised, including the ones a real run only meets
//! when something is wrong: a different commit checked out, a moved head, a fork, a closed pull request,
//! an API error (which fails CLOSED).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const MERGE_BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/ci/dispatch-guard.sh")
}

fn have(tool: &str) -> bool {
    let ok = Command::new(tool).arg("--version").output().is_ok();
    assert!(ok || !cfg!(target_os = "linux"), "{tool} is required");
    ok
}

struct Sandbox {
    dir: PathBuf,
    head: String,
    other: String,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A checkout at `head` (a second commit, `other`, exists on a side branch), and a stub `gh`.
fn sandbox(tag: &str) -> Option<Sandbox> {
    if !have("jq") || !have("git") {
        return None;
    }
    let dir =
        std::env::temp_dir().join(format!("bynk-dispatch-guard-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "work"]);
    std::fs::write(dir.join("a"), "1").unwrap();
    git(&dir, &["add", "a"]);
    git(&dir, &["commit", "-q", "-m", "one"]);
    git(&dir, &["branch", "side"]);
    git(&dir, &["checkout", "-q", "side"]);
    std::fs::write(dir.join("a"), "2").unwrap();
    git(&dir, &["commit", "-q", "-am", "two"]);
    let other = git(&dir, &["rev-parse", "HEAD"]);
    git(&dir, &["checkout", "-q", "work"]);
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let gh = dir.join("bin-gh");
    std::fs::create_dir_all(&gh).unwrap();
    let stub = gh.join("gh");
    std::fs::write(
        &stub,
        r#"#!/bin/sh
[ -e "$STUB_DIR/api_error" ] && { echo "boom" >&2; exit 1; }
[ "$1" = api ] || exit 9
case "$2" in repos/o/r/compare/*) f=compare.json ;; *) f=pr.json ;; esac
q=""; prev=""
for a in "$@"; do [ "$prev" = "--jq" ] && q=$a; prev=$a; done
if [ -n "$q" ]; then jq -r "$q" "$STUB_DIR/$f"; else cat "$STUB_DIR/$f"; fi
"#,
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    Some(Sandbox { dir, head, other })
}

struct Case<'a> {
    pr: &'a str,
    wanted: &'a str,
    state: &'a str,
    pr_head: &'a str,
    repo: Option<&'a str>,
    draft: bool,
    api_error: bool,
    merge_base: &'a str,
}

/// Returns (success, GITHUB_OUTPUT contents, stderr+stdout).
fn run(sb: &Sandbox, c: &Case) -> (bool, String, String) {
    let repo = c
        .repo
        .map_or("null".to_string(), |r| format!("{{\"full_name\":\"{r}\"}}"));
    std::fs::write(
        sb.dir.join("pr.json"),
        format!(
            "{{\"state\":\"{}\",\"draft\":{},\"head\":{{\"sha\":\"{}\",\"repo\":{repo}}},\"base\":{{\"sha\":\"{}\"}}}}",
            c.state, c.draft, c.pr_head, sb.other
        ),
    )
    .unwrap();
    std::fs::write(
        sb.dir.join("compare.json"),
        format!("{{\"merge_base_commit\":{{\"sha\":\"{}\"}}}}", c.merge_base),
    )
    .unwrap();
    let _ = std::fs::remove_file(sb.dir.join("api_error"));
    if c.api_error {
        std::fs::write(sb.dir.join("api_error"), "").unwrap();
    }
    let output = sb.dir.join("output.txt");
    let _ = std::fs::remove_file(&output);
    std::fs::write(&output, "").unwrap();
    let path = format!(
        "{}:{}",
        sb.dir.join("bin-gh").display(),
        std::env::var("PATH").unwrap()
    );
    let out = Command::new("bash")
        .arg(script())
        .current_dir(&sb.dir)
        .env("PATH", path)
        .env("STUB_DIR", &sb.dir)
        .env("GH_TOKEN", "x")
        .env("REPO", "o/r")
        .env("PR", c.pr)
        .env("WANTED_SHA", c.wanted)
        .env("GITHUB_OUTPUT", &output)
        .output()
        .unwrap();
    (
        out.status.success(),
        std::fs::read_to_string(&output).unwrap(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

fn ok_case<'a>(sb: &'a Sandbox) -> Case<'a> {
    Case {
        pr: "12",
        wanted: &sb.head,
        state: "open",
        pr_head: &sb.head,
        repo: Some("o/r"),
        draft: false,
        api_error: false,
        merge_base: MERGE_BASE,
    }
}

#[test]
fn the_commit_it_was_asked_for_is_let_through_with_the_pull_requests_facts() {
    let Some(sb) = sandbox("ok") else { return };
    let (ok, output, log) = run(&sb, &ok_case(&sb));
    assert!(ok, "{log}");
    assert!(
        output.contains("draft=false") && output.contains(&format!("base={MERGE_BASE}")),
        "{output}"
    );
    let (ok, output, log) = run(
        &sb,
        &Case {
            draft: true,
            ..ok_case(&sb)
        },
    );
    assert!(ok, "{log}");
    assert!(output.contains("draft=true"), "{output}");
}

#[test]
fn a_run_on_another_commit_than_the_one_asked_for_fails_at_once() {
    let Some(sb) = sandbox("sha") else { return };
    // The checkout is `head`; the run was asked for `other`.
    let (ok, output, log) = run(
        &sb,
        &Case {
            wanted: &sb.other,
            pr_head: &sb.other,
            ..ok_case(&sb)
        },
    );
    assert!(!ok && output.is_empty(), "{log}");
    assert!(log.contains("not the commit it was asked for"), "{log}");
}

#[test]
fn a_commit_that_is_not_a_full_lowercase_id_is_refused() {
    let Some(sb) = sandbox("hex") else { return };
    for wanted in [
        "",
        "HEAD",
        &sb.head[..12],
        &sb.head.to_uppercase(),
        &format!("{} ", sb.head),
        &format!("{}\n", sb.head),
        "$(touch pwned)",
    ] {
        let (ok, _, log) = run(
            &sb,
            &Case {
                wanted,
                ..ok_case(&sb)
            },
        );
        assert!(!ok, "{wanted:?} was let through: {log}");
    }
    assert!(!sb.dir.join("pwned").exists());
}

#[test]
fn a_pull_request_number_that_is_not_plain_is_refused() {
    let Some(sb) = sandbox("pr") else { return };
    for pr in ["", "0", "012", "1x", "-1", "1 2", "../1", "1;id"] {
        let (ok, _, log) = run(&sb, &Case { pr, ..ok_case(&sb) });
        assert!(!ok, "{pr:?} was let through: {log}");
    }
}

#[test]
fn a_pull_request_that_is_not_open_or_has_moved_or_is_a_fork_is_refused() {
    let Some(sb) = sandbox("pr-state") else {
        return;
    };
    let closed = Case {
        state: "closed",
        ..ok_case(&sb)
    };
    let (ok, _, log) = run(&sb, &closed);
    assert!(!ok && log.contains("not open"), "{log}");
    // Its head moved on since the dispatch.
    let moved = Case {
        pr_head: &sb.other,
        ..ok_case(&sb)
    };
    let (ok, _, log) = run(&sb, &moved);
    assert!(!ok && log.contains("head is"), "{log}");
    // A fork's head, and a deleted head repository (`null`).
    for repo in [Some("someone/r"), None] {
        let (ok, _, log) = run(
            &sb,
            &Case {
                repo,
                ..ok_case(&sb)
            },
        );
        assert!(
            !ok && log.contains("not from this repository"),
            "{repo:?}: {log}"
        );
    }
}

#[test]
fn an_api_error_fails_closed() {
    let Some(sb) = sandbox("api") else { return };
    let (ok, output, log) = run(
        &sb,
        &Case {
            api_error: true,
            ..ok_case(&sb)
        },
    );
    assert!(!ok && output.is_empty(), "{log}");
    assert!(log.contains("cannot read pull request"), "{log}");
}

#[test]
fn the_base_is_where_the_branch_forked_not_the_bases_tip() {
    let Some(sb) = sandbox("mb") else { return };
    // The PR's base tip is `other`; the base revision the checks compare against is the merge base.
    let (ok, output, log) = run(&sb, &ok_case(&sb));
    assert!(ok, "{log}");
    assert!(!output.contains(&format!("base={}", sb.other)), "{output}");
    assert!(output.contains(&format!("base={MERGE_BASE}")), "{output}");
    for bad in ["", "null", "xyz"] {
        let (ok, output, log) = run(
            &sb,
            &Case {
                merge_base: bad,
                ..ok_case(&sb)
            },
        );
        assert!(!ok && output.is_empty(), "{bad:?}: {log}");
    }
}
