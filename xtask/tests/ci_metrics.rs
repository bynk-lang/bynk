//! #4826 (S0.1, CI/CD redesign D11): `scripts/ci/ci-metrics.sh` builds one row per completed `CI`
//! run and writes it to an orphan `ci-metrics` branch. A stub `gh` answers the API calls from
//! fixtures (one file per path), and a local bare repository stands in for the remote, so the paths
//! a real run takes only on the day (a failed queue run, a merge, a fork, a lost push race, hostile
//! strings in a branch name) are exercised here.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/ci/ci-metrics.sh")
}

fn have(tool: &str) -> bool {
    let ok = Command::new(tool).arg("--version").output().is_ok();
    assert!(
        ok || !cfg!(target_os = "linux"),
        "{tool} is required on Linux CI"
    );
    ok
}

/// The tools the script needs. On a machine without them the tests skip, as the other script tests do.
fn tools() -> bool {
    have("jq") && Command::new("git").arg("--version").output().is_ok() && have("unzip")
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A zip holding one stored (uncompressed) file: enough for `unzip -p`.
fn zip(name: &str, data: &[u8]) -> Vec<u8> {
    zip_files(&[(name, data)])
}

/// A zip of stored (uncompressed) files, as `upload-artifact` makes of several paths.
fn zip_files(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let crc = crc32(data);
        let len = u32::try_from(data.len()).unwrap();
        let nlen = u16::try_from(name.len()).unwrap();
        let offset = u32::try_from(out.len()).unwrap();
        for is_central in [false, true] {
            let buf: &mut Vec<u8> = if is_central { &mut central } else { &mut out };
            buf.extend(
                if is_central {
                    0x0201_4b50u32
                } else {
                    0x0403_4b50u32
                }
                .to_le_bytes(),
            );
            if is_central {
                buf.extend(20u16.to_le_bytes()); // made by
            }
            buf.extend(20u16.to_le_bytes()); // needed
            buf.extend(0u16.to_le_bytes()); // flags
            buf.extend(0u16.to_le_bytes()); // stored
            buf.extend(0u16.to_le_bytes()); // time
            buf.extend(0x5821u16.to_le_bytes()); // date: 2024-01-01
            buf.extend(crc.to_le_bytes());
            buf.extend(len.to_le_bytes());
            buf.extend(len.to_le_bytes());
            buf.extend(nlen.to_le_bytes());
            buf.extend(0u16.to_le_bytes()); // extra
            if is_central {
                buf.extend(0u16.to_le_bytes()); // comment
                buf.extend(0u16.to_le_bytes()); // disk
                buf.extend(0u16.to_le_bytes()); // internal attrs
                buf.extend(0u32.to_le_bytes()); // external attrs
                buf.extend(offset.to_le_bytes()); // local header offset
            }
            buf.extend(name.as_bytes());
            if !is_central {
                buf.extend(*data);
            }
        }
    }
    let cd = u32::try_from(out.len()).unwrap();
    let cd_len = u32::try_from(central.len()).unwrap();
    let n = u16::try_from(files.len()).unwrap();
    out.extend(central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]); // disks
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend(cd_len.to_le_bytes());
    out.extend(cd.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// A scratch directory with a stub `gh` answering `gh api [--paginate] <path>` from `api/<path>`.
struct Stub {
    dir: PathBuf,
}

impl Stub {
    fn new(tag: &str, fixtures: &BTreeMap<&str, Vec<u8>>) -> Self {
        let dir =
            std::env::temp_dir().join(format!("bynk-ci-metrics-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("api")).unwrap();
        for (path, body) in fixtures {
            std::fs::write(dir.join("api").join(path.replace('/', "_")), body).unwrap();
        }
        let gh = dir.join("gh");
        std::fs::write(
            &gh,
            r#"#!/bin/sh
[ "$1" = api ] || exit 2
shift
[ "$1" = --paginate ] && shift
path=${1%%\?*}
printf '%s\n' "$path" >> "$STUB_DIR/calls.log"
f="$STUB_DIR/api/$(printf '%s' "$path" | tr '/' '_')"
if [ -f "$f" ]; then cat "$f"; else echo "stub: no fixture for $path" >&2; exit 1; fi
"#,
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Stub { dir }
    }

    fn command(&self) -> Command {
        let mut c = Command::new("bash");
        c.arg(script())
            .env(
                "PATH",
                format!("{}:{}", self.dir.display(), std::env::var("PATH").unwrap()),
            )
            .env("STUB_DIR", &self.dir)
            .env("GH_REPO", "o/r")
            .current_dir(&self.dir);
        c
    }

    /// `command()` as run by a bash that has no `inherit_errexit` (macOS ships 3.2, where
    /// `shopt -s inherit_errexit` is an error): `shopt` answers that option as unknown. Bash 5's default
    /// does not pass errexit into command substitutions either, so this is the old bash's behaviour.
    fn command_without_inherit_errexit(&self) -> Command {
        let env_file = self.dir.join("old-bash-env.sh");
        std::fs::write(
            &env_file,
            "shopt() { if [ \"${2:-}\" = inherit_errexit ]; then echo \"shopt: inherit_errexit: invalid shell option name\" >&2; return 1; fi; builtin shopt \"$@\"; }\n",
        )
        .unwrap();
        let mut c = self.command();
        c.env("BASH_ENV", &env_file);
        c
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.dir.join("calls.log")).unwrap_or_default()
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn row_of(out: &Output) -> serde_json::Value {
    assert!(
        out.status.success(),
        "script failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(&out.stdout)))
}

fn run_json(id: u64, event: &str, branch: &str, conclusion: &str, extra: &str) -> Vec<u8> {
    format!(
        r#"{{"id":{id},"run_attempt":1,"event":"{event}","conclusion":"{conclusion}",
"head_branch":{branch},"head_sha":"abc","created_at":"2026-12-01T10:00:00Z",
"run_started_at":"2026-12-01T10:00:05Z","updated_at":"2026-12-01T10:10:05Z",
"repository":{{"full_name":"o/r"}},"head_repository":{{"full_name":"o/r"}},
"pull_requests":[]{extra}}}"#,
    )
    .into_bytes()
}

const JOBS: &str = r#"{"jobs":[
 {"name":"Test suite (ubuntu-latest)","conclusion":"failure","labels":["ubuntu-latest"],
  "created_at":"2026-12-01T10:00:10Z","started_at":"2026-12-01T10:00:12Z","completed_at":"2026-12-01T10:08:12Z"},
 {"name":"Test suite (windows-latest)","conclusion":"success","labels":["windows-latest"],
  "created_at":"2026-12-01T10:00:10Z","started_at":"2026-12-01T10:00:40Z","completed_at":"2026-12-01T10:02:40Z"},
 {"name":"Installer smoke","conclusion":"skipped","labels":[],
  "created_at":"2026-12-01T10:00:10Z","started_at":"2026-12-01T10:00:11Z","completed_at":"2026-12-01T10:00:10Z"}]}"#;

const JUNIT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="4">
<testsuite name="bynk" tests="4">
<testcase name="job::tests::a_killed_wrapper" classname="bynk" time="1.0">
<flakyFailure timestamp="t" time="1.0" type="test failure"><system-out>boom &gt; here</system-out></flakyFailure>
</testcase>
<testcase name="job::tests::fine" classname="bynk" time="0.1"/>
<testcase name="shared::bless" classname="bynk-tests" time="0.2">
<failure type="test failure">no</failure>
<rerunFailure type="test failure">no again</rerunFailure>
</testcase>
<testcase name="job::tests::twice" classname="bynk" time="0.3">
<flakyFailure type="test failure">x</flakyFailure><flakyFailure type="test failure">y</flakyFailure>
</testcase>
</testsuite></testsuites>"#;

fn artifacts(names: &[(u64, &str)]) -> Vec<u8> {
    let list: Vec<String> = names
        .iter()
        .map(|(id, name)| format!(r#"{{"id":{id},"name":"{name}","expired":false}}"#))
        .collect();
    format!(
        r#"{{"total_count":{},"artifacts":[{}]}}"#,
        list.len(),
        list.join(",")
    )
    .into_bytes()
}

#[test]
fn a_failed_queue_run_is_an_ejection_with_its_failing_jobs_and_tests() {
    if !tools() {
        return;
    }
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/7",
            run_json(
                7,
                "merge_group",
                r#""gh-readonly-queue/main/pr-77-abc""#,
                "failure",
                "",
            ),
        ),
        ("repos/o/r/actions/runs/7/jobs", JOBS.as_bytes().to_vec()),
        (
            "repos/o/r/actions/runs/7/artifacts",
            artifacts(&[(1, "nextest-junit-ubuntu-latest"), (2, "something-else")]),
        ),
        (
            "repos/o/r/actions/artifacts/1/zip",
            zip("target/nextest/ci/junit.xml", JUNIT.as_bytes()),
        ),
    ]);
    let stub = Stub::new("ejection", &fixtures);
    let row = row_of(&stub.command().args(["row", "7"]).output().unwrap());

    assert_eq!(row["run_id"], 7);
    assert_eq!(row["pr"], 77);
    assert_eq!(row["ejection"], true);
    assert_eq!(row["duration_s"], 600); // run_started_at to updated_at
    assert_eq!(
        row["failed_jobs"],
        serde_json::json!(["Test suite (ubuntu-latest)"])
    );
    let jobs = row["jobs"].as_array().unwrap();
    assert_eq!(jobs[0]["queue_s"], 2); // created_at to started_at
    assert_eq!(jobs[0]["duration_s"], 480);
    assert_eq!(jobs[0]["os"], "linux");
    assert_eq!(jobs[1]["os"], "windows");
    // Runner seconds count what ran: the skipped job adds nothing, and nothing is negative.
    assert_eq!(
        row["runner_s"],
        serde_json::json!({"linux": 480, "windows": 120})
    );
    // Only the nextest artifact was read.
    assert!(!stub.calls().contains("artifacts/2/zip"));
    let junit = &row["junit"];
    assert_eq!(junit["available"], true);
    assert_eq!(junit["testcases"], 4);
    assert_eq!(junit["flaky_tests"], 2);
    assert_eq!(junit["failed_tests"], 1);
    assert_eq!(junit["failed"][0]["test"], "bynk-tests shared::bless");
    let flaky = junit["flaky"].as_array().unwrap();
    let tries = |name: &str| {
        flaky
            .iter()
            .find(|f| f["test"] == name)
            .map(|f| f["tries"].clone())
    };
    assert_eq!(tries("bynk job::tests::a_killed_wrapper"), Some(1.into()));
    assert_eq!(tries("bynk job::tests::twice"), Some(2.into()));
}

#[test]
fn a_push_to_main_carries_the_merged_pull_requests_time_to_merge() {
    if !tools() {
        return;
    }
    let events = r#"[{"event":"labeled","created_at":"2026-12-01T09:00:00Z"},
{"event":"ready_for_review","created_at":"2026-12-01T09:20:00Z"},
{"event":"ready_for_review","created_at":"2026-12-01T09:40:00Z"}]"#;
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/8",
            run_json(8, "push", r#""main""#, "cancelled", ""),
        ),
        ("repos/o/r/actions/runs/8/jobs", br#"{"jobs":[]}"#.to_vec()),
        ("repos/o/r/actions/runs/8/artifacts", artifacts(&[])),
        (
            "repos/o/r/commits/abc/pulls",
            br#"[{"number":4,"merged_at":null},{"number":5,"merged_at":"2026-12-01T10:30:00Z"}]"#.to_vec(),
        ),
        (
            "repos/o/r/pulls/5",
            br#"{"number":5,"created_at":"2026-12-01T09:00:00Z","merged_at":"2026-12-01T10:30:00Z"}"#.to_vec(),
        ),
        ("repos/o/r/issues/5/events", events.as_bytes().to_vec()),
    ]);
    let stub = Stub::new("merge", &fixtures);
    let row = row_of(&stub.command().args(["row", "8"]).output().unwrap());
    let merge = &row["merge"];
    assert_eq!(merge["number"], 5);
    assert_eq!(merge["ready_at"], "2026-12-01T09:40:00Z"); // the latest ready_for_review
    // Ready (09:40) to merged (10:30), not opened (09:00) to merged.
    assert_eq!(merge["time_to_merge_s"], 3000);
    assert_eq!(row["junit"]["available"], false);
}

