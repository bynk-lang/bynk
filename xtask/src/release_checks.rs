//! The checks D7.2 moved from the pull request, the queue and the post-merge suite to the release
//! run (S1.2, #4946): a committed table, snapshot or index that must equal what the repository
//! derives. They are functions of a root, so the release run asks them of the real tree
//! (`tests/release_checks.rs`, run only by the release dry run and the release) and
//! `tests/release_checks_wiring.rs` asks them of a deliberately stale scratch copy, on every pull
//! request, to show each still catches the regression it exists for.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

use crate::editor_contract::{SNAPSHOT_PATH, render};
use crate::greenfield_status::{
    Probe, UnacknowledgedMove, gated_disagreements_in, refresh_for_stamp, table_path,
    unacknowledged,
};

/// The tests of `tests/release_checks.rs`, one per moved check. The wiring test pins this list to
/// the test file and to both release workflows, so a moved check cannot be left running nowhere.
pub const MOVED: &[&str] = &[
    "greenfield_status_table_is_current",
    "the_committed_editor_contract_snapshot_is_current",
    "readme_indexes_every_adr_and_every_link_resolves",
];

/// The gated greenfield-status probes whose live reading disagrees with the committed table at
/// `root` and that no pending file there acknowledges. `probes` is the live reading
/// (`greenfield_status::run_gated`).
pub fn greenfield_table_problems(probes: &[Probe], root: &Path) -> Vec<String> {
    let names: Vec<&str> = probes.iter().map(|p| p.name).collect();
    let mut out = Vec::new();
    if names != crate::greenfield_status::GATED_PROBES {
        out.push("GATED_PROBES is out of step with run_gated()".to_string());
    }
    let disagreements = gated_disagreements_in(probes, root);
    let acknowledged = crate::acknowledged_probes(root);
    for (name, committed, live) in unacknowledged(disagreements, &acknowledged) {
        out.push(format!("{name}: committed {committed:?}, live {live:?}"));
    }
    out
}

/// The editor contract snapshot at `root` when it is not what the compiler renders.
pub fn editor_contract_problems(root: &Path) -> Vec<String> {
    match fs::read_to_string(root.join(SNAPSHOT_PATH)) {
        Ok(committed) if committed == render() => Vec::new(),
        Ok(_) => vec![format!("{SNAPSHOT_PATH} is stale")],
        Err(e) => vec![format!("{SNAPSHOT_PATH}: {e}")],
    }
}

/// `NNNN-something.md`: four leading digits, a hyphen, a `.md` suffix. The index itself
/// (`README.md`) does not match.
fn is_adr_filename(name: &str) -> bool {
    let bytes = name.as_bytes();
    name.ends_with(".md")
        && bytes.len() > 5
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
}

/// Every ADR filename the index links to, via markdown `](target)` spans. Non-ADR links do not
/// match `is_adr_filename`, so prose links are ignored.
pub fn indexed_files(readme: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = readme;
    while let Some(open) = rest.find("](") {
        let after = &rest[open + 2..];
        match after.find(')') {
            Some(close) => {
                let target = &after[..close];
                if is_adr_filename(target) {
                    out.insert(target.to_string());
                }
                rest = &after[close + 1..];
            }
            None => break,
        }
    }
    out
}

/// The ADR files under `root` and the index's rows that do not match: a file with no row, and a
/// row that links to no file.
pub fn decisions_index_problems(root: &Path) -> Vec<String> {
    let dir = root.join("design/decisions");
    let files: BTreeSet<String> = match fs::read_dir(&dir) {
        Ok(it) => it
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| is_adr_filename(n))
            .collect(),
        Err(e) => return vec![format!("{}: {e}", dir.display())],
    };
    let readme = match fs::read_to_string(dir.join("README.md")) {
        Ok(t) => t,
        Err(e) => return vec![format!("design/decisions/README.md: {e}")],
    };
    let indexed = indexed_files(&readme);
    let mut out = Vec::new();
    for f in files.difference(&indexed) {
        out.push(format!("{f} has no row in design/decisions/README.md"));
    }
    for f in indexed.difference(&files) {
        out.push(format!(
            "design/decisions/README.md links to {f}, which does not exist"
        ));
    }
    out
}

/// What the release cut derives (`cargo xtask release-page --apply`, so the cut pull request
/// carries it and the dry run takes the same path): the editor contract snapshot, and every gated
/// row of the greenfield table from `probes`, the live reading. Returns the greenfield moves, all
/// absorbed (no increment is being stamped here, so none is named). The decisions index is
/// curated, not derived, so it is only checked.
pub fn derive_for_release(root: &Path, probes: &[Probe]) -> io::Result<Vec<UnacknowledgedMove>> {
    crate::editor_contract::write(root)?;
    let path = table_path(root);
    let committed = fs::read_to_string(&path)?;
    let (table, moved) = refresh_for_stamp(&committed, probes, &BTreeSet::new())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&path, table)?;
    Ok(moved)
}
