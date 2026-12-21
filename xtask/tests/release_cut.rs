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

/// The tests cut `1.0.0-rc.1` and `1.0.0` in a scratch copy of the site, so the copy must not
/// already hold the real cut of either: once the repository has cut `v1.0.0-rc.1`, its page, its
/// index row and its route would make the scratch cut refuse with "already exists".
fn drop_real_1x_cuts(root: &Path) {
    let releases = root.join("site/src/content/docs/reference/releases");
    for entry in fs::read_dir(&releases).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with("v1-") && name.ends_with(".md") {
            fs::remove_file(&path).unwrap();
        }
    }
    let without_1x = |rel: &str| {
        let path = root.join(rel);
        let text = fs::read_to_string(&path).unwrap();
        let kept: String = text
            .split_inclusive('\n')
            .filter(|l| !l.contains("/reference/releases/v1-"))
            .collect();
        fs::write(path, kept).unwrap();
    };
    without_1x("site/src/content/docs/reference/releases/index.md");
    without_1x(ROUTES_FILE);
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
    drop_real_1x_cuts(&root);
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

/// A scratch repository that holds what the whole path touches: the site, the shipped codes, the
/// two scripts, `cargo` and `npm` stubs, and the files the stamp reads. `Unreleased` holds one row,
/// for the workspace version 0.936.0, as it would after an increment.
fn cut_tree(tag: &str) -> PathBuf {
    let root = scratch_for(tag, "0.936.0");
    let write = |rel: &str, text: &str| {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    for script in ["scripts/bump-version.sh", "scripts/ci/release-version.sh"] {
        write(script, &fs::read_to_string(repo().join(script)).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root.join(script), fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    copy_dir(&repo().join("site/public"), &root.join("site/public"));
    write(
        "Cargo.toml",
        "[workspace.package]\nversion = \"0.936.0\"\n\n[workspace.dependencies]\nbynk-syntax = { path = \"bynk-syntax\", version = \"0.936.0\" }\n",
    );
    write(
        "tree-sitter-bynk/package.json",
        "{\n  \"name\": \"tree-sitter-bynk\",\n  \"version\": \"0.936.0\"\n}\n",
    );
    write(
        "bynk-syntax/README.md",
        "[dependencies]\nbynk-syntax = \"0.936\"\n",
    );
    write(
        "design/decisions/README.md",
        "# Decision records\n\n| # | Decision | Status |\n|---|---|---|\n| [0205](0205-old.md) | **Old** | Accepted (v0.185) |\n",
    );
    write("design/decisions/0205-old.md", "# 0205 — Old\n");
    fs::create_dir_all(root.join("design/pending")).unwrap();
    for stub in ["cargo", "npm"] {
        let path = root.join("bin").join(stub);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    root
}

/// `scripts/bump-version.sh <ver>` in the scratch tree (cargo and npm stubbed).
fn bump(root: &Path, ver: &str) -> std::io::Result<()> {
    let path = std::env::var("PATH").unwrap_or_default();
    let out = Command::new("bash")
        .args(["scripts/bump-version.sh", ver])
        .current_dir(root)
        .env("PATH", format!("{}:{path}", root.join("bin").display()))
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ))
    }
}

fn workspace_version(root: &Path) -> String {
    xtask::stamp::parse_workspace_version(&fs::read_to_string(root.join("Cargo.toml")).unwrap())
        .unwrap()
        .to_string()
}

fn unreleased_rows(root: &Path) -> Vec<String> {
    fs::read_to_string(root.join(UNRELEASED_PAGE))
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("| **v"))
        .map(|l| {
            l.split("** |")
                .next()
                .unwrap()
                .trim_start_matches("| **v")
                .to_string()
        })
        .collect()
}

