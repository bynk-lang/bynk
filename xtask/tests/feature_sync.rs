//! `cargo xtask sync` and the Dev Container feature (S4.3, #4945): the feature's `version` moves
//! with what ships, and a pin bump moves the script, the version and the lock together.
//!
//! Each case works on a scratch copy of the files `sync` reads, so a bump or a hand edit can be
//! tried without touching the tree. The real tree is held in step by `wrangler_pin_sync`.

use std::fs;
use std::path::{Path, PathBuf};
use xtask::feature_lock::{self, State};
use xtask::sync::{
    self, FEATURE_JSON, FEATURE_SCRIPT, LOCK, MANIFEST, PIN_PRINTERS, PIN_WORKFLOWS, PINS_RS,
    SPEC_SCRIPT, TYPESCRIPT_MAJOR_FILE, TYPESCRIPT_MANIFEST, drift, feature_state,
};

fn real_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn inputs() -> Vec<String> {
    let mut files = vec![
        MANIFEST.to_string(),
        PINS_RS.to_string(),
        SPEC_SCRIPT.to_string(),
        TYPESCRIPT_MANIFEST.to_string(),
        TYPESCRIPT_MAJOR_FILE.to_string(),
        LOCK.to_string(),
    ];
    files.extend(PIN_PRINTERS.iter().map(|p| p.to_string()));
    files.extend(
        PIN_WORKFLOWS
            .iter()
            .map(|n| format!(".github/workflows/{n}")),
    );
    files.extend(xtask::tools::input_files(&real_root()));
    files.sort();
    files.dedup();
    files
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-feature-sync-{}-{tag}", std::process::id()));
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

fn write(root: &Path, relative: &str, text: &str) {
    fs::write(root.join(relative), text).unwrap();
}

fn version(root: &Path) -> String {
    feature_lock::feature_version(&read(root, FEATURE_JSON)).unwrap()
}

fn lock(root: &Path) -> feature_lock::Lock {
    feature_lock::parse(&read(root, LOCK)).unwrap()
}

/// The tree is in step: nothing to check and nothing for `sync` to do.
fn assert_in_step(root: &Path) {
    assert_eq!(drift(root).unwrap(), Vec::<String>::new());
    assert!(sync::plan(root).unwrap().is_empty());
    assert_eq!(feature_state(root).unwrap(), State::InStep);
}

/// The next patch of `1.2.3`: `1.2.4`.
fn next_patch(v: &str) -> String {
    let mut parts: Vec<u64> = v.split('.').map(|n| n.parse().unwrap()).collect();
    *parts.last_mut().unwrap() += 1;
    parts
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

fn bump_wrangler(root: &Path) {
    let from = sync::pinned_version(root).unwrap();
    let to = "99.0.0";
    let text = read(root, MANIFEST);
    write(
        root,
        MANIFEST,
        &text.replace(
            &format!("\"wrangler\": \"{from}\""),
            &format!("\"wrangler\": \"{to}\""),
        ),
    );
}

fn bump_typescript_patch(root: &Path) -> String {
    let from = sync::typescript_version(root).unwrap();
    let to = next_patch(&from);
    let text = read(root, TYPESCRIPT_MANIFEST);
    write(
        root,
        TYPESCRIPT_MANIFEST,
        &text.replace(
            &format!("\"typescript\": \"{from}\""),
            &format!("\"typescript\": \"{to}\""),
        ),
    );
    to
}

#[test]
fn the_real_tree_has_the_feature_in_step_with_its_lock() {
    assert_eq!(feature_state(&real_root()).unwrap(), State::InStep);
}

#[test]
fn a_wrangler_bump_changes_the_script_the_version_and_the_lock_together() {
    let root = scratch("wrangler");
    let before = version(&root);
    let script_before = read(&root, FEATURE_SCRIPT);
    bump_wrangler(&root);
    assert!(
        drift(&root)
            .unwrap()
            .iter()
            .any(|l| l.contains(FEATURE_SCRIPT)),
        "a Dependabot bump is drift until sync runs"
    );
    sync::apply(&root).unwrap();
    assert_ne!(read(&root, FEATURE_SCRIPT), script_before);
    assert!(read(&root, FEATURE_SCRIPT).contains("wrangler@99.0.0"));
    assert_eq!(version(&root), next_patch(&before), "one patch, once");
    assert_eq!(lock(&root).version, version(&root));
    assert_in_step(&root);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_typescript_patch_follows_its_manifest_and_moves_the_version_and_lock() {
    let root = scratch("ts-patch");
    let before = version(&root);
    let to = bump_typescript_patch(&root);
    assert!(
        drift(&root)
            .unwrap()
            .iter()
            .any(|l| l.contains(FEATURE_SCRIPT))
    );
    sync::apply(&root).unwrap();
    assert!(read(&root, FEATURE_SCRIPT).contains(&format!("TYPESCRIPT_SPEC=\"typescript@{to}\"")));
    assert_eq!(version(&root), next_patch(&before));
    assert_eq!(lock(&root).version, version(&root));
    assert_in_step(&root);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_typescript_major_that_was_not_tested_is_refused_and_nothing_is_written() {
    let root = scratch("ts-major");
    let from = sync::typescript_version(&root).unwrap();
    let text = read(&root, TYPESCRIPT_MANIFEST);
    write(
        &root,
        TYPESCRIPT_MANIFEST,
        &text.replace(
            &format!("\"typescript\": \"{from}\""),
            "\"typescript\": \"99.0.0\"",
        ),
    );
    let script = read(&root, FEATURE_SCRIPT);
    let json = read(&root, FEATURE_JSON);
    for message in [
        sync::plan(&root).unwrap_err(),
        sync::apply(&root).unwrap_err(),
        drift(&root).unwrap_err(),
    ] {
        assert!(
            message.contains("TYPESCRIPT_MAJOR_TESTED") && message.contains("deliberately"),
            "{message}"
        );
    }
    assert_eq!(read(&root, FEATURE_SCRIPT), script, "sync wrote nothing");
    assert_eq!(read(&root, FEATURE_JSON), json);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn raising_the_tested_major_deliberately_lets_the_feature_follow_it() {
    let root = scratch("ts-raised");
    let from = sync::typescript_version(&root).unwrap();
    let text = read(&root, TYPESCRIPT_MANIFEST);
    write(
        &root,
        TYPESCRIPT_MANIFEST,
        &text.replace(
            &format!("\"typescript\": \"{from}\""),
            "\"typescript\": \"99.0.0\"",
        ),
    );
    let lib = read(&root, TYPESCRIPT_MAJOR_FILE);
    let head = "pub const TYPESCRIPT_MAJOR_TESTED: u32 = ";
    let at = lib.find(head).unwrap() + head.len();
    let end = at + lib[at..].find(';').unwrap();
    write(
        &root,
        TYPESCRIPT_MAJOR_FILE,
        &format!("{}99{}", &lib[..at], &lib[end..]),
    );
    sync::apply(&root).unwrap();
    assert!(read(&root, FEATURE_SCRIPT).contains("typescript@99.0.0"));
    assert_in_step(&root);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_hand_edit_of_the_script_without_a_bump_fails_the_check_and_sync_raises_the_version() {
    let root = scratch("script-edit");
    let before = version(&root);
    let script = read(&root, FEATURE_SCRIPT);
    write(&root, FEATURE_SCRIPT, &format!("{script}# an edit\n"));
    assert_eq!(feature_state(&root).unwrap(), State::ChangedWithoutBump);
    let found = drift(&root).unwrap();
    assert!(
        found
            .iter()
            .any(|l| l.contains(LOCK) && l.contains("did not")),
        "{found:?}"
    );
    sync::apply(&root).unwrap();
    assert_eq!(version(&root), next_patch(&before), "one patch");
    assert_in_step(&root);
    // Run again: nothing more to do, so the version does not creep.
    assert!(sync::apply(&root).unwrap().is_empty());
    assert_eq!(version(&root), next_patch(&before));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_hand_edit_of_the_feature_manifest_without_a_bump_fails_the_check_too() {
    let root = scratch("json-edit");
    let before = version(&root);
    let json = read(&root, FEATURE_JSON);
    write(
        &root,
        FEATURE_JSON,
        &json.replace("Bynk toolchain", "The Bynk toolchain"),
    );
    assert_eq!(feature_state(&root).unwrap(), State::ChangedWithoutBump);
    assert!(!drift(&root).unwrap().is_empty());
    sync::apply(&root).unwrap();
    assert_eq!(version(&root), next_patch(&before));
    assert_in_step(&root);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_version_bump_with_no_change_to_ship_fails_the_check() {
    let root = scratch("bump-only");
    let before = version(&root);
    let json = read(&root, FEATURE_JSON);
    write(
        &root,
        FEATURE_JSON,
        &json.replace(
            &format!("\"version\": \"{before}\""),
            &format!("\"version\": \"{}\"", next_patch(&before)),
        ),
    );
    assert_eq!(feature_state(&root).unwrap(), State::BumpedWithoutChange);
    let found = drift(&root).unwrap();
    assert!(
        found
            .iter()
            .any(|l| l.contains(LOCK) && l.contains("did not change")),
        "{found:?}"
    );
    // `sync` records the pair as it stands and does not raise the version again.
    sync::apply(&root).unwrap();
    assert_eq!(version(&root), next_patch(&before));
    assert_in_step(&root);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_edit_and_a_bump_by_hand_with_a_stale_lock_fail_until_the_lock_is_recorded() {
    let root = scratch("stale-lock");
    let before = version(&root);
    let script = read(&root, FEATURE_SCRIPT);
    write(&root, FEATURE_SCRIPT, &format!("{script}# an edit\n"));
    let json = read(&root, FEATURE_JSON);
    write(
        &root,
        FEATURE_JSON,
        &json.replace(
            &format!("\"version\": \"{before}\""),
            &format!("\"version\": \"{}\"", next_patch(&before)),
        ),
    );
    assert_eq!(feature_state(&root).unwrap(), State::LockStale);
    assert!(!drift(&root).unwrap().is_empty());
    sync::apply(&root).unwrap();
    assert_eq!(
        version(&root),
        next_patch(&before),
        "the person's bump stands: no second one"
    );
    assert_in_step(&root);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_missing_lock_fails_the_check_and_sync_records_the_pair_without_a_bump() {
    let root = scratch("no-lock");
    let before = version(&root);
    fs::remove_file(root.join(LOCK)).unwrap();
    assert_eq!(feature_state(&root).unwrap(), State::NoLock);
    assert!(drift(&root).unwrap().iter().any(|l| l.contains(LOCK)));
    sync::apply(&root).unwrap();
    assert_eq!(version(&root), before);
    assert_in_step(&root);
    let _ = fs::remove_dir_all(&root);
}

/// The feature is published from `features/src/bynk`, whatever is in that directory. The lock
/// records what ships and must not ship with it.
#[test]
fn the_lock_is_not_in_the_published_feature_directory() {
    let published = Path::new(FEATURE_SCRIPT).parent().unwrap();
    assert!(
        !Path::new(LOCK).starts_with(published),
        "{LOCK} is inside {}",
        published.display()
    );
    let mut files: Vec<String> = fs::read_dir(real_root().join(published))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert_eq!(files, ["devcontainer-feature.json", "install.sh"]);
    assert!(!files.iter().any(|f| f.ends_with(".lock")));
    // The publish workflow names the directory, so the lock beside it is not part of it.
    let workflow =
        fs::read_to_string(real_root().join(".github/workflows/devcontainer-feature-publish.yml"))
            .unwrap();
    assert!(
        workflow.contains("features/src"),
        "the publish workflow names the feature source"
    );
}
