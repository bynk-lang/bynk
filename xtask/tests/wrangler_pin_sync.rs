//! `cargo xtask sync` (S4.1, #4890): the Wrangler version has one source,
//! `bynk-tests/tests/wrangler/package.json`, and the tool copies it. This holds the real tree to
//! it (the check that replaces the bless-and-guard in `bynk-tests`), and runs the case the slice
//! is for: a Dependabot bump edits the manifest and nothing else, and one `sync` leaves no other
//! step to take by hand.

use std::fs;
use std::path::{Path, PathBuf};
use xtask::sync::{
    self, FEATURE_JSON, MANIFEST, PIN_PRINTERS, PIN_WORKFLOWS, PINS_RS, SPEC_SCRIPT, drift,
    is_exact, pinned_version, with_bumped_patch, with_spec_constant, with_spec_tokens,
};

fn real_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn workflow(name: &str) -> String {
    format!(".github/workflows/{name}")
}

/// Every file `sync` reads, relative to the repository root.
fn inputs() -> Vec<String> {
    xtask::sync::input_files(&real_root())
}

/// A scratch copy of the files `sync` reads, so a bump can be tried without touching the tree.
fn scratch_copy(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-pin-sync-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for relative in inputs() {
        let to = dir.join(&relative);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(real_root().join(&relative), &to)
            .unwrap_or_else(|e| panic!("copy {relative}: {e}"));
    }
    dir
}

fn read(root: &Path, relative: &str) -> String {
    fs::read_to_string(root.join(relative)).unwrap_or_else(|e| panic!("read {relative}: {e}"))
}

/// What a Dependabot pull request does: it changes the version in the manifest and nothing else.
fn dependabot_bump(root: &Path, to: &str) {
    let manifest = root.join(MANIFEST);
    let from = pinned_version(root).unwrap();
    let text = fs::read_to_string(&manifest).unwrap();
    assert!(text.contains(&format!("\"wrangler\": \"{from}\"")));
    fs::write(
        manifest,
        text.replace(
            &format!("\"wrangler\": \"{from}\""),
            &format!("\"wrangler\": \"{to}\""),
        ),
    )
    .unwrap();
}

/// The check that fails on drift, over the real tree: every copy of the version matches the
/// manifest, and no workflow writes the version where it can read it.
#[test]
fn the_wrangler_pin_has_no_drift() {
    let drift = drift(&real_root()).unwrap();
    assert!(
        drift.is_empty(),
        "the Wrangler version is out of step with {MANIFEST}: run `cargo xtask sync`\n  {}",
        drift.join("\n  ")
    );
}

/// The acceptance case: edit the manifest only, run `sync`, and every copy moves with it, the
/// feature's version with its script, and the workflows (which read the manifest) not at all.
#[test]
fn a_dependabot_bump_needs_nothing_by_hand_after_sync() {
    let root = scratch_copy("bump");
    let before = pinned_version(&root).unwrap();
    let to = "99.88.77";
    let feature_before = read(&root, FEATURE_JSON);
    let workflows_before: Vec<String> = PIN_WORKFLOWS
        .iter()
        .map(|n| read(&root, &workflow(n)))
        .collect();

    dependabot_bump(&root, to);
    let stale = drift(&root).unwrap();
    assert!(
        stale.iter().any(|l| l.contains(PINS_RS)),
        "a bumped manifest alone leaves the copies behind: {stale:?}"
    );

    let written = sync::apply(&root).unwrap();
    assert!(!written.is_empty(), "sync wrote nothing for a bump");
    assert_eq!(
        drift(&root).unwrap(),
        Vec::<String>::new(),
        "drift after sync"
    );

    assert!(read(&root, PINS_RS).contains(&format!("\"wrangler@{to}\"")));
    for relative in PIN_PRINTERS {
        let text = read(&root, relative);
        assert!(text.contains(&format!("wrangler@{to}")), "{relative}");
        assert!(
            !text.contains(&format!("wrangler@{before}")),
            "{relative} still names the old version"
        );
    }
    assert_eq!(
        read(&root, FEATURE_JSON),
        with_bumped_patch(&with_spec_tokens(
            &feature_before,
            &format!("wrangler@{to}")
        ))
        .unwrap(),
        "the feature's version moves by one patch with its script"
    );
    for (name, was) in PIN_WORKFLOWS.iter().zip(&workflows_before) {
        assert_eq!(
            &read(&root, &workflow(name)),
            was,
            "{name} reads the manifest"
        );
    }

    assert!(
        sync::apply(&root).unwrap().is_empty(),
        "a second sync changes nothing (the feature version is not bumped again)"
    );
    let _ = fs::remove_dir_all(root);
}

