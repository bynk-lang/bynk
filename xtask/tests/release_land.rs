//! S5.2: the two scripts that stand between a cut release and the push. `release-ready.sh` says
//! whether `main` may be released from, and `check-release-commits.sh` whether the two commits are
//! what a release writes. The first runs against a stub `gh`, through the script's real `--jq`
//! filters; the second against a real scratch repository.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("release-land-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// What GitHub answers. `runs` is one answer for each look; the last is repeated.
struct Ready<'a> {
    tip: &'a str,
    pulls: &'a str,
    runs: &'a [&'a str],
    jobs: &'a str,
}

const PASSED: &str = r#"{"id":7,"run_attempt":1,"status":"completed","conclusion":"success"}"#;
const GOING: &str = r#"{"id":7,"run_attempt":1,"status":"in_progress","conclusion":null}"#;
const FAILED: &str = r#"{"id":7,"run_attempt":1,"status":"completed","conclusion":"failure"}"#;
const REAL_FAILURE: &str = r#"[{"name":"Test suite (macos-latest)","conclusion":"failure","runner_id":3,"steps":[{"name":"s"}]}]"#;
const NO_RUNNER: &str =
    r#"[{"name":"Test suite (macos-latest)","conclusion":"cancelled","runner_id":0,"steps":[]}]"#;

impl Default for Ready<'_> {
    fn default() -> Self {
        Ready {
            tip: "aaa",
            pulls: r#"[{"number":4,"head":{"ref":"feature"}}]"#,
            runs: &[PASSED],
            jobs: REAL_FAILURE,
        }
    }
}

impl Ready<'_> {
    /// (allowed, what the script said), with two waits allowed. `None` without `jq`.
    fn ask(&self, tag: &str) -> Option<(bool, String)> {
        let jq = Command::new("jq").arg("--version").output().is_ok();
        assert!(jq || !cfg!(target_os = "linux"), "jq is required");
        if !jq {
            return None;
        }
        let dir = scratch(tag);
        let put = |name: &str, text: String| std::fs::write(dir.join(name), text).unwrap();
        put("tip", format!(r#"{{"object":{{"sha":"{}"}}}}"#, self.tip));
        put("pulls", self.pulls.to_string());
        put("jobs", format!(r#"{{"jobs":{}}}"#, self.jobs));
        for (i, run) in self.runs.iter().enumerate() {
            put(
                &format!("run{i}"),
                format!(r#"{{"workflow_runs":[{run}]}}"#),
            );
        }
        executable(
            &dir.join("gh"),
            r#"#!/bin/sh
q=""; prev=""
for a in "$@"; do [ "$prev" = "--jq" ] && q=$a; prev=$a; done
case "$2" in
  */git/ref/heads/main) f=tip ;;
  */pulls?state=open*) f=pulls ;;
  */actions/runs/7/jobs*) f=jobs ;;
  */workflows/ci.yml/runs?head_sha=aaa*)
    n=$(cat "$STUB_DIR/look" 2>/dev/null || echo 0)
    [ -f "$STUB_DIR/run$((n + 1))" ] && echo $((n + 1)) > "$STUB_DIR/look"
    f=run$n ;;
  */workflows/ci.yml/runs?branch=main*) f=run0 ;;
  *) exit 1 ;;
esac
[ -s "$STUB_DIR/$f" ] || exit 1
jq -r "$q" "$STUB_DIR/$f"
"#,
        );
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
        let out = Command::new("bash")
            .arg(root().join("scripts/ci/release-ready.sh"))
            .env("PATH", path)
            .env("STUB_DIR", &dir)
            .env("GH_REPO", "o/r")
            .env("SHA", "aaa")
            .env("READY_MAX_POLLS", "2")
            .env("READY_POLL_SECONDS", "0")
            .env_remove("MAX_ATTEMPTS")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        Some((out.status.success(), said))
    }

    fn expect(&self, tag: &str, allowed: bool, words: &str) {
        if let Some((ok, said)) = self.ask(tag) {
            assert!(ok == allowed && said.contains(words), "{tag}: {said}");
        }
    }
}

