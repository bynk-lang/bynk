//! S3.3 (#4944): `scripts/ci/ci-sweep-scan.sh`, the scanning half of the CI sweep that `due.yml` now runs on
//! every push to `main`. A stub `gh` answers the lookups from fixtures, so each case a real sweep meets is
//! exercised: a head with no run past the grace period is reported with the `/ci` hint; a young head, a head
//! that has a run, a fork and a stale or superseded queue group are not.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const NOW: &str = "1796288400"; // 2026-12-03T09:00:00Z
const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const Q: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/ci/ci-sweep-scan.sh")
}

fn have_jq() -> bool {
    let ok = Command::new("jq").arg("--version").output().is_ok();
    assert!(ok || !cfg!(target_os = "linux"), "jq is required");
    ok
}

struct Fixture<'a> {
    prs: &'a str,
    /// SHAs that have a ci.yml run.
    with_run: &'a [&'a str],
    refs: &'a str,
    commit_date: &'a str,
    /// The queue entry's current head for the PR (empty: none / not open).
    queue_current: &'a str,
}

fn run(tag: &str, f: &Fixture) -> Option<(bool, String)> {
    if !have_jq() {
        return None;
    }
    let dir = std::env::temp_dir().join(format!("bynk-sweep-scan-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("prs.json"), f.prs).unwrap();
    std::fs::write(dir.join("refs.json"), f.refs).unwrap();
    std::fs::write(
        dir.join("commit.json"),
        format!(
            r#"{{"commit":{{"committer":{{"date":"{}"}}}}}}"#,
            f.commit_date
        ),
    )
    .unwrap();
    let cur = if f.queue_current.is_empty() {
        r#"{"data":{"repository":{"pullRequest":{"state":"OPEN","mergeQueueEntry":null}}}}"#
            .to_string()
    } else {
        format!(
            r#"{{"data":{{"repository":{{"pullRequest":{{"state":"OPEN","mergeQueueEntry":{{"headCommit":{{"oid":"{}"}}}}}}}}}}}}"#,
            f.queue_current
        )
    };
    std::fs::write(dir.join("graphql.json"), cur).unwrap();
    for s in f.with_run {
        std::fs::write(dir.join(format!("run-{s}")), "").unwrap();
    }
    let gh = dir.join("gh");
    std::fs::write(
        &gh,
        r#"#!/bin/sh
q=""; prev=""
for a in "$@"; do [ "$prev" = "--jq" ] && q=$a; prev=$a; done
if [ "$1 $2" = "pr list" ]; then jq -r "$q" "$STUB_DIR/prs.json"; exit 0; fi
[ "$1" = api ] || exit 9
case "$2" in
  repos/o/r/actions/workflows/ci.yml/runs*)
    sha=${2#*head_sha=}; sha=${sha%%&*}
    if [ -e "$STUB_DIR/run-$sha" ]; then echo 1; else echo 0; fi ;;
  repos/o/r/git/matching-refs/*) jq -r "$q" "$STUB_DIR/refs.json" ;;
  repos/o/r/commits/*) jq -r "$q" "$STUB_DIR/commit.json" ;;
  graphql) jq -r "$q" "$STUB_DIR/graphql.json" ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    let out = Command::new("bash")
        .arg(script())
        .env("PATH", path)
        .env("STUB_DIR", &dir)
        .env("GH_REPO", "o/r")
        .env("PR_GRACE_MIN", "45")
        .env("GROUP_GRACE_MIN", "20")
        .env("SWEEP_NOW", NOW)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    Some((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    ))
}

fn pr(number: u32, sha: &str, updated: &str, fork: bool) -> String {
    format!(
        r#"{{"number":{number},"headRefOid":"{sha}","updatedAt":"{updated}","isCrossRepository":{fork}}}"#
    )
}

const OLD: &str = "2026-12-03T07:00:00Z"; // 120 min before NOW
const YOUNG: &str = "2026-12-03T08:50:00Z"; // 10 min before NOW, inside both grace periods

fn fixture<'a>(prs: &'a str) -> Fixture<'a> {
    Fixture {
        prs,
        with_run: &[],
        refs: "[]",
        commit_date: OLD,
        queue_current: "",
    }
}

#[test]
fn an_old_head_with_no_run_is_reported_with_the_ci_hint() {
    let prs = format!("[{}]", pr(7, A, OLD, false));
    let Some((ok, out)) = run("old", &fixture(&prs)) else {
        return;
    };
    assert!(ok, "{out}");
    assert!(out.contains("PR #7") && out.contains(A), "{out}");
    assert!(out.contains("`/ci`"), "points at the command: {out}");
    assert!(out.contains(&format!("<!-- ci-sweep:{A} -->")), "{out}");
}

#[test]
fn a_young_head_a_head_with_a_run_and_a_fork_are_not_reported() {
    let prs = format!(
        "[{},{},{}]",
        pr(1, A, YOUNG, false),
        pr(2, B, OLD, false),
        pr(3, Q, OLD, true)
    );
    let f = Fixture {
        with_run: &[B],
        ..fixture(&prs)
    };
    let Some((ok, out)) = run("skips", &f) else {
        return;
    };
    assert!(ok && out.trim().is_empty(), "{out}");
}

#[test]
fn a_current_queue_group_with_no_run_is_reported() {
    let refs = format!(
        r#"[{{"ref":"refs/heads/gh-readonly-queue/main/pr-9-{Q}","object":{{"sha":"{Q}"}}}}]"#
    );
    let f = Fixture {
        refs: &refs,
        queue_current: Q,
        ..fixture("[]")
    };
    let Some((ok, out)) = run("group", &f) else {
        return;
    };
    assert!(ok, "{out}");
    assert!(
        out.contains("Merge queue: PR #9") && out.contains(Q),
        "{out}"
    );
}

#[test]
fn a_superseded_young_or_running_queue_group_is_not_reported() {
    let refs = format!(
        r#"[{{"ref":"refs/heads/gh-readonly-queue/main/pr-9-{Q}","object":{{"sha":"{Q}"}}}}]"#
    );
    // Not the PR's current entry.
    let f = Fixture {
        refs: &refs,
        queue_current: A,
        ..fixture("[]")
    };
    let Some((ok, out)) = run("superseded", &f) else {
        return;
    };
    assert!(ok && out.trim().is_empty(), "{out}");
    // Younger than the grace period.
    let f = Fixture {
        refs: &refs,
        queue_current: Q,
        commit_date: YOUNG,
        ..fixture("[]")
    };
    let Some((ok, out)) = run("younggroup", &f) else {
        return;
    };
    assert!(ok && out.trim().is_empty(), "{out}");
    // Has a run.
    let f = Fixture {
        refs: &refs,
        queue_current: Q,
        with_run: &[Q],
        ..fixture("[]")
    };
    let Some((ok, out)) = run("grouprun", &f) else {
        return;
    };
    assert!(ok && out.trim().is_empty(), "{out}");
}

#[test]
fn the_scan_only_reads() {
    // The stub exits 9 on anything but the read calls it knows (a write would be `unexpected`).
    let prs = format!("[{}]", pr(7, A, OLD, false));
    let Some((ok, out)) = run("readonly", &fixture(&prs)) else {
        return;
    };
    assert!(ok && !out.contains("unexpected"), "{out}");
}

#[test]
fn a_timestamp_with_fractional_seconds_is_read() {
    // GitHub sends whole seconds today; the scan's `epoch` also accepts a fraction rather than failing on one.
    let prs = format!("[{}]", pr(7, A, "2026-12-03T07:00:00.123Z", false));
    let Some((ok, out)) = run("fraction", &fixture(&prs)) else {
        return;
    };
    assert!(ok, "{out}");
    assert!(out.contains("PR #7") && out.contains(A), "{out}");
}

#[test]
fn an_unreadable_timestamp_fails_the_scan_and_reports_nothing() {
    // Never a silent age of zero (or of `now`): a timestamp jq cannot read stops the scan.
    let prs = format!("[{}]", pr(7, A, "not-a-date", false));
    let Some((ok, out)) = run("garbage", &fixture(&prs)) else {
        return;
    };
    assert!(!ok, "the scan must fail: {out}");
    assert!(!out.contains("PR #7"), "nothing is reported: {out}");
}