/// A bump to a version the manifest does not pin exactly is refused, not copied.
#[test]
fn a_range_in_the_manifest_is_refused() {
    let root = scratch_copy("range");
    dependabot_bump(&root, "^4.169.1");
    let err = drift(&root).unwrap_err();
    assert!(err.contains("an exact version"), "{err}");
    let _ = fs::remove_dir_all(root);
}

/// A workflow that writes the version again, instead of reading the manifest, is drift.
#[test]
fn a_hard_coded_pre_warm_is_drift() {
    let root = scratch_copy("hard");
    let path = root.join(workflow("release.yml"));
    let yaml = fs::read_to_string(&path).unwrap();
    let version = pinned_version(&root).unwrap();
    fs::write(
        &path,
        yaml.replace(
            sync::PREWARM_COMMAND,
            &format!("npx -y wrangler@{version} --version"),
        ),
    )
    .unwrap();
    let found = drift(&root).unwrap();
    assert!(
        found
            .iter()
            .any(|l| l.contains("release.yml") && l.contains("hard-codes")),
        "{found:?}"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn only_an_exact_version_is_a_pin() {
    for exact in ["4.169.1", "0.0.1", "10.20.30"] {
        assert!(is_exact(exact), "{exact}");
    }
    for loose in [
        "4",
        "4.169",
        "^4.169.1",
        "~4.169.1",
        "latest",
        "4.x",
        "4.169.1-beta",
        "",
    ] {
        assert!(!is_exact(loose), "{loose}");
    }
}

#[test]
fn the_pin_is_copied_into_every_install_command_it_appears_in() {
    assert_eq!(
        with_spec_tokens(
            "npm install -g wrangler@4, or wrangler@4.1.0 (in the project); wrangler dev",
            "wrangler@9.9.9"
        ),
        "npm install -g wrangler@9.9.9, or wrangler@9.9.9 (in the project); wrangler dev"
    );
}

/// Prose is edited: a full stop after the pin stays, and a tag that is not a version is not one.
#[test]
fn the_pin_is_rewritten_only_where_it_is_a_version() {
    let to = "wrangler@9.9.9";
    assert_eq!(
        with_spec_tokens("use wrangler@4.1.0.", to),
        "use wrangler@9.9.9."
    );
    assert_eq!(
        with_spec_tokens("(wrangler@4.1.0), wrangler@4", to),
        "(wrangler@9.9.9), wrangler@9.9.9"
    );
    assert_eq!(
        with_spec_tokens("not wrangler@latest nor wrangler@", to),
        "not wrangler@latest nor wrangler@"
    );
}

#[test]
fn the_rust_constant_is_rewritten_in_place() {
    assert_eq!(
        with_spec_constant(
            "a\npub const WRANGLER_SPEC: &str = \"wrangler@4.1.0\";\nb",
            "wrangler@9.9.9"
        )
        .unwrap(),
        "a\npub const WRANGLER_SPEC: &str = \"wrangler@9.9.9\";\nb"
    );
}

#[test]
fn a_changed_pin_raises_the_feature_version_by_one_patch() {
    assert_eq!(
        with_bumped_patch(
            "{\n  \"id\": \"bynk\",\n  \"version\": \"1.1.9\",\n  \"x\": \"2.0.0\"\n}"
        )
        .unwrap(),
        "{\n  \"id\": \"bynk\",\n  \"version\": \"1.1.10\",\n  \"x\": \"2.0.0\"\n}"
    );
}

/// The script the pre-warm steps run prints the manifest's version as an npx spec.
#[test]
fn the_spec_script_prints_the_manifests_version() {
    let root = real_root();
    let version = pinned_version(&root).unwrap();
    let out = std::process::Command::new("bash")
        .arg(SPEC_SCRIPT)
        .current_dir(&root)
        .output();
    match out {
        Ok(out) if out.status.success() => assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("wrangler@{version}")
        ),
        // Linux has `bash` and `node` (the workflow runners do too); another OS may have a
        // `bash` that is not the one the steps use, so there it is not a failure.
        other if cfg!(target_os = "linux") => panic!("{SPEC_SCRIPT} did not run: {other:?}"),
        _ => eprintln!("skipped: could not run {SPEC_SCRIPT}"),
    }
}

/// S4.2 (#4910): `sync --check` is also the check on the other tool pins, so a workflow that writes
/// a version for a tool `tools.toml` owns fails it, with the file and line named.
#[test]
fn a_version_written_for_a_tool_in_tools_toml_fails_the_sync_check() {
    let root = scratch_copy("tools-drift");
    assert_eq!(
        drift(&root).unwrap(),
        Vec::<String>::new(),
        "the copy starts sound"
    );
    let ci = root.join(".github/workflows/ci.yml");
    let text = fs::read_to_string(&ci).unwrap();
    assert!(
        text.contains("tool: nextest\n"),
        "ci.yml installs nextest without a version"
    );
    fs::write(
        &ci,
        text.replacen("tool: nextest\n", "tool: nextest@0.8\n", 1),
    )
    .unwrap();
    let found = drift(&root).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("ci.yml:") && found[0].contains("names a version for `nextest`"),
        "{found:?}"
    );
    let _ = fs::remove_dir_all(root);
}

