//! The greenfield-status growth probes: gated counts that can only fall or hold against the base
//! revision (`--check-growth`), run here as ordinary tests.
//!
//! That the committed table `design/greenfield-status.md` equals a fresh probe run
//! (`greenfield_status_table_is_current`) is a release-time check (S1.2, #4946; D7.2): it is in
//! `tests/release_checks.rs`, which only the release dry run and the release run, and the stamp
//! derives the table, so a pull request no longer fails on a stale one. The probes below stay on
//! pull requests.

use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Crate-hygiene §6.2 M-3 (B1, #2939): the number of system-model items read
/// outside `bynk-emit` can only rise. `greenfield_status_table_is_current`
/// accepts any move a pending file's `probes:` acknowledges. This test refuses
/// a fall even then, so the ratchet holds mechanically rather than by review.
/// It guards the count, not the set: a swap of one item for another keeps the
/// count and is left to the gated row's `probes:` acknowledgement.
///
/// The committed row must exist (the stamp's `refresh_gated_rows` refuses a
/// gated probe with no row), so the floor is read from it rather than
/// defaulting to 0.
#[test]
fn model_readers_beyond_emit_never_falls() {
    let root = repo_root();
    let probes = xtask::greenfield_status::run_gated(&root);
    let live = probes
        .iter()
        .find(|p| p.name == "model_readers_beyond_emit")
        .expect("model_readers_beyond_emit runs as a gated probe");
    let committed = std::fs::read_to_string(xtask::greenfield_status::table_path(&root))
        .expect("read the committed greenfield-status table");
    let row_prefix = "| `model_readers_beyond_emit` | yes | ";
    let committed_reads = committed
        .lines()
        .find_map(|l| l.strip_prefix(row_prefix))
        .and_then(|l| l.strip_suffix(" |"))
        .expect("the committed table has a model_readers_beyond_emit row");
    let floor = xtask::greenfield_status::model_readers_count(committed_reads)
        .expect("the committed reading starts with a count");
    let now = xtask::greenfield_status::model_readers_count(&live.reads)
        .expect("the live reading starts with a count");
    assert!(
        now >= floor,
        "model_readers_beyond_emit fell from {floor} to {now} ({}): a consumer stopped \
         reading the system model. M-1 calls re-deriving a fact the model carries a defect. \
         Read the model instead. A fall argued in the track doc lands by lowering this \
         probe's committed row in design/greenfield-status.md to the new reading in the \
         same PR, and naming the probe in that PR's pending file's `probes:`.",
        live.reads
    );
}

/// #3163: the number of codes with a written `bynk explain` entry can only
/// rise. `greenfield_status_table_is_current` accepts any move a pending
/// file's `probes:` acknowledges; this refuses a fall even then.
#[test]
fn explained_codes_never_fall() {
    let root = repo_root();
    let probes = xtask::greenfield_status::run_gated(&root);
    let live = probes
        .iter()
        .find(|p| p.name == "explained_codes")
        .expect("explained_codes runs as a gated probe");
    let committed = std::fs::read_to_string(xtask::greenfield_status::table_path(&root))
        .expect("read the committed greenfield-status table");
    let row_prefix = "| `explained_codes` | yes | ";
    let committed_reads = committed
        .lines()
        .find_map(|l| l.strip_prefix(row_prefix))
        .and_then(|l| l.strip_suffix(" |"))
        .expect("the committed table has an explained_codes row");
    let floor = xtask::greenfield_status::explained_codes_count(committed_reads)
        .expect("the committed reading starts with a count");
    let now = xtask::greenfield_status::explained_codes_count(&live.reads)
        .expect("the live reading starts with a count");
    assert!(
        now >= floor,
        "explained_codes fell from {floor} to {now}: a `bynk explain` entry was removed. \
         Coverage only goes up; restore it, or (for a code retired from the registry) lower \
         the committed row in design/greenfield-status.md in the same PR."
    );
}

/// #3679 (ADR 0389/0390 amended): the growth probes can only fall in an
/// ordinary PR. `greenfield_status_table_is_current` accepts any move a pending
/// file's `probes:` acknowledges; this refuses a *rise* of the leading count
/// even then, unless a pending file raises that probe with a reason
/// (`raises: <probe> — <reason>`). A fall needs only `probes:`. A growth probe
/// whose reading has no leading integer fails hard rather than being skipped.
#[test]
fn growth_probes_never_rise() {
    let root = repo_root();
    let probes = xtask::greenfield_status::run_gated(&root);
    let committed = std::fs::read_to_string(xtask::greenfield_status::table_path(&root))
        .expect("read the committed greenfield-status table");
    // The working-tree table; CI's `greenfield-status --check-growth` repeats
    // this against the base revision's table, which a hand-edited row cannot move.
    if let Err(e) = xtask::greenfield_status::check_growth(&probes, &committed, &root) {
        panic!("{e}");
    }
}
