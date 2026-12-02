//! `cargo xtask os-probe` (S2.4, #4909; D5): the registry of product files that use an OS API.
//! The real tree has an entry for each; a new OS-using file without one fails; the stale, the
//! reasonless and the growing are named; and the probe fails closed when the OS tier's list cannot be
//! had. The nextest-backed half (`--covers`) runs in CI's `test-system` job, where nextest and the
//! test binaries exist.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use xtask::os_surface::{
    Entry, REGISTRY, Registry, covers_problems, growth_problems, load, problems, registry_at, scan,
};

fn real_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[test]
fn the_real_tree_has_an_entry_for_every_os_using_file() {
    let root = real_root();
    let registry = load(&root).expect("the registry parses");
    let scanned = scan(&root);
    let found = problems(&registry, &scanned);
    assert_eq!(
        found,
        Vec::<String>::new(),
        "classify the file (`covers` or `exempt`) in {REGISTRY}, or prune with `cargo xtask os-probe --apply`"
    );
    // Not vacuous: the baseline holds the files the survey found (D5 estimated 132; the scan, which
    // leaves out `#[cfg(test)]` modules and prose, finds fewer), and the ceiling is the undecided count.
    assert!(scanned.len() > 50, "the scan found {}", scanned.len());
    assert!(registry.triage().len() <= registry.triage_ceiling);
}

#[test]
fn the_command_passes_on_the_real_tree() {
    let out = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("os-probe")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("OS-using files, each with an entry"),
        "{said}"
    );
}

/// A scratch workspace: crates are directories with a manifest and a `src/`.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("bynk-os-surface-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    fn file(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn krate(&self, name: &str) {
        self.file(&format!("{name}/Cargo.toml"), "[package]\nname = \"x\"\n");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn empty_registry() -> Registry {
    Registry {
        triage_ceiling: 0,
        files: Default::default(),
    }
}

/// The acceptance test of the slice: a new OS-using file with no entry fails the probe.
#[test]
fn a_new_os_using_file_without_an_entry_fails() {
    let s = Scratch::new("new-file");
    s.krate("app");
    s.file("app/src/lib.rs", "pub fn f() {}\n");
    assert_eq!(
        problems(&empty_registry(), &scan(&s.0)),
        Vec::<String>::new()
    );
    s.file(
        "app/src/files.rs",
        "pub fn read() { let _ = std::fs::read(\"x\"); }\n",
    );
    let found = problems(&empty_registry(), &scan(&s.0));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("app/src/files.rs")
            && found[0].contains("no entry")
            && found[0].contains("cannot be added as `triage`"),
        "{found:?}"
    );
    // Deciding it (an exempt with a reason) passes; the same file as `triage` over the ceiling fails.
    let mut r = empty_registry();
    r.files.insert(
        "app/src/files.rs".into(),
        Entry::Exempt("reads a path it is given".into()),
    );
    assert_eq!(problems(&r, &scan(&s.0)), Vec::<String>::new());
    r.files.insert("app/src/files.rs".into(), Entry::Triage);
    assert_eq!(
        problems(&r, &scan(&s.0)).len(),
        1,
        "triage past a ceiling of 0"
    );
}

#[test]
fn test_code_tooling_and_prose_are_not_the_surface() {
    let s = Scratch::new("skips");
    s.krate("app");
    s.krate("xtask");
    s.krate("bynk-tests");
    let os = "pub fn f() { let _ = std::fs::read(\"x\"); }\n";
    // Not product code: the repo's tooling and its test crate.
    s.file("xtask/src/lib.rs", os);
    s.file("bynk-tests/src/lib.rs", os);
    // Test code in a product crate: a `tests.rs`, a `*_tests.rs`, a `tests/` directory, a module
    // declared `#[cfg(test)] mod x;`, and an inline `#[cfg(test)] mod`.
    s.file("app/src/tests.rs", os);
    s.file("app/src/deploy_tests.rs", os);
    s.file("app/src/tests/inner.rs", os);
    s.file("app/src/support.rs", os);
    s.file("app/src/lib.rs", "#[cfg(test)]\nmod support;\n#[cfg(test)]\nmod inline {\n    fn t() { std::fs::read(\"x\"); }\n}\n// std::fs in prose\npub fn f() {}\n");
    assert_eq!(scan(&s.0), Default::default(), "{:?}", scan(&s.0));
    // Product code after a test module counts.
    s.file("app/src/lib.rs", "#[cfg(test)]\nmod support;\n#[cfg(test)]\nmod inline {\n    fn t() {}\n}\npub fn f() { let _ = std::process::Command::new(\"sh\"); }\n");
    assert_eq!(
        scan(&s.0).into_iter().collect::<Vec<_>>(),
        ["app/src/lib.rs"]
    );
}