/// `--root` runs the tool built from one tree over another checkout, which is how
/// `dependabot-sync.yml` syncs a pull request without running anything from it: the other tree is
/// changed, and this one is not.
#[test]
fn sync_runs_over_another_checkout_with_root() {
    let other = scratch_copy("root");
    dependabot_bump(&other, "99.88.77");
    let own_pins = read(&real_root(), PINS_RS);
    let run = |extra: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg("sync")
            .args(extra)
            .arg("--root")
            .arg(&other)
            .output()
            .expect("run xtask")
    };
    assert!(
        !run(&["--check"]).status.success(),
        "the bumped tree is behind"
    );
    let out = run(&[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        run(&["--check"]).status.success(),
        "the bumped tree is in step after sync"
    );
    assert!(read(&other, PINS_RS).contains("wrangler@99.88.77"));
    assert_eq!(
        read(&real_root(), PINS_RS),
        own_pins,
        "the tree the tool is in is untouched"
    );
    let _ = fs::remove_dir_all(other);
}

/// What a Dependabot bump of `mysql2` does: it changes the runtime manifest and its lock, and
/// nothing else. `sync` carries the version to `bynk-std` and to every blessed fixture that prints it.
#[test]
fn a_mysql2_bump_is_completed_by_sync() {
    let other = scratch_copy("mysql2");
    let manifest = other.join(sync::TYPESCRIPT_MANIFEST);
    let from = sync::runtime_pin(&other, sync::MYSQL2).unwrap();
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        text.replace(
            &format!("\"mysql2\": \"{from}\""),
            "\"mysql2\": \"99.88.77\"",
        ),
    )
    .unwrap();
    let behind = drift(&other).unwrap();
    assert!(
        behind.iter().any(|l| l.contains(sync::FIRST_PARTY_RS)),
        "{behind:?}"
    );
    assert!(
        behind
            .iter()
            .any(|l| l.contains("fixtures") && l.contains("package.json")),
        "{behind:?}"
    );
    let written = sync::apply(&other).unwrap();
    assert!(written.len() >= 2, "{written:?}");
    assert_eq!(drift(&other).unwrap(), Vec::<String>::new());
    assert!(
        read(&other, sync::FIRST_PARTY_RS)
            .contains("package: \"mysql2\",\n        version: \"99.88.77\""),
        "bynk-std carries the new version"
    );
    let fixtures = sync::fixture_manifests(&other, sync::MYSQL2);
    assert!(
        !fixtures.is_empty(),
        "the fixtures that print mysql2 are found"
    );
    for relative in fixtures {
        let text = read(&other, &relative);
        assert!(text.contains("\"mysql2\": \"99.88.77\""), "{relative}");
        assert!(
            !text.contains(&format!("\"mysql2\": \"{from}\"")),
            "{relative}"
        );
    }
    // The other first-party pins are not touched.
    assert!(read(&other, sync::FIRST_PARTY_RS).contains("package: \"postgres\","));
    let _ = fs::remove_dir_all(other);
}

#[test]
fn the_dependency_rewrites_leave_other_packages_and_text_alone() {
    let json = "{\n  \"dependencies\": {\n    \"mysql2\": \"3.27.0\",\n    \"mysql2-extra\": \"1.0.0\"\n  }\n}\n";
    assert_eq!(
        sync::with_dependency_version(json, "mysql2", "4.0.0"),
        json.replace("3.27.0", "4.0.0")
    );
    let rs = "package: \"postgres\",\n version: \"4.3.0\",\n package: \"mysql2\",\n version: \"3.27.0\",\n";
    assert_eq!(
        sync::with_first_party_version(rs, "mysql2", "3.28.0").unwrap(),
        rs.replace("3.27.0", "3.28.0")
    );
    assert!(sync::with_first_party_version(rs, "nope", "1.0.0").is_err());
}