#[test]
fn a_forks_run_is_recorded_without_downloading_its_artifacts() {
    if !tools() {
        return;
    }
    let mut run =
        String::from_utf8(run_json(9, "pull_request", r#""main""#, "success", "")).unwrap();
    run = run.replace(
        r#""head_repository":{"full_name":"o/r"}"#,
        r#""head_repository":{"full_name":"evil/r"}"#,
    );
    let fixtures = BTreeMap::from([
        ("repos/o/r/actions/runs/9", run.into_bytes()),
        ("repos/o/r/actions/runs/9/jobs", br#"{"jobs":[]}"#.to_vec()),
        (
            "repos/o/r/commits/abc/pulls",
            br#"[{"number":31}]"#.to_vec(),
        ),
    ]);
    let stub = Stub::new("fork", &fixtures);
    let row = row_of(&stub.command().args(["row", "9"]).output().unwrap());
    assert_eq!(row["fork"], true);
    assert_eq!(row["pr"], 31); // found through the commit when the run's own list is empty
    assert_eq!(row["junit"]["reason"], "fork");
    assert!(!stub.calls().contains("/artifacts"), "{}", stub.calls());
}

#[test]
fn an_unreadable_artifact_is_reported_not_counted_as_zero_flaky() {
    if !tools() {
        return;
    }
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/10",
            run_json(10, "pull_request", r#""x""#, "success", ""),
        ),
        ("repos/o/r/actions/runs/10/jobs", br#"{"jobs":[]}"#.to_vec()),
        (
            "repos/o/r/actions/runs/10/artifacts",
            artifacts(&[
                (1, "nextest-junit-system"),
                (2, "nextest-junit-windows-latest"),
            ]),
        ),
        ("repos/o/r/actions/artifacts/1/zip", b"not a zip".to_vec()),
        // A readable zip whose XML holds no testcase (a format this scanner does not know).
        (
            "repos/o/r/actions/artifacts/2/zip",
            zip("junit.xml", b"<testsuites><suite/></testsuites>"),
        ),
        ("repos/o/r/commits/abc/pulls", b"[]".to_vec()),
    ]);
    let stub = Stub::new("unreadable", &fixtures);
    let row = row_of(&stub.command().args(["row", "10"]).output().unwrap());
    assert_eq!(row["junit"]["available"], false);
    assert_eq!(row["junit"]["reason"], "unreadable");
    assert_eq!(
        row["junit"]["unreadable"],
        serde_json::json!(["nextest-junit-system", "nextest-junit-windows-latest"])
    );
}

#[test]
fn a_partial_read_names_the_artifacts_it_could_not_read() {
    if !tools() {
        return;
    }
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/13",
            run_json(13, "pull_request", r#""x""#, "success", ""),
        ),
        ("repos/o/r/actions/runs/13/jobs", br#"{"jobs":[]}"#.to_vec()),
        (
            "repos/o/r/actions/runs/13/artifacts",
            artifacts(&[
                (1, "nextest-junit-ubuntu-latest"),
                (2, "nextest-junit-windows-latest"),
            ]),
        ),
        (
            "repos/o/r/actions/artifacts/1/zip",
            zip("junit.xml", JUNIT.as_bytes()),
        ),
        ("repos/o/r/actions/artifacts/2/zip", b"not a zip".to_vec()),
        ("repos/o/r/commits/abc/pulls", b"[]".to_vec()),
    ]);
    let stub = Stub::new("partial", &fixtures);
    let row = row_of(&stub.command().args(["row", "13"]).output().unwrap());
    // The counts are the readable artifact's, and the gap is on the row.
    assert_eq!(row["junit"]["available"], true);
    assert_eq!(row["junit"]["flaky_tests"], 2);
    assert_eq!(
        row["junit"]["artifacts"],
        serde_json::json!(["nextest-junit-ubuntu-latest"])
    );
    assert_eq!(
        row["junit"]["unreadable"],
        serde_json::json!(["nextest-junit-windows-latest"])
    );
}

#[test]
fn a_failed_artifact_listing_has_its_own_reason() {
    if !tools() {
        return;
    }
    // No artifacts fixture: the listing call fails.
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/14",
            run_json(14, "pull_request", r#""x""#, "success", ""),
        ),
        ("repos/o/r/actions/runs/14/jobs", br#"{"jobs":[]}"#.to_vec()),
        ("repos/o/r/commits/abc/pulls", b"[]".to_vec()),
    ]);
    let stub = Stub::new("listfail", &fixtures);
    let row = row_of(&stub.command().args(["row", "14"]).output().unwrap());
    assert_eq!(row["junit"]["reason"], "listing failed");
}

