//! Drift guard: every file under `design/pending/` is valid against the format.
//!
//! This runs under `cargo nextest run --workspace` (the main `test` job, and the
//! local full gate) and under `cargo test -p xtask` (the `drift` job, for a
//! `design/pending/`-only PR that the `rust`-filtered `test` job would skip). So
//! a malformed pending file cannot reach `main` by either path.

#[test]
fn design_pending_files_are_valid() {
    match xtask::check_all() {
        Ok(_) => {}
        Err(errors) => panic!(
            "design/pending contains invalid pending-increment file(s):\n  {}\n\n\
             See design/pending/README.md for the format.",
            errors.join("\n  ")
        ),
    }
}

/// The committed ledger of stamped files (#4319) is well formed: sixteen-hex hashes, real
/// versions, and no file recorded twice. The stamp refuses a file only on a slug-and-hash match,
/// so a malformed line would silently stop protecting its slug.
#[test]
fn the_stamped_ledger_is_well_formed() {
    let root = xtask::repo_root();
    let text = std::fs::read_to_string(root.join(xtask::stamped::LEDGER_PATH))
        .expect("design/stamped.txt exists");
    let entries = xtask::stamped::parse(&text);
    let data_lines = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .count();
    assert_eq!(entries.len(), data_lines, "every ledger line parses");
    assert!(entries.len() > 1000, "the history was back-filled");
    let mut seen = std::collections::BTreeSet::new();
    for e in &entries {
        assert!(
            e.hash.len() == 16 && e.hash.chars().all(|c| c.is_ascii_hexdigit()),
            "{}: bad hash {:?}",
            e.slug,
            e.hash
        );
        let as_pr = |s: &str| {
            s.strip_prefix('#')
                .is_some_and(|n| n.parse::<u32>().is_ok())
        };
        assert!(
            as_pr(&e.stamped_as)
                || e.stamped_as == "-"
                || xtask::stamp::Version::parse(&e.stamped_as).is_some(),
            "{}: neither a pull request nor a version: {:?}",
            e.slug,
            e.stamped_as
        );
        assert!(
            seen.insert((e.slug.clone(), e.hash.clone())),
            "{} is recorded twice",
            e.slug
        );
    }
}

/// Track slice S2: the wire rule compares two revisions, so it runs over a real repository. It asks
/// only about the change's own pending files, and only once the promise is in force.
#[test]
fn a_wire_break_needs_a_new_wire_version_from_1_0_0() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("wire-rule");
    let _ = std::fs::remove_dir_all(&root);
    let write = |rel: &str, text: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let git = |args: &[&str]| run_git(&root, args);
    let version = |v: &str| {
        write(
            "Cargo.toml",
            &format!("[workspace.package]\nversion = \"{v}\"\n"),
        );
    };
    let page = |v: u32| {
        write(
            xtask::surface::WIRE_FORMAT_PAGE,
            &format!("---\ntitle: Wire format (version {v})\n---\n"),
        );
    };
    let broken =
        "---\nlevel: minor\nsurface: wire\nchangelog: x\nbreaking: a header is renamed\n---\n";
    version("1.1.0");
    page(1);
    write("design/pending/README.md", "The format.\n");
    write("design/pending/merged-before.md", broken);
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "base"]);

    let check = || xtask::surface::check_wire_against(&root, "HEAD");
    assert_eq!(check(), Ok(()), "another change's break is not this one's");
    write("design/pending/mine.md", broken);
    let errors = check().unwrap_err();
    assert!(
        errors.len() == 1 && errors[0].starts_with("mine.md:"),
        "{errors:?}"
    );
    page(2);
    assert_eq!(check(), Ok(()));
    page(1);
    version("1.0.0-rc.27");
    assert_eq!(check(), Ok(()), "a candidate may still break it");
    version("1.1.0");
    assert!(
        xtask::surface::check_wire_against(&root, "no-such-rev").is_err(),
        "an unreadable base is never a pass"
    );
}

