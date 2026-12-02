//! #3806, collection length refinements, slice 1: until the enforcement, the contract and the
//! stored-state slices have all landed, a length refinement on a `List`, `Map` or `Set` is
//! refused (`bynk.types.collection_refinement_unavailable`), and nothing a user controls turns
//! that off: not a manifest key, not `[unstable] allow`, not a command-line flag.
//!
//! Driven through the real binary. The internal switch is a field of the checker's stability
//! policy that only the checker's own test build can set, so this is the end-to-end proof that the
//! shipped `bynk` has no way to reach it.

use std::path::{Path, PathBuf};
use std::process::Command;

const API: &str = "\
context api

type Line = { sku: String }

type Basket = {
  lines: List[Line] where MaxLength(3),
}

event Packed = { lines: List[Line] where MaxLength(3) }

service api from http {
  on POST(\"/basket\") (body: Basket) -> Effect[HttpResult[Int]] by v: Visitor {
    Ok(body.lines.length())
  }
}
";

/// A project whose manifest carries `manifest_extra` after the `[project]` table.
fn scratch(name: &str, manifest_extra: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        format!("[project]\nname = \"gate\"\nversion = \"0.1.0\"\n{manifest_extra}"),
    )
    .unwrap();
    std::fs::write(dir.join("src/api.bynk"), API).unwrap();
    dir
}

/// `bynk check <args>` in `cwd`: (success, stdout + stderr).
fn check(cwd: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .arg("check")
        .args(args)
        .current_dir(cwd)
        .env("NO_COLOR", "1")
        .output()
        .expect("run bynk");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

const GATE: &str = "bynk.types.collection_refinement_unavailable";

#[test]
fn a_collection_refinement_is_refused_in_a_plain_project() {
    let dir = scratch("collection-gate-plain", "");
    let (ok, text) = check(&dir, &[]);
    assert!(!ok, "{text}");
    assert!(text.contains(GATE), "{text}");
}

#[test]
fn no_manifest_key_turns_the_gate_off() {
    // The keys a person might guess, in the tables a person might put them in, and the one table
    // that does opt into experimental items. None of them reaches the switch.
    for (name, extra) in [
        (
            "collection-gate-unstable",
            "\n[unstable]\nallow = [\"collection_refinements\", \"bynk.types.collection_refinement_unavailable\"]\n",
        ),
        (
            "collection-gate-table",
            "\n[collections]\nrefinements = true\n\n[language]\ncollection_refinements = true\n",
        ),
        (
            "collection-gate-project",
            "collection_refinements = true\nexperimental = true\n",
        ),
    ] {
        let dir = scratch(name, extra);
        let (ok, text) = check(&dir, &[]);
        // The manifest either carries a key it knows nothing about, which it refuses outright, or
        // it reads, and the gate refuses the program. It never builds.
        assert!(!ok, "{name}: {text}");
        assert!(
            text.contains(GATE)
                || text.contains("has no key named")
                || text.contains("has no table named"),
            "{name}: {text}"
        );
    }
}

#[test]
fn no_command_line_flag_turns_the_gate_off() {
    let dir = scratch("collection-gate-flag", "");
    for flag in [
        "--collection-refinements",
        "--allow-collection-refinements",
        "--experimental",
        "--unstable",
    ] {
        let (ok, text) = check(&dir, &[flag]);
        assert!(!ok, "{flag}: {text}");
        assert!(
            !text.contains("Finished") && !text.contains("no errors"),
            "{flag}: {text}"
        );
    }
    // And with the flags absent, the refusal is the gate, as above.
    let (_, text) = check(&dir, &[]);
    assert!(text.contains(GATE), "{text}");
}

#[test]
fn a_collection_bound_on_an_event_field_is_refused_too() {
    // An event body is a record body with per-field `where` clauses; its collection bound meets the
    // same gate, with nothing else in the project to draw the refusal.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("collection-gate-event");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"gate\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/api.bynk"),
        "context api\n\ntype Line = { sku: String }\n\nevent Packed = { lines: List[Line] where MaxLength(3) }\n",
    )
    .unwrap();
    let (ok, text) = check(&dir, &[]);
    assert!(!ok, "{text}");
    assert!(text.contains(GATE), "{text}");
}
