//! #4926: no Python bytecode is tracked. Running `scripts/ci/*.py` writes `__pycache__/*.pyc` beside the
//! script, and one such file was committed once (with `due-check.py`) because `.gitignore` had no rule.
//! `.gitignore` now ignores it; this fails if one is tracked again, whatever the way it got in.

use std::process::Command;

/// The tracked files that are Python bytecode or sit in a `__pycache__` directory, from a NUL-separated
/// listing (`git ls-files -z`: without it git quotes a path with non-ASCII or special characters, so
/// `"dir/caf\303\251.pyc"` would not end in `.pyc`).
fn bytecode(files: &str) -> Vec<&str> {
    files
        .split('\0')
        .filter(|f| f.ends_with(".pyc") || f.split('/').any(|part| part == "__pycache__"))
        .collect()
}

#[test]
fn no_python_bytecode_is_tracked() {
    let out = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(xtask::repo_root())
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
    let listing = "a.py\0scripts/ci/__pycache__/due-check.cpython-313.pyc\0x/y.pyc\0z/__pycache__/q\0notes/pycache.md\0dir/café.pyc\0";
    assert_eq!(
        bytecode(listing),
        vec![
            "scripts/ci/__pycache__/due-check.cpython-313.pyc",
            "x/y.pyc",
            "z/__pycache__/q",
            "dir/café.pyc"
        ]
    );
}

#[test]
fn gitignore_ignores_bytecode() {
    let ignore =
        std::fs::read_to_string(xtask::repo_root().join(".gitignore")).expect("read .gitignore");
    for rule in ["__pycache__/", "*.pyc"] {
        assert!(ignore.lines().any(|l| l.trim() == rule), "{rule} missing");
    }
}