/// #5346: the real path to a release candidate and then to the release, end to end.
///
/// `bump-version.sh` in a PR of its own writes the row for the version it sets, because
/// `release-page --apply` needs the newest Unreleased row to be the workspace version and only the
/// stamp wrote rows before, which never yields `1.0.0-rc.1` or `1.0.0`. The stamp, with nothing
/// pending, leaves that row and the version alone. The next increment is `rc.2`, and `1.0.0` after
/// it is cut the same way. Each cut makes the page of its own version.
#[test]
fn a_candidate_and_then_the_release_are_cut_by_the_real_path() {
    if !have_node() {
        return;
    }
    let root = cut_tree("path");
    let path_env = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let rc1 = Version::parse("1.0.0-rc.1").unwrap();

    // Before the bump the cut refuses: Unreleased ends at 0.936.0, the workspace says 1.0.0-rc.1.
    // (The refusal the reviewer found: nothing wrote the row.)
    bump(&root, "1.0.0-rc.1").unwrap();
    assert_eq!(workspace_version(&root), "1.0.0-rc.1");
    assert_eq!(unreleased_rows(&root), ["1.0.0-rc.1", "0.936.0"]);
    let page = fs::read_to_string(root.join(UNRELEASED_PAGE)).unwrap();
    assert!(
        page.contains("| **v1.0.0-rc.1** | Release cut: 1.0.0-rc.1 |"),
        "{page}"
    );
    // Running it again adds no second row.
    bump(&root, "1.0.0-rc.1").unwrap();
    assert_eq!(unreleased_rows(&root), ["1.0.0-rc.1", "0.936.0"]);

    // The stamp, with nothing pending, leaves the row and the version as they are.
    let plan = xtask::stamp::plan(&root).expect("plan");
    assert!(plan.has_nothing(), "nothing is pending");
    xtask::stamp::apply(&root, &plan, None, |_| unreachable!("nothing to bump")).unwrap();
    assert_eq!(workspace_version(&root), "1.0.0-rc.1");
    assert_eq!(unreleased_rows(&root), ["1.0.0-rc.1", "0.936.0"]);

    // The cut: its own page, sidebar entry and route.
    apply_cut(&root, rc1, "2026-12-20", &[]).unwrap();
    assert!(root.join(release_page(rc1)).is_file());
    assert!(
        root.join("site/src/content/docs/reference/releases/v1-0-0-rc-1.md")
            .is_file()
    );
    let sidebar = fs::read_to_string(root.join(REFERENCE_SIDEBAR)).unwrap();
    assert!(
        sidebar.contains("\"link\": \"/reference/releases/v1-0-0-rc-1/\""),
        "{sidebar}"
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
    assert!(
        unreleased_rows(&root).is_empty(),
        "the cut empties Unreleased"
    );
    // The candidate's page is not the release's.
    assert!(!check_version(&root, "1.0.0").status.success());

    // An increment after the cut is the next candidate; the real script runs under the stamp and
    // finds the stamp's own row, so nothing is written twice.
    fs::write(
        root.join("design/pending/after-cut.md"),
        "---\nlevel: minor\nsurface: internal\nchangelog: Something after the cut\n---\n",
    )
    .unwrap();
    let plan = xtask::stamp::plan(&root).expect("plan");
    xtask::stamp::apply(&root, &plan, None, |v| {
        let out = Command::new("bash")
            .args(["scripts/bump-version.sh", &v.to_string()])
            .current_dir(&root)
            .env("PATH", &path_env)
            .output()?;
        out.status
            .success()
            .then_some(())
            .ok_or_else(|| std::io::Error::other(String::from_utf8_lossy(&out.stderr).into_owned()))
    })
    .unwrap();
    assert_eq!(workspace_version(&root), "1.0.0-rc.2");
    assert_eq!(unreleased_rows(&root), ["1.0.0-rc.2"]);

    // Then the release: bump to 1.0.0 in its own PR, and cut it.
    bump(&root, "1.0.0").unwrap();
    assert_eq!(workspace_version(&root), "1.0.0");
    assert_eq!(unreleased_rows(&root), ["1.0.0", "1.0.0-rc.2"]);
    let plan = xtask::stamp::plan(&root).expect("plan");
    assert!(plan.has_nothing());
    let release = Version::parse("1.0.0").unwrap();
    apply_cut(&root, release, "2026-12-27", &[]).unwrap();
    assert!(
        root.join("site/src/content/docs/reference/releases/v1-0-0.md")
            .is_file()
    );
    let after = check_version(&root, "1.0.0");
    assert!(
        after.status.success(),
        "{}",
        String::from_utf8_lossy(&after.stderr)
    );
    // The Book's banners went back to plain 1.0.
    let book = fs::read_to_string(root.join("site/src/content/docs/book/index.md")).unwrap();
    assert!(book.contains("currently v1.0)"), "{book}");
    assert!(!book.contains("release candidate"), "{book}");

    // And the old failure: with the row missing, the cut still refuses.
    let bare = scratch_for("bare", "0.936.0");
    let err = apply_cut(&bare, rc1, "2026-12-20", &[]).unwrap_err();
    assert!(err.contains("newest increment is v0.936.0"), "{err}");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&bare);
}

/// #5346 review: `1.0.0` straight after `rc.1` was cut (Unreleased is empty, nothing since the
/// candidate): the bump writes the release's own row, so the cut has a newest row to match and
/// `check-release-cut.mjs 1.0.0` passes. The page is `v1-0-0.md`, not the candidate's.
#[test]
fn the_release_is_cut_straight_after_its_last_candidate() {
    if !have_node() {
        return;
    }
    let root = cut_tree("straight");
    let rc1 = Version::parse("1.0.0-rc.1").unwrap();
    bump(&root, "1.0.0-rc.1").unwrap();
    apply_cut(&root, rc1, "2026-12-20", &[]).unwrap();
    assert!(
        unreleased_rows(&root).is_empty(),
        "the candidate's cut emptied Unreleased"
    );

    bump(&root, "1.0.0").unwrap();
    assert_eq!(unreleased_rows(&root), ["1.0.0"]);
    let plan = xtask::stamp::plan(&root).expect("plan");
    assert!(plan.has_nothing());
    let release = Version::parse("1.0.0").unwrap();
    apply_cut(&root, release, "2026-12-27", &[]).unwrap();
    assert!(
        root.join("site/src/content/docs/reference/releases/v1-0-0.md")
            .is_file()
    );
    assert!(
        root.join("site/src/content/docs/reference/releases/v1-0-0-rc-1.md")
            .is_file()
    );
    let after = check_version(&root, "1.0.0");
    assert!(
        after.status.success(),
        "{}",
        String::from_utf8_lossy(&after.stderr)
    );
    let _ = fs::remove_dir_all(&root);
}
