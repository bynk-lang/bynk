//! Standard-library slice 4 (#5340, Q6): the deprecated `bynk.list`, `bynk.map`, `bynk.set` and
//! `bynk.string` commons are removed. A `uses` of one is `bynk.uses.unknown_commons`, and the note
//! is what an upgrader reads: what replaced it, and the fix to run on the last release that still
//! had it. Over the real binary, so the wiring from the unit table to the diagnostic is covered.

use std::path::PathBuf;
use std::process::{Command, Stdio};

const REMOVED: &[(&str, &str)] = &[
    ("bynk.list", "the `List` methods"),
    ("bynk.map", "the `Map` methods"),
    ("bynk.set", "the `Set` methods"),
    ("bynk.string", "`List[String]`'s `parts.join(sep)`"),
];

fn check(unit: &str) -> (i32, String) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("removed_commons")
        .join(unit);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("bynk.toml"), "[project]\nname = \"demo\"\n").unwrap();
    std::fs::write(
        dir.join("src/demo.bynk"),
        format!("commons demo\n\nuses {unit}\n\nfn f(n: Int) -> Int {{\n  n\n}}\n"),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args(["check"])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn");
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
fn a_uses_of_a_removed_commons_names_its_replacement_and_the_fix() {
    for (unit, replacement) in REMOVED {
        let (code, out) = check(unit);
        assert_eq!(code, 1, "{unit}: {out}");
        assert!(
            out.contains("[bynk.uses.unknown_commons]")
                && out.contains(&format!("unknown commons `{unit}`")),
            "{unit}: {out}"
        );
        assert!(
            out.contains(&format!("`{unit}` was removed; use {replacement}")),
            "{unit}: {out}"
        );
        assert!(
            out.contains(&format!("--fix={unit}.deprecated_function")),
            "{unit}: {out}"
        );
    }
}

#[test]
fn an_unknown_commons_that_never_existed_gets_no_removal_note() {
    let (code, out) = check("bynk.nothing");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("[bynk.uses.unknown_commons]"), "{out}");
    assert!(!out.contains("was removed"), "{out}");
}
