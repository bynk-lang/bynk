//! Regression: `bynk.toml` is the one input a user hand-edits that the
//! compiler used to read without checking. The deleted `read_project_paths`
//! was total by construction — a syntax error or a typo'd `[paths]` key both
//! silently fell back to the conventional layout with no diagnostic and exit
//! 0, after which the user would only see a downstream cascade (e.g.
//! `bynk.uses.unknown_target` pointing at units that plainly exist on disk)
//! with no hint at the real cause. `try_read_project_paths` (R3.8, #1113)
//! surfaces both instead.
//!
//! Drives the real `bynk check` CLI against the two malformed-config
//! fixtures and asserts each now fails loudly with an actionable message,
//! instead of silently succeeding — plus the R3.9 (#1113) counterpart: an
//! `include` list of three or more roots used to be capped at two
//! (`too_many_include_roots`, silently dropping the third tree); `Roots::trees`
//! now walks every entry, so the same shape of fixture must instead *succeed*
//! and discover all three trees.

use std::path::PathBuf;
use std::process::Command;

fn check(fixture: &str) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        // No first-party pin (a malformed test override, Decision E of #2413),
        // so an unrouted organisation never reaches the live registry.
        .env("BYNK_TEST_FIRST_PARTY", "")
        .arg("check")
        .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(fixture))
        .output()
        .expect("run bynk check");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), s)
}

#[test]
fn a_syntactically_invalid_bynk_toml_fails_loudly() {
    let (ok, out) = check("tests/fixtures/behaviour/malformed_bynk_toml");
    assert!(!ok, "expected failure, but the build succeeded:\n{out}");
    assert!(
        out.contains("not valid TOML"),
        "expected a TOML-parse diagnostic, got:\n{out}"
    );
}

#[test]
fn a_typo_d_paths_key_fails_loudly_instead_of_being_silently_ignored() {
    let (ok, out) = check("tests/fixtures/behaviour/typo_paths_key");
    assert!(!ok, "expected failure, but the build succeeded:\n{out}");
    assert!(
        out.contains("inculde") && out.contains("include"),
        "expected the diagnostic to name the typo'd key and suggest `include`, got:\n{out}"
    );
}

/// #1665: an unknown key in a known table (here `[deploy]`) used to build
/// cleanly with none of its behaviour. It now fails, naming the key.
#[test]
fn an_unknown_table_fails_loudly_instead_of_being_silently_ignored() {
    let (ok, out) = check("tests/fixtures/behaviour/unknown_manifest_table");
    assert!(!ok, "expected failure, but the build succeeded:\n{out}");
    assert!(
        out.contains("[deploy]") && out.contains("groups"),
        "expected the table and the key named, got:\n{out}"
    );
}

/// #2207 (packaging slice 1, decision A), narrowed by #2223 and #2274: a
/// registry dependency whose organisation no registry serves is refused —
/// here with no first-party pin — rather than built while ignored.
#[test]
fn declared_dependencies_are_refused_until_they_can_be_resolved() {
    let (ok, out) = check("tests/fixtures/behaviour/declared_dependencies");
    assert!(!ok, "expected failure, but the build succeeded:\n{out}");
    // `bynk` resolves dependencies before it checks (`bynk fetch`), so the refusal
    // is the resolver's: the same cause, worded for the registry layer.
    assert!(
        out.contains("bynk.registry.unavailable")
            && out.contains("this release of `bynk` has no first-party registry to resolve it on"),
        "got:\n{out}"
    );
}

/// #1770 review: a table's name holding a plain value (`paths = "src"`) used
/// to read as an absent `[paths]` and fall back to the conventional layout.
#[test]
fn a_table_name_with_a_plain_value_fails_loudly() {
    let (ok, out) = check("tests/fixtures/behaviour/table_name_as_plain_value");
    assert!(!ok, "expected failure, but the build succeeded:\n{out}");
    assert!(out.contains("write it as `[paths]`"), "got:\n{out}");
}

/// R3.9 (#1113): a three-entry `[paths] include` used to be rejected
/// (`ProjectPathsError::TooManyIncludeRoots`) — now every entry is a real
/// tree `Roots::trees` walks, so a well-formed three-root project must
/// compile clean, with all three trees' units visible to each other (the
/// `tests/` suite calls `demo.f`, declared in `src/`).
#[test]
fn three_or_more_include_roots_are_all_discovered() {
    let (ok, out) = check("tests/fixtures/behaviour/three_or_more_include_roots");
    assert!(ok, "expected success, but the build failed:\n{out}");
}
