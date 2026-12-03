//! #3806 (the collection length refinements track): `bynk-check`'s `corpus-collection-refinements`
//! feature lets the test corpus build a collection length refinement that the shipped compiler refuses.
//! It must exist only in the corpus, and the environment variable it reads must mean nothing anywhere
//! else. Two facts, checked here against the real build graph:
//!
//! 1. The graph a release builds (`cargo build -p bynk -p bynk-lsp`, as `release.yml` does) does not
//!    contain the feature.
//! 2. With the feature off, the variable has no effect: `bynk-check`'s own unit test for it, run alone
//!    in a build where the feature is off, passes. (Under `cargo test --workspace` the corpus enables the
//!    feature for the whole build, so that test only exists when `bynk-check` is built by itself.)

use std::path::PathBuf;
use std::process::Command;

const FEATURE: &str = "corpus-collection-refinements";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Runs cargo with `--locked` and no `--offline`: `cargo tree` resolves the whole lockfile,
/// including crates only some targets build (which a host build never downloads), so `--offline`
/// fails after any lockfile bump that changes one. `--locked` still refuses a lockfile change, and
/// the cargo cache serves every crate already fetched, so this reaches the network only for a crate
/// that is not cached.
fn cargo(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO"))
        .args(args)
        .current_dir(root())
        .output()
        .expect("run cargo");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn the_release_build_graph_does_not_contain_the_feature() {
    let (ok, text) = cargo(&[
        "tree",
        "--locked",
        "-p",
        "bynk",
        "-p",
        "bynk-lsp",
        "-e",
        "features",
    ]);
    assert!(ok, "cargo tree failed:\n{text}");
    assert!(
        text.contains("bynk-check"),
        "the graph should include bynk-check:\n{text}"
    );
    assert!(
        !text.contains(FEATURE),
        "the release graph (`cargo build -p bynk -p bynk-lsp`) contains `{FEATURE}`:\n{text}"
    );
}

#[test]
fn the_corpus_graph_does_contain_the_feature() {
    // The other half of the claim: the corpus is what enables it, so a graph that includes the corpus
    // does show it. Without this the test above would pass for an empty reason.
    let (ok, text) = cargo(&[
        "tree",
        "--locked",
        "-p",
        "bynk-tests",
        "-e",
        "features",
    ]);
    assert!(ok, "cargo tree failed:\n{text}");
    assert!(
        text.contains(FEATURE),
        "the corpus graph lacks `{FEATURE}`:\n{text}"
    );
}

#[test]
fn with_the_feature_off_the_variable_changes_nothing() {
    // `bynk-check` alone, so the corpus's feature is not unified in.
    let out = Command::new(env!("CARGO"))
        .args([
            "test",
            "--locked",
            "-p",
            "bynk-check",
            "--lib",
            "--",
            "stability::tests::the_corpus_variable_means_nothing_without_the_feature",
            "--exact",
            "--nocapture",
        ])
        .current_dir(root())
        // Its own target directory: the build differs by a feature, so sharing the workspace's would
        // rebuild `bynk-check` over its artefacts on every run and could wait on the build lock the
        // outer `cargo test` holds.
        .env("CARGO_TARGET_DIR", root().join("target/corpus-feature-off"))
        .env("BYNK_CORPUS_COLLECTION_REFINEMENTS", "1")
        .output()
        .expect("run cargo test");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("1 passed"),
        "the feature-off test did not run (it only exists without the feature):\n{text}"
    );
}
