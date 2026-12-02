//! Drift guard: #1677, since S4.2 (#4910) — no workflow holds a `wasm-bindgen-cli` version, because
//! it must be the `wasm-bindgen` crate's in `Cargo.lock` and `scripts/ci/read-pin.sh` reads it
//! from there. (Before S4.2 each workflow pinned the version and this checked the pin.)
//!
//! The CLI generates the JS glue for the module the crate compiled, and the two
//! are a matched pair. The CLI's own check compares only a schema version, which
//! stays the same across many releases, so a mismatch can build cleanly. That
//! is how the pin sat at 0.2.126 for weeks after `Cargo.lock` moved to 0.2.127
//! (#1522), under a comment saying the two matched. This guard is copied from
//! `bynk-tests/tests/wrangler_prewarm.rs`: the lockfile is the truth, and a lockfile
//! bump that leaves a workflow behind fails here instead of going unnoticed.

use std::path::PathBuf;

const CLI: &str = "wasm-bindgen-cli";

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The `wasm-bindgen` crate's version in `Cargo.lock`. Exactly one entry, so a
/// lockfile carrying two (a duplicate dependency) fails loudly rather than
/// checking against whichever came first.
fn locked_version() -> String {
    let lock = std::fs::read_to_string(repo().join("Cargo.lock")).expect("read Cargo.lock");
    let versions: Vec<&str> = lock
        .split("[[package]]")
        .filter(|pkg| pkg.lines().any(|l| l.trim() == r#"name = "wasm-bindgen""#))
        .filter_map(|pkg| {
            pkg.lines()
                .find_map(|l| l.trim().strip_prefix("version = "))
                .map(|v| v.trim_matches('"'))
        })
        .collect();
    assert_eq!(
        versions.len(),
        1,
        "expected one `wasm-bindgen` in Cargo.lock, found {versions:?}"
    );
    versions[0].to_string()
}

/// Every mention of `wasm-bindgen-cli` on a non-comment line in
/// `.github/workflows/`, as `(workflow, pin)`. Every workflow is scanned, so a
/// new one that installs the CLI is covered without being listed here, and so
/// is every spelling: an unpinned `tool: wasm-bindgen-cli`, or a
/// `cargo install wasm-bindgen-cli --version …`, records `None` and fails,
/// since a pin outside the `@<version>` token can't be read reliably.
///
/// The pin is the whole token after `@`, up to whitespace, a comma (the
/// `install-action` list form `tool: a@1,wasm-bindgen-cli@…`) or a quote. It is
/// compared whole, so `0.2.127-rc.1` or `^0.2` never passes as `0.2.127`.
fn pins() -> Vec<(String, Option<String>)> {
    let dir = repo().join(".github/workflows");
    let mut pins = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("read {dir:?}: {e}")) {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "yml" && e != "yaml") {
            continue;
        }
        let yaml = std::fs::read_to_string(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        for line in yaml.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
            for rest in line.split(CLI).skip(1) {
                let pin = rest.strip_prefix('@').map(|v| {
                    v.split(|c: char| c.is_whitespace() || matches!(c, ',' | '"' | '\''))
                        .next()
                        .unwrap_or_default()
                        .to_string()
                });
                pins.push((name.clone(), pin));
            }
        }
    }
    pins.sort();
    pins
}

/// Since S4.2 (#4910) no workflow holds the version: `tool: wasm-bindgen-cli` names none, and
/// `scripts/ci/read-pin.sh wasm-bindgen-cli` (which `install-tool.sh` calls) reads it from
/// `Cargo.lock`, so a lockfile bump needs no workflow edit and the pair cannot drift. A workflow
/// that writes a version again is a second copy, and fails here.
#[test]
fn no_workflow_holds_a_wasm_bindgen_cli_version() {
    for (workflow, pin) in pins() {
        assert_eq!(
            pin, None,
            "{workflow} pins `{CLI}`; install it as `tool: {CLI}` (no version): the version is the \
             `wasm-bindgen` crate's in Cargo.lock, read by scripts/ci/read-pin.sh"
        );
    }
}

/// The reader answers with the lockfile's version: what the workflows install is the crate's own.
#[test]
fn the_pin_reader_answers_with_the_lockfiles_version() {
    // The script is written for the bash of the workflow runners; on a Windows test runner `bash`
    // can be another one (the WSL launcher), as in every other bash-driven test of this crate.
    if !cfg!(unix) {
        return;
    }
    let out = std::process::Command::new("bash")
        .arg(repo().join("scripts/ci/read-pin.sh"))
        .arg(CLI)
        .output();
    // bash is on every runner CI uses; where it is missing the check cannot run, and on Linux that
    // is a failure of the environment, not a reason to pass.
    let out = match out {
        Ok(out) => out,
        Err(e) if cfg!(target_os = "linux") => panic!("bash is required: {e}"),
        Err(_) => return,
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        locked_version()
    );
}

/// Non-vacuity: the workflows that build the browser artefacts (the bynk-web
/// tarball bynk-lang/playground runs) both pin the CLI. If one stops installing
/// it (or spells the install differently), the guard above would pass over
/// nothing for it.
#[test]
fn the_browser_artefact_builds_are_pinned() {
    let pins = pins();
    for workflow in ["ci.yml", "release.yml"] {
        assert!(
            pins.iter().any(|(w, _)| w == workflow),
            "{workflow} no longer installs `{CLI}`. If it stopped building \
             the browser artefacts, drop it here. Found: {pins:?}"
        );
    }
}