#[test]
fn hostile_strings_from_the_run_stay_data() {
    if !tools() {
        return;
    }
    let branch = r#""$(touch pwned)`touch pwned2`\"; touch pwned3 #""#;
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/11",
            run_json(11, "pull_request", branch, "success", ""),
        ),
        ("repos/o/r/actions/runs/11/jobs", br#"{"jobs":[]}"#.to_vec()),
        ("repos/o/r/actions/runs/11/artifacts", artifacts(&[])),
        ("repos/o/r/commits/abc/pulls", b"[]".to_vec()),
    ]);
    let stub = Stub::new("hostile", &fixtures);
    let out = stub.command().args(["row", "11"]).output().unwrap();
    let row = row_of(&out);
    assert!(row["head_branch"].as_str().unwrap().contains("touch pwned"));
    for f in ["pwned", "pwned2", "pwned3"] {
        assert!(!stub.dir.join(f).exists(), "{f} was created");
    }
    // A run id that is not a number is refused before any request.
    let bad = stub
        .command()
        .args(["row", "1; touch pwned4"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(!stub.dir.join("pwned4").exists());
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn publish(stub: &Stub, remote: &Path, id: u64, conclusion: &str) -> Output {
    let file = stub.dir.join(format!("row-{id}-{conclusion}.json"));
    std::fs::write(
        &file,
        format!(r#"{{"run_id":{id},"event":"pull_request","conclusion":"{conclusion}"}}"#),
    )
    .unwrap();
    stub.command()
        .args(["publish"])
        .arg(&file)
        .env("METRICS_REMOTE", remote)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

#[test]
fn the_first_publish_creates_an_orphan_branch_and_later_ones_add_files() {
    if !tools() {
        return;
    }
    let stub = Stub::new("publish", &BTreeMap::new());
    let remote = stub.dir.join("remote.git");
    git(
        &stub.dir,
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );

    let first = publish(&stub, &remote, 1, "success");
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let second = publish(&stub, &remote, 2, "failure");
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    // A re-run of run 1 replaces its file and adds no second one.
    let rerun = publish(&stub, &remote, 1, "failure");
    assert!(
        rerun.status.success(),
        "{}",
        String::from_utf8_lossy(&rerun.stderr)
    );

    let tree = git(&remote, &["ls-tree", "-r", "--name-only", "ci-metrics"]);
    assert_eq!(
        tree.lines().collect::<Vec<_>>(),
        ["README.md", "runs/1.json", "runs/2.json"]
    );
    assert!(
        git(&remote, &["show", "ci-metrics:runs/1.json"]).contains(r#""conclusion":"failure""#)
    );
    // Three commits, the first a root: the branch shares no history with `main`.
    assert_eq!(
        git(&remote, &["rev-list", "--count", "ci-metrics"]).trim(),
        "3"
    );
    assert_eq!(
        git(&remote, &["rev-list", "--max-parents=0", "ci-metrics"])
            .lines()
            .count(),
        1
    );
    assert!(
        git(&remote, &["log", "-1", "--format=%an <%ae>", "ci-metrics"])
            .contains("github-actions[bot]")
    );
}

#[test]
fn a_failed_commit_is_a_failed_publish_not_a_push_of_the_old_tip() {
    if !tools() {
        return;
    }
    let stub = Stub::new("commitfail", &BTreeMap::new());
    let remote = stub.dir.join("remote.git");
    git(
        &stub.dir,
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    // The branch exists, as it does on every run but the first: a refused commit used to fall
    // through to a push of the unchanged tip, which succeeds ("up to date") with no row written.
    let first = publish(&stub, &remote, 1, "success");
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    // A `pre-commit` hook that refuses, copied into the scratch repository by `git init`.
    let template = stub.dir.join("template");
    std::fs::create_dir_all(template.join("hooks")).unwrap();
    let hook = template.join("hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let file = stub.dir.join("row-2.json");
    std::fs::write(
        &file,
        r#"{"run_id":2,"event":"push","conclusion":"success"}"#,
    )
    .unwrap();
    let out = stub
        .command()
        .arg("publish")
        .arg(&file)
        .env("METRICS_REMOTE", &remote)
        .env("GIT_TEMPLATE_DIR", &template)
        .env("METRICS_ATTEMPTS", "1")
        .output()
        .unwrap();
    assert!(!out.status.success(), "a refused commit must fail the job");
    let tree = git(&remote, &["ls-tree", "-r", "--name-only", "ci-metrics"]);
    assert!(!tree.contains("runs/2.json"), "{tree}");
}

#[test]
fn recording_the_same_row_again_adds_nothing() {
    if !tools() {
        return;
    }
    let stub = Stub::new("identical", &BTreeMap::new());
    let remote = stub.dir.join("remote.git");
    git(
        &stub.dir,
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    for _ in 0..2 {
        let out = publish(&stub, &remote, 1, "success");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(
        git(&remote, &["rev-list", "--count", "ci-metrics"]).trim(),
        "1"
    );
}

#[test]
fn a_failed_api_call_fails_the_row_instead_of_recording_partial_data() {
    failed_events_fail_the_row("apifail", false);
}

#[test]
fn a_failed_api_call_still_fails_the_row_on_a_bash_without_inherit_errexit() {
    // macOS's bash 3.2 (#4936): no `inherit_errexit`, so the substitutions fail closed through `strict`.
    failed_events_fail_the_row("apifail-old-bash", true);
}

#[test]
fn the_script_runs_on_a_bash_without_inherit_errexit() {
    if !tools() {
        return;
    }
    let stub = Stub::new("old-bash-ok", &BTreeMap::new());
    let out = stub
        .command_without_inherit_errexit()
        .args(["row", "not-a-number"])
        .output()
        .unwrap();
    // It reaches the script's own check of the run id, not the `shopt` error.
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not a run id"), "{err}");
    assert!(!err.contains("invalid shell option"), "{err}");
}

/// The bash features macOS's 3.2 lacks, which the collector must not use (each is a 4.x addition, and
/// only the `shopt` of `inherit_errexit` is allowed, guarded).
#[test]
fn the_script_uses_no_bash_4_feature() {
    let text = std::fs::read_to_string(script()).unwrap();
    let code: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect();
    let code = code.join("\n");
    for feature in [
        "declare -A",
        "local -A",
        "declare -n",
        "local -n",
        "mapfile",
        "readarray",
        "coproc",
        "&>>",
        "|&",
        ";;&",
        ",,}",
        "^^}",
        "@Q}",
        "wait -n",
        "printf -v",
        "EPOCHSECONDS",
    ] {
        assert!(!code.contains(feature), "the script uses `{feature}`");
    }
    assert!(
        code.contains("shopt -s inherit_errexit 2>/dev/null || true"),
        "inherit_errexit must be guarded"
    );
    assert_eq!(
        code.matches("shopt ").count(),
        1,
        "only the one guarded shopt"
    );
}

fn failed_events_fail_the_row(tag: &str, old_bash: bool) {
    if !tools() {
        return;
    }
    // The pull request's events cannot be read (no fixture, so the stub fails): a draft's time to
    // merge would be measured from `opened_at`. The row must not be written.
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/12",
            run_json(12, "push", r#""main""#, "success", ""),
        ),
        ("repos/o/r/actions/runs/12/jobs", br#"{"jobs":[]}"#.to_vec()),
        ("repos/o/r/actions/runs/12/artifacts", artifacts(&[])),
        (
            "repos/o/r/commits/abc/pulls",
            br#"[{"number":5,"merged_at":"2026-12-01T10:30:00Z"}]"#.to_vec(),
        ),
        (
            "repos/o/r/pulls/5",
            br#"{"number":5,"created_at":"2026-12-01T09:00:00Z","merged_at":"2026-12-01T10:30:00Z"}"#.to_vec(),
        ),
    ]);
    let stub = Stub::new(tag, &fixtures);
    let mut command = if old_bash {
        stub.command_without_inherit_errexit()
    } else {
        stub.command()
    };
    let out = command.args(["row", "12"]).output().unwrap();
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(out.stdout.is_empty(), "no partial row on stdout");
}

#[test]
fn runs_that_finish_together_all_land_on_the_branch() {
    if !tools() {
        return;
    }
    let stub = Stub::new("race", &BTreeMap::new());
    let remote = stub.dir.join("remote.git");
    git(
        &stub.dir,
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    // Six writers at once, the first of them also racing to create the branch.
    let children: Vec<_> = (1..=6)
        .map(|id| {
            let file = stub.dir.join(format!("row-{id}.json"));
            std::fs::write(
                &file,
                format!(r#"{{"run_id":{id},"event":"push","conclusion":"success"}}"#),
            )
            .unwrap();
            stub.command()
                .arg("publish")
                .arg(&file)
                .env("METRICS_REMOTE", &remote)
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let tree = git(&remote, &["ls-tree", "-r", "--name-only", "ci-metrics"]);
    let runs = tree.lines().filter(|l| l.starts_with("runs/")).count();
    assert_eq!(runs, 6, "{tree}");
}

#[test]
fn replay_lists_the_last_runs_and_audit_compares_with_the_audits_figures() {
    if !tools() {
        return;
    }
    let listing = format!(
        r#"{{"total_count":2,"workflow_runs":[{},{}]}}"#,
        String::from_utf8(run_json(
            21,
            "merge_group",
            r#""gh-readonly-queue/main/pr-3-abc""#,
            "success",
            ""
        ))
        .unwrap(),
        String::from_utf8(run_json(22, "pull_request", r#""b""#, "cancelled", "")).unwrap(),
    );
    let mut fixtures = BTreeMap::from([(
        "repos/o/r/actions/workflows/ci.yml/runs",
        listing.into_bytes(),
    )]);
    for id in [21, 22] {
        let (run, jobs) = (
            format!("repos/o/r/actions/runs/{id}"),
            format!("repos/o/r/actions/runs/{id}/jobs"),
        );
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        fixtures.insert(
            leak(run),
            run_json(id, "pull_request", r#""x""#, "success", ""),
        );
        fixtures.insert(leak(jobs), br#"{"jobs":[]}"#.to_vec());
        fixtures.insert(
            leak(format!("repos/o/r/actions/runs/{id}/artifacts")),
            artifacts(&[]),
        );
        fixtures.insert("repos/o/r/commits/abc/pulls", b"[]".to_vec());
    }
    let stub = Stub::new("replay", &fixtures);
    let out = stub.command().args(["replay", "2"]).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.lines().next().unwrap().contains("queue_max_s"),
        "{text}"
    );
    assert_eq!(text.lines().count(), 3, "{text}");

    // `audit` over one day: the stub answers every window with the same two runs, so the counts
    // differ from the audit's, and the table says by how much rather than hiding the category.
    // `wc -l` here pads its count the way BSD's does (macOS), which broke the count line after #4937:
    // the script must strip the padding.
    std::fs::write(
        stub.dir.join("wc"),
        "#!/bin/sh\nn=$(grep -c '')\nprintf '%8d\\n' \"$n\"\n",
    )
    .unwrap();
    std::fs::set_permissions(stub.dir.join("wc"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = stub
        .command()
        .arg("audit")
        .env("AUDIT_FROM", "2026-11-10")
        .env("AUDIT_TO", "2026-11-10")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("CI runs created 2026-11-10 to 2026-11-10: 2"),
        "{text}"
    );
    assert!(text.contains("merge_group success"), "{text}");
    assert!(
        text.contains("push cancelled"),
        "a category with no runs still has its row:\n{text}"
    );
}

/// A JUnit document of (class, name, failed) cases.
fn junit_of(cases: &[(&str, &str, bool)]) -> String {
    let body: String = cases
        .iter()
        .map(|(c, n, failed)| {
            if *failed {
                format!(r#"<testcase name="{n}" classname="{c}" time="0.1"><failure type="test failure">x</failure></testcase>"#)
            } else {
                format!(r#"<testcase name="{n}" classname="{c}" time="0.1"/>"#)
            }
        })
        .collect();
    format!(
        r#"<?xml version="1.0"?><testsuites><testsuite name="x">{body}</testsuite></testsuites>"#
    )
}

/// The row of run 9, whose Windows artifact holds the given files.
fn os_tier_row(tag: &str, files: &[(&str, &[u8])]) -> serde_json::Value {
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/9",
            run_json(9, "pull_request", r#""feature""#, "failure", ""),
        ),
        ("repos/o/r/actions/runs/9/jobs", JOBS.as_bytes().to_vec()),
        (
            "repos/o/r/actions/runs/9/artifacts",
            artifacts(&[(1, "nextest-junit-windows-latest")]),
        ),
        ("repos/o/r/actions/artifacts/1/zip", zip_files(files)),
    ]);
    let stub = Stub::new(tag, &fixtures);
    row_of(&stub.command().args(["row", "9"]).output().unwrap())
}

#[test]
fn the_os_tier_is_compared_with_the_full_suite_and_not_counted_twice() {
    if !tools() {
        return;
    }
    // The full (`ci-os`) run: three tests, `x` failed. The tier holds `a` and `b`, which passed.
    let full = junit_of(&[
        ("bynk", "a", false),
        ("bynk", "b", false),
        ("bynk", "x", true),
    ]);
    let tier = junit_of(&[("bynk", "a", false), ("bynk", "b", false)]);
    let row = os_tier_row(
        "os-tier-gap",
        &[
            ("ci-os/junit.xml", full.as_bytes()),
            ("ci-os-tier/junit.xml", tier.as_bytes()),
        ],
    );
    let junit = &row["junit"];
    // The tier's file is left out of the totals: its tests are the full run's, so they would count twice.
    assert_eq!(junit["testcases"], 3, "{junit}");
    assert_eq!(junit["failed_tests"], 1, "{junit}");
    let ot = &junit["os_tier"][0];
    assert_eq!(ot["artifact"], "nextest-junit-windows-latest");
    assert_eq!(ot["tier_tests"], 2);
    assert_eq!(ot["full_tests"], 3);
    assert_eq!(ot["tier_passed"], true);
    assert_eq!(ot["full_passed"], false);
    // A test the full suite failed that the tier does not contain: a tagging gap.
    assert_eq!(
        ot["full_failed_outside_tier"],
        serde_json::json!(["bynk x"])
    );
    assert_eq!(ot["gap"], true);
}

#[test]
fn a_failure_inside_the_tier_is_not_a_gap() {
    if !tools() {
        return;
    }
    let full = junit_of(&[("bynk", "a", true), ("bynk", "b", false)]);
    let tier = junit_of(&[("bynk", "a", true)]);
    let row = os_tier_row(
        "os-tier-inside",
        &[
            ("ci-os/junit.xml", full.as_bytes()),
            ("ci-os-tier/junit.xml", tier.as_bytes()),
        ],
    );
    let ot = &row["junit"]["os_tier"][0];
    assert_eq!(ot["tier_passed"], false);
    assert_eq!(ot["full_failed_outside_tier"], serde_json::json!([]));
    assert_eq!(ot["gap"], false);
    // In the tier and failed in the full run but passed in the tier: reported, not a gap.
    let full = junit_of(&[("bynk", "a", true)]);
    let tier = junit_of(&[("bynk", "a", false)]);
    let row = os_tier_row(
        "os-tier-flaky",
        &[
            ("ci-os/junit.xml", full.as_bytes()),
            ("ci-os-tier/junit.xml", tier.as_bytes()),
        ],
    );
    let ot = &row["junit"]["os_tier"][0];
    assert_eq!(
        ot["full_failed_in_tier_but_passed_there"],
        serde_json::json!(["bynk a"])
    );
    assert_eq!(ot["gap"], false);
}

#[test]
fn an_artifact_without_the_tier_run_has_no_comparison() {
    if !tools() {
        return;
    }
    let full = junit_of(&[("bynk", "a", false)]);
    let row = os_tier_row("os-tier-absent", &[("ci-os/junit.xml", full.as_bytes())]);
    assert_eq!(row["junit"]["available"], true);
    assert_eq!(row["junit"]["os_tier"], serde_json::json!([]));
    assert_eq!(row["junit"]["testcases"], 1);
}

#[test]
fn the_os_tier_failure_lists_are_capped_and_the_counts_are_not() {
    if !tools() {
        return;
    }
    // A broad Windows break: 105 failures in the full run, none of them in the tier.
    let names: Vec<String> = (0..105).map(|i| format!("t{i:03}")).collect();
    let mut cases: Vec<(&str, &str, bool)> =
        names.iter().map(|n| ("bynk", n.as_str(), true)).collect();
    cases.push(("bynk", "ok", false));
    let full = junit_of(&cases);
    let tier = junit_of(&[("bynk", "ok", false)]);
    let row = os_tier_row(
        "os-tier-cap",
        &[
            ("ci-os/junit.xml", full.as_bytes()),
            ("ci-os-tier/junit.xml", tier.as_bytes()),
        ],
    );
    let ot = &row["junit"]["os_tier"][0];
    assert_eq!(ot["full_failed"].as_array().unwrap().len(), 100);
    assert_eq!(
        ot["full_failed_outside_tier"].as_array().unwrap().len(),
        100
    );
    assert_eq!(ot["full_failed_count"], 105);
    assert_eq!(ot["full_failed_outside_tier_count"], 105);
    assert_eq!(
        ot["gap"], true,
        "the verdict is computed on the uncapped lists"
    );
}

// ---- the FLAKY digest (S0.5) ----------------------------------------------------------------

/// A scratch checkout of the `ci-metrics` branch: `runs/<id>.json` for each `(id, row)`.
fn metrics_dir(stub: &Stub, rows: &[(u64, &str)]) -> PathBuf {
    let runs = stub.dir.join("metrics/runs");
    std::fs::create_dir_all(&runs).unwrap();
    for (id, row) in rows {
        std::fs::write(runs.join(format!("{id}.json")), row).unwrap();
    }
    stub.dir.join("metrics")
}

fn flaky_row(id: u64, created: &str, flaky: &str) -> String {
    format!(
        r#"{{"run_id":{id},"event":"merge_group","conclusion":"success","created_at":"{created}","duration_s":600,
"ejection":false,"failed_jobs":[],"merge":null,
"junit":{{"available":true,"testcases":100,"flaky_tests":0,"flaky":[{flaky}]}}}}"#
    )
}

fn flaky(test: &str, artifact: &str, tries: u32) -> String {
    format!(r#"{{"test":"{test}","artifact":"nextest-junit-{artifact}","tries":{tries}}}"#)
}

// 2026-12-02T12:00:00Z
const NOW: &str = "1796212800";

#[test]
fn the_digest_counts_each_tests_retries_over_the_window_and_only_the_window() {
    if !tools() {
        return;
    }
    let stub = Stub::new("digest", &BTreeMap::new());
    let a = flaky("bynk job::a", "windows-latest", 1);
    let b = flaky("bynk job::b", "linux", 2);
    let rows = [
        (1, flaky_row(1, "2026-12-01T10:00:00Z", &a)),
        (2, flaky_row(2, "2026-12-01T11:00:00Z", &format!("{a},{b}"))),
        (3, flaky_row(3, "2026-12-02T09:00:00Z", &a)),
        // Outside a 7-day window: not counted.
        (4, flaky_row(4, "2026-11-20T09:00:00Z", &a)),
        // Artifacts that could not be read: no test results, and said so.
        (
            5,
            r#"{"run_id":5,"event":"push","conclusion":"success","created_at":"2026-12-02T10:00:00Z","duration_s":60,
"ejection":false,"failed_jobs":[],"merge":{"number":9,"time_to_merge_s":1800},
"junit":{"available":false,"reason":"unreadable","unreadable":["nextest-junit-linux"]}}"#
                .to_string(),
        ),
    ];
    let dir = metrics_dir(
        &stub,
        &rows
            .iter()
            .map(|(i, r)| (*i, r.as_str()))
            .collect::<Vec<_>>(),
    );
    let run = |args: &[&str]| {
        let out = stub
            .command()
            .args(args)
            .env("METRICS_DIR", &dir)
            .env("NOW", NOW)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    let digest = run(&["digest", "7"]);
    assert!(
        digest.contains("4 runs of `CI`, 3 with test results"),
        "{digest}"
    );
    // Test `a` retried once in each of three runs: 3 runs, 3 retries; `b` twice in one run.
    assert!(
        digest.contains("| `bynk job::a` | 3 | 3 | windows-latest |"),
        "{digest}"
    );
    assert!(
        digest.contains("| `bynk job::b` | 1 | 2 | linux |"),
        "{digest}"
    );
    assert!(
        digest.contains("2 tests retried, 5 retries in all"),
        "{digest}"
    );
    assert!(
        digest.contains("median 30 min over 1 pull requests"),
        "{digest}"
    );
    assert!(
        digest.contains("1 run(s) had artifacts that could not be read"),
        "{digest}"
    );
    // The old row is outside the window, and a wider one takes it in.
    assert!(run(&["digest", "30"]).contains("| `bynk job::a` | 4 | 4 |"));

    // More than N retries: `a` has 3, `b` has 2.
    assert_eq!(run(&["flaky-over", "7", "2"]).trim(), "1");
    assert_eq!(run(&["flaky-over", "7", "1"]).trim(), "2");
    assert_eq!(run(&["flaky-over", "7", "3"]).trim(), "0");
}

#[test]
fn an_empty_window_says_so_and_flags_nothing() {
    if !tools() {
        return;
    }
    let stub = Stub::new("emptydigest", &BTreeMap::new());
    let dir = metrics_dir(&stub, &[]);
    let run = |args: &[&str]| {
        stub.command()
            .args(args)
            .env("METRICS_DIR", &dir)
            .env("NOW", NOW)
            .output()
            .unwrap()
    };
    let out = run(&["digest", "7"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("No `CI` run was recorded"));
    assert_eq!(
        String::from_utf8_lossy(&run(&["flaky-over", "7", "3"]).stdout).trim(),
        "0"
    );
    // Not a checkout of the branch: refused, not read as an empty window.
    let bad = stub
        .command()
        .args(["digest", "7"])
        .env("METRICS_DIR", stub.dir.join("nowhere"))
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

#[test]
fn the_row_is_checked_against_grep_flaky_in_the_logs() {
    if !tools() {
        return;
    }
    // The log as a Windows job writes it: carriage returns, colour codes, and the line nextest prints
    // for a test that failed and then passed on its retry.
    let log = "line\r\n\x1b[33m   FLAKY 2/2\x1b[0m [   9.040s] (6522/7510) bynk-tests::it system::stream::a_test\r\n\
               Summary [ 1s] 7510 tests run: 7510 passed (1 flaky)\r\nTRY 1 FAIL [ 1s] bynk-tests::it system::stream::a_test\r\n";
    let fixtures = BTreeMap::from([
        (
            "repos/o/r/actions/runs/30/jobs",
            br#"{"jobs":[{"id":901,"name":"Test suite (windows-latest)","conclusion":"success"},
{"id":902,"name":"Lints","conclusion":"success"}]}"#
                .to_vec(),
        ),
        ("repos/o/r/actions/jobs/901/logs", log.as_bytes().to_vec()),
    ]);
    let stub = Stub::new("flakycheck", &fixtures);
    let matching = flaky_row(
        30,
        "2026-12-02T09:00:00Z",
        &flaky("bynk-tests::it system::stream::a_test", "windows-latest", 1),
    );
    let dir = metrics_dir(&stub, &[(30, matching.as_str())]);
    let out = stub
        .command()
        .args(["flaky-check", "30"])
        .env("METRICS_DIR", &dir)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("log FLAKY tests=1") && text.contains("match"),
        "{text}"
    );
    // Only the test jobs' logs are read, not Lints'.
    assert!(!stub.calls().contains("jobs/902/logs"), "{}", stub.calls());

    // A row that missed the flaky test is a difference, and exits non-zero.
    let missed = flaky_row(30, "2026-12-02T09:00:00Z", "");
    let dir = metrics_dir(&stub, &[(30, missed.as_str())]);
    let out = stub
        .command()
        .args(["flaky-check", "30"])
        .env("METRICS_DIR", &dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("DIFFER"));
}
