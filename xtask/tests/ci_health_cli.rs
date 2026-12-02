//! The CI-health sink's real GitHub client (#4827), against a stand-in `gh` that logs each call and
//! answers from canned JSON: the first report makes the issue and one comment on it; the second, for
//! the same gate, makes neither and edits both in place. (The logic is tested against an in-memory
//! GitHub in `xtask/src/ci_health.rs`; this checks the requests it sends.)

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use xtask::ci_health::{Alert, GhCli, State, record};

/// A `gh` that appends `METHOD path` (and the `--input -` body, on its own line) to `$LOG` and prints
/// what the run's `$PHASE` says GitHub would answer.
const STUB: &str = r#"#!/bin/sh
method=""; path=""; paginate=0; input=0
while [ $# -gt 0 ]; do
  case "$1" in
    api) ;;
    -X) method="$2"; shift ;;
    --paginate) paginate=1 ;;
    --input) input=1; shift ;;
    *) path="$1" ;;
  esac
  shift
done
[ -n "$method" ] || method=GET
echo "$method $path" >> "$LOG"
[ "$input" = 1 ] && { cat >> "$LOG"; echo >> "$LOG"; }
case "$method $path" in
  "GET repos/o/r/issues?"*)
    if [ "$PHASE" = 1 ]; then echo '[]'; else echo '[{"number":7}]'; fi ;;
  "POST repos/o/r/labels") echo '{}' ;;
  "POST repos/o/r/issues") echo '{"number":7}' ;;
  "GET repos/o/r/issues/7/comments?"*)
    if [ "$PHASE" = 1 ]; then echo '[]';
    else printf '%s\n' '[{"id":99,"user":{"login":"github-actions[bot]"},"body":"<!-- ci-health gate=fuzz state=failing -->\nold"}]'; fi ;;
  "POST repos/o/r/issues/7/comments") echo '{}' ;;
  "PATCH repos/o/r/issues/comments/99") echo '{}' ;;
  "PATCH repos/o/r/issues/7") echo '{}' ;;
  *) echo "unexpected call: $method $path" >&2; exit 1 ;;
esac
"#;

fn stub(dir: &Path) -> PathBuf {
    let path = dir.join("gh");
    fs::write(&path, STUB).expect("write the stub");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

fn gates() -> std::collections::BTreeMap<String, xtask::gates::Gate> {
    xtask::gates::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")).expect("registry")
}

fn report(program: &Path, log: &Path, phase: &str, at: &str) -> u64 {
    // The stub reads these from its environment, which a child inherits from this process; set them
    // through a wrapper script instead of the (unsafe) process environment.
    let wrapper = program.with_file_name(format!("gh-{phase}"));
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nLOG='{}' PHASE='{phase}' exec '{}' \"$@\"\n",
            log.display(),
            program.display()
        ),
    )
    .expect("write the wrapper");
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).expect("chmod");
    let mut gh = GhCli {
        repo: "o/r".into(),
        program: wrapper.display().to_string(),
    };
    let alert = Alert {
        gate: "fuzz",
        state: State::Failing,
        url: Some("https://example/run/1"),
        note: None,
        at,
    };
    record(&mut gh, &gates(), &alert, "github-actions[bot]").expect("the report is recorded")
}

#[test]
fn the_first_report_makes_the_issue_and_the_second_edits_in_place() {
    let dir = std::env::temp_dir().join(format!("bynk-ci-health-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("make a directory");
    let program = stub(&dir);
    let log = dir.join("calls.log");

    assert_eq!(report(&program, &log, "1", "t1"), 7);
    let first = fs::read_to_string(&log).expect("read the log");
    let calls = |text: &str, call: &str| text.lines().filter(|l| *l == call).count();
    assert_eq!(calls(&first, "POST repos/o/r/issues"), 1, "{first}");
    assert_eq!(
        calls(&first, "POST repos/o/r/issues/7/comments"),
        1,
        "{first}"
    );
    assert!(first.contains("\"labels\":[\"ci-health\"]"), "{first}");
    assert!(first.contains("\"title\":\"CI health\""), "{first}");

    fs::write(&log, "").expect("clear the log");
    assert_eq!(report(&program, &log, "2", "t2"), 7);
    let second = fs::read_to_string(&log).expect("read the log");
    assert_eq!(
        calls(&second, "POST repos/o/r/issues"),
        0,
        "no second issue: {second}"
    );
    assert_eq!(
        calls(&second, "POST repos/o/r/issues/7/comments"),
        0,
        "no second comment: {second}"
    );
    assert_eq!(
        calls(&second, "PATCH repos/o/r/issues/comments/99"),
        1,
        "{second}"
    );
    assert_eq!(calls(&second, "PATCH repos/o/r/issues/7"), 1, "{second}");
    assert!(second.contains("reported t2"), "{second}");
    let _ = fs::remove_dir_all(dir);
}
