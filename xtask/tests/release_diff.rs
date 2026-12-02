//! The release dry run's allowlist (S5.1, #4908; D1 step 3 of design/tracks/ci-cd-redesign.md).
//!
//! The real `stamp::apply` and `release_pages::apply_cut` run on a scratch git repository, and the
//! diff they produce is inside `xtask::release_allowlist`: the list cannot drift from the tools.
//! Then `cargo xtask release-diff` is run on that repository, with a stray change added, to show it
//! refuses.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use xtask::release_pages::apply_cut;
use xtask::stamp::{self, Version};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn have_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    assert!(ok || !cfg!(target_os = "linux"), "node is required");
    ok
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().unwrap().is_dir() {
            if entry.file_name() != "node_modules" {
                copy_dir(&src, &dst);
            }
        } else {
            fs::copy(&src, &dst).unwrap();
        }
    }
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A scratch repository holding the site, the decisions index, the shipped codes and one pending
/// increment, committed: the state `R` is in before a release is cut from it.
fn base(tag: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("xtask-release-diff-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_dir(&repo().join("site/src"), &root.join("site/src"));
    copy_dir(&repo().join("site/scripts"), &root.join("site/scripts"));
    fs::create_dir_all(root.join("bynk-syntax")).unwrap();
    fs::copy(
        repo().join("bynk-syntax/shipped-codes.txt"),
        root.join("bynk-syntax/shipped-codes.txt"),
    )
    .unwrap();
    fs::create_dir_all(root.join("design/decisions")).unwrap();
    fs::copy(
        repo().join("design/decisions/README.md"),
        root.join("design/decisions/README.md"),
    )
    .unwrap();
    fs::write(root.join("design/decisions/0205-old.md"), "# 0205\n").unwrap();
    fs::create_dir_all(root.join("design/pending")).unwrap();
    fs::write(
        root.join("design/pending/feat-thing.md"),
        "---\nlevel: minor\nchangelog: Add the thing\n---\n\n## ADR: the-thing\ntitle: The thing is added\nsummary: How the thing works\n\n**Decision.** Add it.\n",
    )
    .unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[workspace.package]\nversion = \"9.9.8\"\n",
    )
    .unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "R"]);
    root
}

/// What a hand release does to `root`: the stamp, with its version bump on `Cargo.toml` alone (the
/// real bump script also edits the lockfiles and banners, which the allowlist lists by name), then
/// the release cut.
fn cut_release(root: &Path) -> Version {
    let plan = stamp::plan(root).expect("plan");
    let version = plan.final_version();
    stamp::apply(root, &plan, None, |v| {
        fs::write(
            root.join("Cargo.toml"),
            format!("[workspace.package]\nversion = \"{v}\"\n"),
        )
    })
    .expect("stamp");
    apply_cut(root, version, "2026-12-02", &[]).expect("cut");
    version
}

fn release_diff(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("release-diff")
        .args(args)
        .current_dir(root)
        .output()
        .expect("run xtask")
}

#[test]
fn what_a_hand_release_writes_is_inside_the_allowlist() {
    if !have_node() {
        return;
    }
    let root = base("hand");
    let version = cut_release(&root);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "S"]);
    let names = git(
        &root,
        &["diff", "--name-status", "--no-renames", "HEAD~1", "HEAD"],
    );
    // The diff is the whole cut: the bump, the ADR, the consumed pending file, the changelog
    // and index, the release page, the route and the sidebar entry.
    let page = format!("A\t{}", xtask::release_pages::release_page(version));
    for want in [
        "M\tCargo.toml",
        "D\tdesign/pending/feat-thing.md",
        "M\tdesign/decisions/README.md",
        &page,
        "M\tsite/src/data/published-routes.txt",
        "M\tsite/src/generated/reference-sidebar.json",
        "M\tsite/src/content/docs/reference/releases/index.md",
        "M\tsite/src/content/docs/reference/releases/unreleased.md",
    ] {
        assert!(names.lines().any(|l| l == want), "missing {want}:\n{names}");
    }
    assert!(
        names
            .lines()
            .any(|l| l.starts_with("A\tdesign/decisions/") && l.ends_with("-the-thing.md")),
        "no ADR added:\n{names}"
    );
    let changes = xtask::release_allowlist::parse_name_status(&names).unwrap();
    assert_eq!(
        xtask::release_allowlist::violations(&changes),
        Vec::<String>::new(),
        "the tools wrote outside the allowlist:\n{names}"
    );
    // The command agrees on the committed diff.
    let out = release_diff(&root, &["--base", "HEAD~1"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_stray_change_in_the_release_diff_is_refused_by_name() {
    if !have_node() {
        return;
    }
    for (what, stray) in [
        (
            "a source file",
            ("bynk-check/src/lib.rs", "pub fn stray() {}\n"),
        ),
        ("a workflow", (".github/workflows/release.yml", "name: x\n")),
        ("a script", ("scripts/bump-version.sh", "echo hi\n")),
    ] {
        let root = base("stray");
        cut_release(&root);
        let (path, body) = stray;
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), body).unwrap();
        // On the working tree (a new file counts) and, committed, against the base.
        let out = release_diff(&root, &[]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "{what} must be refused (worktree): {err}"
        );
        assert!(
            err.contains(path) && err.contains("refused"),
            "{what}: {err}"
        );
        assert_eq!(
            err.matches("not a file the stamp").count(),
            1,
            "{what}: {err}"
        );
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "S"]);
        let out = release_diff(&root, &["--base", "HEAD~1"]);
        assert!(
            !out.status.success(),
            "{what} must be refused (base): {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn an_allowed_file_changed_the_wrong_way_is_refused() {
    if !have_node() {
        return;
    }
    // The stamp must delete a pending file; one left edited, or a new one added, is not a release.
    let root = base("wrong-way");
    cut_release(&root);
    fs::write(
        root.join("design/pending/sneaky.md"),
        "---\nlevel: patch\nchangelog: x\n---\n",
    )
    .unwrap();
    let out = release_diff(&root, &[]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(
        err.contains("design/pending/sneaky.md") && err.contains("may only change by D"),
        "{err}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_clean_tree_and_an_unknown_flag() {
    let root = base("clean");
    let out = release_diff(&root, &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = release_diff(&root, &["--aply"]);
    assert_eq!(out.status.code(), Some(2));
    let _ = fs::remove_dir_all(&root);
}