#[test]
fn a_green_tip_with_no_stamp_open_may_be_released() {
    Ready::default().expect("green", true, "CI run 7 passed");
}

#[test]
fn a_moved_main_an_open_stamp_or_a_failed_run_is_refused() {
    let ready = Ready::default;
    Ready {
        tip: "bbb",
        ..ready()
    }
    .expect("moved", false, "moved on to bbb");
    let pulls = r#"[{"number":5,"head":{"ref":"stamp/batch-1"}}]"#;
    Ready { pulls, ..ready() }.expect("stamp", false, "#5 is open");
    Ready {
        runs: &[FAILED],
        ..ready()
    }
    .expect("failed", false, "ended 'failure'");
    // What cannot be read is never a pass.
    Ready {
        pulls: "",
        ..ready()
    }
    .expect("unread", false, "could not be read");
}

#[test]
fn a_run_still_going_or_short_of_a_runner_is_waited_for_and_not_for_ever() {
    let ready = Ready::default;
    Ready {
        runs: &[GOING, PASSED],
        ..ready()
    }
    .expect("going", true, "run 7 is in_progress");
    Ready {
        runs: &["", GOING, PASSED],
        ..ready()
    }
    .expect("late", true, "no CI run yet");
    Ready {
        runs: &[FAILED, GOING, PASSED],
        jobs: NO_RUNNER,
        ..ready()
    }
    .expect("runner", true, "never got a runner");
    Ready {
        runs: &[GOING],
        ..ready()
    }
    .expect("forever", false, "Dispatch the release again");
    Ready {
        runs: &[GOING, FAILED],
        ..ready()
    }
    .expect("then-red", false, "ended 'failure'");
}

#[test]
fn only_an_admin_or_a_maintainer_may_release() {
    let ask = |role: &str| {
        let dir = scratch(&format!("role-{role}"));
        let gh = format!("#!/bin/sh\n[ {role} != unread ] && echo {role}\n");
        executable(&dir.join("gh"), &gh);
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
        let out = Command::new("bash")
            .arg(root().join("scripts/ci/check-releaser.sh"))
            .env("PATH", path)
            .env("GH_REPO", "o/r")
            .env("ACTOR", "someone")
            .output()
            .unwrap();
        out.status.success()
    };
    assert!(ask("admin") && ask("maintain"));
    for role in ["write", "triage", "read", "none", "unread"] {
        assert!(!ask(role), "{role}");
    }
}

/// A repository whose `main` reads a development version, with the release's two commits on it.
struct Commits {
    dir: PathBuf,
}

impl Commits {
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&self.dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn version(&self, v: &str) {
        self.manifests(v, "0.9.1");
    }

    /// The four files a bump writes, at version `v`, with an outside crate at `dep`. Another outside
    /// crate has the release's own number, as one may.
    fn manifests(&self, v: &str, dep: &str) {
        self.write(
            "Cargo.toml",
            &format!(
                "[workspace.package]\nversion = \"{v}\"\n\n[dependencies]\nouter = \"{dep}\"\n"
            ),
        );
        self.write(
            "Cargo.lock",
            &format!(
                "name = \"bynk\"\nversion = \"{v}\"\n\nname = \"outer\"\nversion = \"{dep}\"\n\n\
                 name = \"same\"\nversion = \"1.3.0\"\n"
            ),
        );
        for file in ["package.json", "package-lock.json"] {
            let json = format!("{{\n  \"version\": \"{v}\"\n}}\n");
            self.write(&format!("tree-sitter-bynk/{file}"), &json);
        }
    }

