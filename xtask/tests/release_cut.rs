//! A release cut writes everything the site and the release workflow need for the new page
//! (CI/CD redesign S0.4, #4889, #4805): the page, the Reference sidebar entry and the published
//! route, and `site/scripts/check-release-cut.mjs` (the release workflow's `verify` step) fails when
//! any of the three is missing.
//!
//! The cut runs on a scratch copy of the site, so the real tree is untouched and the test does not
//! depend on what Unreleased holds today.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use xtask::release_pages::{
    REFERENCE_SIDEBAR, ROUTES_FILE, UNRELEASED_PAGE, apply_cut, release_page, release_route,
};
use xtask::stamp::Version;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// True when `node` is on PATH. The Linux gate always has it, so a miss there fails loudly.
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

/// A scratch tree holding the site, the shipped-codes list and a workspace version no release has,
/// with one Unreleased increment for it.
fn scratch(tag: &str) -> PathBuf {
    scratch_for(tag, "9.9.9")
}

fn scratch_for(tag: &str, version: &str) -> PathBuf {
    // Per process, so two runs of the suite (two worktrees) do not delete each other's trees.
    let root = std::env::temp_dir().join(format!("xtask-release-cut-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_dir(&repo().join("site/src"), &root.join("site/src"));
    copy_dir(&repo().join("site/scripts"), &root.join("site/scripts"));
    fs::create_dir_all(root.join("bynk-syntax")).unwrap();
    fs::copy(
        repo().join("bynk-syntax/shipped-codes.txt"),
        root.join("bynk-syntax/shipped-codes.txt"),
    )
    .unwrap();
    fs::write(
        root.join(UNRELEASED_PAGE),
        "---\ntitle: Unreleased\ndescription: x\n---\nSince v0.1.0.\n\n\
         | Version | Highlights |\n|---|---|\n| **v{version}** | A scratch increment. |\n"
            .replace("{version}", version),
    )
    .unwrap();
    root
}

fn check(root: &Path) -> std::process::Output {
    check_version(root, "9.9.9")
}

fn check_version(root: &Path, version: &str) -> std::process::Output {
    Command::new("node")
        .args(["site/scripts/check-release-cut.mjs", version])
        .current_dir(root)
        .output()
        .unwrap()
}

fn cut_scratch(root: &Path) {
    apply_cut(root, Version::parse("9.9.9").unwrap(), "2026-12-02", &[]).unwrap();
}

#[test]
fn a_cut_writes_the_page_the_sidebar_entry_and_the_route() {
    if !have_node() {
        return;
    }
    let root = scratch("writes");
    let before = check(&root);
    assert!(!before.status.success(), "nothing is cut yet");
    cut_scratch(&root);
    let v = Version::parse("9.9.9").unwrap();
    assert!(root.join(release_page(v)).is_file());
    let sidebar = fs::read_to_string(root.join(REFERENCE_SIDEBAR)).unwrap();
    assert!(
        sidebar.contains(&format!("\"link\": \"{}\"", release_route(v))),
        "no sidebar entry"
    );
    let routes = fs::read_to_string(root.join(ROUTES_FILE)).unwrap();
    assert!(routes.lines().any(|l| l == release_route(v)), "no route");
    let after = check(&root);
    assert!(
        after.status.success(),
        "{}",
        String::from_utf8_lossy(&after.stderr)
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_check_names_each_of_the_three_that_is_missing() {
    if !have_node() {
        return;
    }
    let v = Version::parse("9.9.9").unwrap();
    for (what, undo, wants) in [
        (
            "page",
            Box::new(|root: &Path| fs::remove_file(root.join(release_page(v))).unwrap())
                as Box<dyn Fn(&Path)>,
            "the release page",
        ),
        (
            "sidebar",
            Box::new(|root: &Path| {
                let p = root.join(REFERENCE_SIDEBAR);
                let text = fs::read_to_string(&p).unwrap();
                fs::write(
                    p,
                    text.replace(&release_route(v), "/reference/releases/gone/"),
                )
                .unwrap();
            }),
            "the release's sidebar entry",
        ),
        (
            "route",
            Box::new(|root: &Path| {
                let p = root.join(ROUTES_FILE);
                let text = fs::read_to_string(&p).unwrap();
                fs::write(p, text.replace(&format!("{}\n", release_route(v)), "")).unwrap();
            }),
            "the release's route",
        ),
    ] {
        let root = scratch(&format!("missing-{what}"));
        cut_scratch(&root);
        undo(&root);
        let out = check(&root);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{what} missing must fail: {err}");
        assert!(err.contains(wants), "{what}: {err}");
        // Only the one that was removed is named.
        assert_eq!(err.matches("\n  - ").count(), 1, "{what}: {err}");
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn a_second_cut_of_the_same_version_is_refused_and_writes_nothing() {
    if !have_node() {
        return;
    }
    let root = scratch("twice");
    cut_scratch(&root);
    let routes = fs::read_to_string(root.join(ROUTES_FILE)).unwrap();
    let err = apply_cut(&root, Version::parse("9.9.9").unwrap(), "2026-12-02", &[]).unwrap_err();
    assert!(err.contains("already exists"), "{err}");
    assert_eq!(fs::read_to_string(root.join(ROUTES_FILE)).unwrap(), routes);
    let _ = fs::remove_dir_all(&root);
}

/// #5346: a release candidate is cut into a page of its own, `v1-0-0-rc-1.md`; the release it leads
/// to keeps `v1-0-0.md`; and the release workflow's check (which derives the stem in JavaScript, as
/// its page check does in shell) agrees with `release_stem` on both.
#[test]
fn a_release_candidate_is_cut_into_its_own_page() {
    if !have_node() {
        return;
    }
    let root = scratch_for("rc", "1.0.0-rc.1");
    let rc = Version::parse("1.0.0-rc.1").unwrap();
    assert!(
        !check_version(&root, "1.0.0-rc.1").status.success(),
        "nothing is cut yet"
    );
    apply_cut(&root, rc, "2026-12-20", &[]).unwrap();
    assert!(root.join(release_page(rc)).is_file());
    assert!(
        root.join("site/src/content/docs/reference/releases/v1-0-0-rc-1.md")
            .is_file()
    );
    let sidebar = fs::read_to_string(root.join(REFERENCE_SIDEBAR)).unwrap();
    assert!(
        sidebar.contains("\"link\": \"/reference/releases/v1-0-0-rc-1/\""),
        "no sidebar entry for the candidate"
    );
    assert!(sidebar.contains("v1.0.0-rc.1"), "label keeps the suffix");
    let routes = fs::read_to_string(root.join(ROUTES_FILE)).unwrap();
    assert!(
        routes
            .lines()
            .any(|l| l == "/reference/releases/v1-0-0-rc-1/")
    );
    let after = check_version(&root, "1.0.0-rc.1");
    assert!(
        after.status.success(),
        "{}",
        String::from_utf8_lossy(&after.stderr)
    );
    // Its release is a different page: the candidate's cut does not satisfy the release's check.
    assert!(
        !check_version(&root, "1.0.0").status.success(),
        "the candidate's page must not stand in for the release's"
    );
    let _ = fs::remove_dir_all(&root);
}
