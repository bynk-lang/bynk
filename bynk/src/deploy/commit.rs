//! #5718: the Git commit a deploy was built from, which each version it uploads carries in its
//! message (`bynk deploy commit <hash>`) and in its facts. Cloudflare shows the message beside the
//! version, but gives a Tail Worker only the version's id. So the Worker logs the commit in its facts
//! beside a fault, and `TraceEvent.commit` reads it there (`bynk-emit/runtime/src/tail.ts`).
//!
//! It only describes the version, so nothing here can stop a deploy: outside Git, or when `git`
//! can't answer, there is no commit.

use std::ffi::OsStr;
use std::path::Path;

/// What a build or a deploy writes itself, beside `bynk.toml`. A change there is no change to the
/// source, and a first build in a fresh checkout writes `bynk.schema.lock` before this is asked.
const OWN: [&str; 4] = [
    ":(exclude)bynk.schema.lock",
    ":(exclude)bynk.deploy.lock",
    ":(exclude)bynk.contracts.lock",
    ":(exclude).bynk",
];

/// What `git` prints for `args` in `dir`, or `None` when it can't answer. It takes no lock and runs no
/// file-system monitor, so it leaves the checkout as it was.
pub(crate) fn git<S: AsRef<OsStr>>(dir: &Path, args: &[S]) -> Option<String> {
    let out = bynk_driver::tools::git_command()
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The commit checked out at `project_root`. It ends in `-dirty` when the build may hold something
/// that commit doesn't: a tracked file changed anywhere in the repository, since a project can depend
/// on its neighbours, or a new file in the project.
pub(crate) fn of(project_root: &Path) -> Option<String> {
    let head = git(project_root, &["rev-parse", "--verify", "HEAD"])?;
    if !matches!(head.len(), 40 | 64) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let tracked = ["status", "--porcelain", "--untracked-files=no", "--", ":/"];
    let new = [
        "status",
        "--porcelain",
        "--untracked-files=normal",
        "--",
        ".",
    ];
    let changed = [tracked, new].iter().any(|args| {
        let args: Vec<&str> = args.iter().copied().chain(OWN).collect();
        // A failed answer can't vouch for the checkout.
        git(project_root, &args).is_none_or(|files| !files.is_empty())
    });
    Some(if changed {
        format!("{head}-dirty")
    } else {
        head
    })
}

/// The message of a version uploaded by `what` (`bynk deploy`, `bynk split`).
pub(crate) fn message(what: &str, commit: Option<&str>) -> String {
    match commit {
        Some(commit) => format!("{what} commit {commit}"),
        None => what.to_string(),
    }
}

/// The commit a run is built from, and what each of its plain pushes passes to wrangler.
pub(crate) fn for_run(
    project_root: &Path,
    wrangler_args: &[String],
) -> (Option<String>, Vec<String>) {
    let commit = of(project_root);
    let args = push_args(wrangler_args, commit.as_deref());
    (commit, args)
}

/// The arguments every plain push passes to wrangler: the user's own, and the commit in the
/// version's message unless they gave a message of their own.
fn push_args(wrangler_args: &[String], commit: Option<&str>) -> Vec<String> {
    let mut args = wrangler_args.to_vec();
    let own = args
        .iter()
        .any(|a| a == "--message" || a.starts_with("--message="));
    if commit.is_some() && !own {
        args.extend(["--message".to_string(), message("bynk deploy", commit)]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bynk-commit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run(dir: &Path, args: &[&str]) {
        let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let unsigned = ["-c", "commit.gpgsign=false"];
        let args: Vec<&str> = identity
            .into_iter()
            .chain(unsigned)
            .chain(args.iter().copied())
            .collect();
        assert!(git(dir, &args).is_some(), "git {args:?}");
    }

    #[test]
    fn a_checkout_names_its_commit_and_says_when_it_was_changed() {
        let repo = scratch("checkout");
        let repo = repo.as_path();
        let project = repo.join("app");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("a.bynk"), "one").unwrap();
        std::fs::write(project.join("bynk.deploy.lock"), "one").unwrap();
        std::fs::write(repo.join("shared.bynk"), "one").unwrap();
        run(repo, &["init", "--quiet"]);
        assert_eq!(of(&project), None, "nothing is committed yet");
        run(repo, &["add", "."]);
        run(repo, &["commit", "--quiet", "-m", "one"]);
        let head = git(repo, &["rev-parse", "HEAD"]).unwrap();
        let dirty = Some(format!("{head}-dirty"));
        assert_eq!(of(&project), Some(head.clone()));

        std::fs::write(project.join("bynk.deploy.lock"), "two").unwrap();
        std::fs::write(project.join("bynk.schema.lock"), "a build's own").unwrap();
        std::fs::write(repo.join("notes.txt"), "a new file outside the project").unwrap();
        assert_eq!(of(&project), Some(head.clone()));

        std::fs::write(repo.join("shared.bynk"), "two").unwrap();
        assert_eq!(of(&project), dirty, "a neighbour changed");
        std::fs::write(repo.join("shared.bynk"), "one").unwrap();
        std::fs::write(project.join("b.bynk"), "new").unwrap();
        assert_eq!(of(&project), dirty, "a new source in the project");
        let _ = std::fs::remove_dir_all(repo);
    }

    #[test]
    fn a_directory_outside_git_has_no_commit() {
        let dir = scratch("outside");
        assert_eq!(of(&dir), None);
        assert_eq!(of(&dir.join("missing")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_message_carries_the_commit_unless_the_user_gave_one() {
        let own = |args: &[&str]| args.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            push_args(&own(&["--minify"]), Some("abc")),
            ["--minify", "--message", "bynk deploy commit abc"]
        );
        for args in [own(&["--message", "mine"]), own(&["--message=mine"])] {
            assert_eq!(push_args(&args, Some("abc")), args);
        }
        assert!(push_args(&[], None).is_empty());
        assert_eq!(message("bynk split", None), "bynk split");
    }
}
