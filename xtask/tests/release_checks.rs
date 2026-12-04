//! The release-time checks (S1.2, #4946; D7.2 of design/tracks/ci-cd-redesign.md).
//!
//! A committed table, snapshot or index that must equal what the repository derives is checked
//! once per release, on the commit that ships, not on every pull request, queue entry and
//! post-merge run. These tests are `#[ignore]`d so that `cargo test -p xtask` and `cargo nextest`
//! compile them (a release check cannot rot unseen) and do not run them; the release dry run and
//! the release run them with `cargo test -p xtask --locked --test release_checks -- --ignored`.
//! `tests/release_checks_wiring.rs` pins that list to both workflows and shows each check still
//! fails on a stale tree.
//!
//! `BYNK_BLESS=1 cargo test -p xtask --test release_checks -- --ignored the_committed_editor`
//! rewrites the snapshot (or `cargo xtask editor-contract`).

use std::path::PathBuf;

use xtask::release_checks::{
    decisions_index_problems, editor_contract_problems, greenfield_table_problems,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn assert_current(what: &str, fix: &str, problems: Vec<String>) {
    assert!(
        problems.is_empty(),
        "{what} is not what the release derives:\n  {}\n{fix}",
        problems.join("\n  ")
    );
}

#[test]
#[ignore = "release-time check (D7.2): run by the release dry run and the release"]
fn the_committed_editor_contract_snapshot_is_current() {
    if std::env::var_os("BYNK_BLESS").is_some() {
        xtask::editor_contract::write(&repo()).expect("write the snapshot");
        return;
    }
    assert_current(
        "the editor contract snapshot",
        "run `cargo xtask editor-contract` and commit the result. The VS Code extension must be \
         updated to match (see design/vscode-extension-extraction.md).",
        editor_contract_problems(&repo()),
    );
}

#[test]
#[ignore = "release-time check (D7.2): run by the release dry run and the release"]
fn readme_indexes_every_adr_and_every_link_resolves() {
    assert_current(
        "design/decisions/README.md",
        "add the missing row, or fix or remove the dangling link.",
        decisions_index_problems(&repo()),
    );
}

#[test]
#[ignore = "release-time check (D7.2): run by the release dry run and the release"]
fn greenfield_status_table_is_current() {
    let probes = xtask::greenfield_status::run_gated(&repo());
    assert_current(
        "design/greenfield-status.md",
        "the stamp derives the table (`cargo xtask stamp --apply`); by hand, \
         `cargo xtask greenfield-status --apply`.",
        greenfield_table_problems(&probes, &repo()),
    );
}