/// A release ships everything merged, so the change that cuts it may leave no pending file. A
/// change that merges after the cut, or that moves `main` on, is not a cut.
#[test]
fn a_change_that_cuts_a_release_leaves_no_pending_file() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cut-rule");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("design/pending")).unwrap();
    let git = |args: &[&str]| run_git(&root, args);
    let version = |v: &str| {
        let text = format!("[workspace.package]\nversion = \"{v}\"\n");
        std::fs::write(root.join("Cargo.toml"), text).unwrap();
    };
    let late = root.join("design/pending/late.md");
    std::fs::write(root.join("design/pending/README.md"), "The format.\n").unwrap();
    std::fs::write(&late, "merged after the last stamp\n").unwrap();
    version("1.0.0-rc.27.dev");
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "base"]);

    let check = |base: &str| xtask::release_pages::check_cut_against(&root, base);
    assert_eq!(check("HEAD"), Ok(()), "a development version is no release");
    for cut in ["1.0.0-rc.28", "1.0.0"] {
        version(cut);
        let errors = check("HEAD").unwrap_err();
        assert!(
            errors[0].contains(&format!("cuts v{cut}")) && errors[0].contains("late.md"),
            "{errors:?}"
        );
    }
    assert!(
        check("no-such-rev").is_err(),
        "an unreadable base is never a pass"
    );
    std::fs::remove_file(&late).unwrap();
    assert_eq!(check("HEAD"), Ok(()));

    git(&["add", "-A"]);
    git(&["commit", "-qm", "cut"]);
    std::fs::write(&late, "merged after the cut\n").unwrap();
    assert_eq!(check("HEAD"), Ok(()), "the version did not move");
    version("1.1.0-dev");
    assert_eq!(check("HEAD"), Ok(()), "moving main on is no release");
}

/// #5626: the list of public names is compared over a real repository too: against the change's own
/// pending file, and with the corpus's sources read from the tree.
#[test]
fn a_change_to_the_public_names_is_declared() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("names-rule");
    let _ = std::fs::remove_dir_all(&root);
    let write = |rel: &str, text: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let git = |args: &[&str]| run_git(&root, args);
    let source = |extra: &str| {
        write(
            "bynk-tests/compat/sources.toml",
            &format!("[[project]]\nname = \"p\"\nfrom = \"p\"\n{extra}"),
        );
    };
    let mine = |front: &str| {
        write(
            "design/pending/mine.md",
            &format!("---\nchangelog: x\n{front}---\n"),
        );
    };
    let list = xtask::public_surface::LIST_PATH;
    let reason = "level: minor\nsurface: stable-core\nungated: one meaning\n";
    write(
        "Cargo.toml",
        "[workspace.package]\nversion = \"1.2.0-dev\"\n",
    );
    source("");
    write("design/pending/README.md", "The format.\n");
    write(
        "design/pending/merged-before.md",
        &format!("---\nchangelog: x\n{reason}---\n"),
    );
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "before the list"]);

    let check = || xtask::public_surface::check_against(&root, "HEAD");
    let refused = |says: &str| {
        let errors = check().unwrap_err();
        assert!(
            errors.len() == 2 && errors[1].contains(says),
            "{says}: {errors:?}"
        );
    };
    write(list, "experimental bynk.sql.typed 1.0\n");
    assert_eq!(check(), Ok(()), "the change that adds the list");
    git(&["add", "-A"]);
    git(&["commit", "-qm", "base"]);

    // The case this is for: a new name with no gate, from an author who did not notice.
    write(
        list,
        "experimental bynk.sql.typed 1.0\nstable bynk.List.chunk 1.2\n",
    );
    refused("`bynk.List.chunk` is new");
    mine("level: patch\nsurface: internal\n");
    refused("`bynk.List.chunk` is new");
    mine(reason);
    assert_eq!(check(), Ok(()));

    write(list, "closed bynk.sql.typed stable 1.2\n");
    mine("level: minor\nsurface: stable-core\nstabilises: bynk.sql.typed\n");
    refused("no program in the compatibility corpus");
    source("stabilises = [\"bynk.sql.typed\"]\n");
    assert_eq!(check(), Ok(()));

    std::fs::remove_file(root.join(list)).unwrap();
    assert!(check().is_err(), "deleting the list is never a pass");
    assert!(
        xtask::public_surface::check_against(&root, "no-such-rev").is_err(),
        "an unreadable base is never a pass"
    );
}

fn run_git(root: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}