    fn commit(&self, branch: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "x"]);
        self.git(&["branch", "-f", branch]);
    }

    /// The release of 1.3.0, each commit with something `more` done to it.
    fn new(tag: &str, cut: impl Fn(&Self), dev: impl Fn(&Self)) -> Self {
        let c = Commits { dir: scratch(tag) };
        for script in ["check-release-commits.sh", "release-version.sh"] {
            let text = std::fs::read_to_string(root().join("scripts/ci").join(script)).unwrap();
            c.write(&format!("scripts/ci/{script}"), &text);
        }
        c.git(&["init", "-q", "-b", "main"]);
        c.version("1.3.0-dev");
        c.write("design/pending/README.md", "The format.\n");
        c.write("design/pending/one.md", "one\n");
        let mdx = "site/src/content/docs/reference/tooling/index.mdx";
        c.write(mdx, "currently v1.2\n");
        c.commit("base");
        c.version("1.3.0");
        std::fs::remove_file(c.dir.join("design/pending/one.md")).unwrap();
        cut(&c);
        c.commit("release-cut");
        c.version("1.4.0-dev");
        dev(&c);
        c.commit("release-dev");
        c.git(&["switch", "-q", "--detach", "base"]);
        c
    }

    fn check(&self, version: &str) -> (bool, String) {
        let out = Command::new("bash")
            .arg("scripts/ci/check-release-commits.sh")
            .current_dir(&self.dir)
            .env("BASE_SHA", self.git(&["rev-parse", "base"]))
            .env("VERSION", version)
            .env("XTASK", env!("CARGO_BIN_EXE_xtask"))
            .output()
            .unwrap();
        let both = [out.stdout, out.stderr].concat();
        (
            out.status.success(),
            String::from_utf8_lossy(&both).into_owned(),
        )
    }

    fn refuses(&self, version: &str, why: &str) {
        let (ok, said) = self.check(version);
        assert!(!ok && said.contains(why), "{why}: {said}");
    }
}

#[test]
fn the_release_and_the_move_to_development_may_be_pushed() {
    let mdx = "site/src/content/docs/reference/tooling/index.mdx";
    let banner = |c: &Commits| c.write(mdx, "currently v1.3, release candidate\n");
    let c = Commits::new("good", banner, |_| ());
    let (ok, said) = c.check("1.3.0");
    assert!(ok && said.contains("v1.3.0, then 1.4.0-dev"), "{said}");
    // What runs next, with the token minted, is the base's.
    assert_eq!(c.git(&["rev-parse", "HEAD"]), c.git(&["rev-parse", "base"]));
}

#[test]
fn a_commit_that_is_not_what_a_release_writes_is_not_pushed() {
    let none = |_: &Commits| ();
    let good = Commits::new("version", none, none);
    good.refuses("1.3.1", "does not read 1.3.1");
    good.refuses("1.3.0-dev", "not a release version");
    good.git(&["tag", "v1.3.0", "base"]);
    good.refuses("1.3.0", "already tagged");

    let code = |c: &Commits| c.write("bynk/src/lib.rs", "x\n");
    Commits::new("code", code, none).refuses("1.3.0", "outside the allowlist");
    // An allowed file, with more in it than the version.
    let dep = |v: &'static str| move |c: &Commits| c.manifests(v, "0.9.2");
    Commits::new("dep", dep("1.3.0"), none).refuses("1.3.0", "changes more in Cargo.toml");
    Commits::new("dev-dep", none, dep("1.4.0-dev")).refuses("1.3.0", "changes more in Cargo.toml");
    let npm = |c: &Commits| {
        let json = r#"{"version": "1.3.0", "scripts": {"install": "x"}}"#;
        c.write("tree-sitter-bynk/package.json", json);
    };
    Commits::new("npm", npm, none).refuses("1.3.0", "more in tree-sitter-bynk/package.json");
    let page = |c: &Commits| {
        let text = "currently v1.3\n<script>x</script>\n";
        c.write("site/src/content/docs/reference/tooling/index.mdx", text);
    };
    Commits::new("mdx", page, none).refuses("1.3.0", "than its version banner");

    let late = |c: &Commits| c.write("design/pending/one.md", "one\n");
    Commits::new("late", late, none).refuses("1.3.0", "leaves an increment pending");
    Commits::new("dev-code", none, code).refuses("1.3.0", "changes more than the version");
    let stays = |c: &Commits| c.version("1.3.1");
    Commits::new("no-dev", none, stays).refuses("1.3.0", "not a development version");

    // A commit slipped in between the base and the release.
    let c = Commits::new("extra", none, none);
    c.git(&["switch", "-q", "-C", "release-cut", "release-cut"]);
    c.commit("release-cut-2");
    c.git(&["switch", "-q", "--detach", "base"]);
    c.refuses("1.3.0", "not one commit on top of");
}
