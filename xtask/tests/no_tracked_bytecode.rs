//! #4926: no Python bytecode is tracked. Running `scripts/ci/*.py` writes `__pycache__/*.pyc` beside the
//! script, and one such file was committed once (with `due-check.py`) because `.gitignore` had no rule.
//! `.gitignore` now ignores it; this fails if one is tracked again, whatever the way it got in.

use std::path::PathBuf;
use std::process::Command;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The tracked files that are Python bytecode or sit in a `__pycache__` directory.
fn bytecode(files: &str) -> Vec<&str> {
    files
        .lines()
        .filter(|f| f.ends_with(".pyc") || f.split('/').any(|part| part == "__pycache__"))
        .collect()
}

#[test]
fn no_python_bytecode_is_tracked() {
    let out = Command::new("git")
        .args(["ls-files"])
        .current_dir(repo())
        .output()
        .expect("run git ls-files");
    assert!(out.status.success(), "git ls-files failed");
    let files = String::from_utf8(out.stdout).expect("utf-8 file names");
    let found = bytecode(&files);
    assert!(
        found.is_empty(),
        "Python bytecode is tracked (git rm --cached it): {found:?}"
    );
}

#[test]
fn the_checker_names_bytecode_and_nothing_else() {
    let listing = "a.py\nscripts/ci/__pycache__/due-check.cpython-313.pyc\nx/y.pyc\nz/__pycache__/q\nnotes/pycache.md\n";
    assert_eq!(
        bytecode(listing),
        vec![
            "scripts/ci/__pycache__/due-check.cpython-313.pyc",
            "x/y.pyc",
            "z/__pycache__/q"
        ]
    );
}

#[test]
fn gitignore_ignores_bytecode() {
    let ignore = std::fs::read_to_string(repo().join(".gitignore")).expect("read .gitignore");
    for rule in ["__pycache__/", "*.pyc"] {
        assert!(ignore.lines().any(|l| l.trim() == rule), "{rule} missing");
    }
}