#[test]
fn a_stale_entry_an_empty_exempt_and_too_much_triage_are_named() {
    let s = Scratch::new("stale");
    s.krate("app");
    s.file(
        "app/src/a.rs",
        "pub fn f() { let _ = std::fs::read(\"x\"); }\n",
    );
    s.file(
        "app/src/b.rs",
        "pub fn f() { let _ = std::fs::read(\"x\"); }\n",
    );
    let mut r = empty_registry();
    r.files
        .insert("app/src/a.rs".into(), Entry::Exempt(String::new()));
    r.files.insert("app/src/b.rs".into(), Entry::Triage);
    r.files.insert("app/src/gone.rs".into(), Entry::Triage);
    let found = problems(&r, &scan(&s.0));
    let all = found.join("\n");
    assert!(
        all.contains("app/src/a.rs: an `exempt` needs a reason"),
        "{all}"
    );
    assert!(
        all.contains("app/src/gone.rs") && all.contains("gone or no longer uses"),
        "{all}"
    );
    assert!(
        all.contains("2 files are `triage` but `triage_ceiling` is 0"),
        "{all}"
    );
}

/// `covers` is checked against nextest's list of the OS tier, and the probe fails closed: a list that
/// cannot be had, or is empty, is a failure, never a pass.
#[test]
fn covers_fails_closed_when_the_os_tier_list_cannot_be_had() {
    let mut r = empty_registry();
    r.files.insert(
        "app/src/a.rs".into(),
        Entry::Covers(vec!["app::os_a spawns".into()]),
    );
    let mut listed = std::collections::BTreeSet::new();
    assert!(covers_problems(&r, &listed)[0].contains("lists no tests"));
    listed.insert("app::os_a spawns".to_string());
    assert_eq!(covers_problems(&r, &listed), Vec::<String>::new());
    // And `cargo nextest list` that cannot run (here, in a directory that does not exist) is an error.
    let err = xtask::tiers::list(Path::new("/no/such/directory/for/nextest"), "ci-os-tier");
    assert!(err.is_err(), "{err:?}");
}

fn git(root: &Path, args: &[&str]) {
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
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The ratchet against a base revision: with a real git history, `triage` can only fall.
#[test]
fn the_ratchet_reads_the_registry_at_a_base_revision() {
    let s = Scratch::new("ratchet");
    git(&s.0, &["init", "-q", "-b", "main"]);
    s.file("README", "x\n");
    git(&s.0, &["add", "-A"]);
    git(&s.0, &["commit", "-q", "-m", "before the registry"]);
    git(&s.0, &["tag", "before"]);
    // No registry at the base: nothing to compare with.
    assert_eq!(registry_at(&s.0, "before").unwrap(), None);
    // a revision that does not resolve is an error, never "no registry"
    let err = registry_at(&s.0, "origin/mian").unwrap_err();
    assert!(
        err.contains("origin/mian") && err.contains("does not resolve"),
        "{err}"
    );
    // The registry as committed.
    let text = "triage_ceiling = 2\n[files.\"a/src/x.rs\"]\ntriage = true\n[files.\"a/src/y.rs\"]\ntriage = true\n";
    s.file(REGISTRY, text);
    git(&s.0, &["add", "-A"]);
    git(&s.0, &["commit", "-q", "-m", "baseline"]);
    git(&s.0, &["tag", "baseline"]);
    let base = registry_at(&s.0, "baseline")
        .unwrap()
        .expect("a registry at the base");
    assert_eq!(base.triage_ceiling, 2);
    // A change that decides one file and lowers the ceiling is fine ...
    let fine = xtask::os_surface::parse(
        "triage_ceiling = 1\n[files.\"a/src/x.rs\"]\ntriage = true\n[files.\"a/src/y.rs\"]\nexempt = \"why\"\n",
    )
    .unwrap();
    assert_eq!(growth_problems(&fine, &base), Vec::<String>::new());
    // ... one that adds a triage entry or raises the ceiling is not.
    let grown = xtask::os_surface::parse(
        "triage_ceiling = 3\n[files.\"a/src/x.rs\"]\ntriage = true\n[files.\"a/src/z.rs\"]\ntriage = true\n",
    )
    .unwrap();
    assert_eq!(growth_problems(&grown, &base).len(), 2);
    // A registry that does not parse at the base is an error naming the revision.
    s.file(REGISTRY, "not = [valid\n");
    git(&s.0, &["add", "-A"]);
    git(&s.0, &["commit", "-q", "-m", "broken"]);
    let err = registry_at(&s.0, "HEAD").unwrap_err();
    assert!(err.contains("the registry at HEAD"), "{err}");
}
