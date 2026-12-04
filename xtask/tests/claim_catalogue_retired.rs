//! The envelope-refinement track (S4) acceptance, enforced: the claim catalogue's names (`hasClaim`,
//! `claimEquals`) appear in `bynk-check`, `bynk-emit` and `bynk-ide` only in the retired-diagnostic
//! recogniser, `bynk-check/src/claim_retired.rs`.
//!
//! The retirement is a safety property: a refinement's `where` is an ordinary expression, and the one
//! module that still names the old calls does so to refuse them. A second mention in those crates is
//! the lowering, the parser or the witness search coming back. The scan reads every file of the three
//! crates (source, tests, runtime, generated runtime copies), skipping only build output and
//! `node_modules`, so a new file cannot slip past a narrower glob.

use std::fs;
use std::path::{Path, PathBuf};

const NAMES: [&str; 2] = ["hasClaim", "claimEquals"];
const CRATES: [&str; 3] = ["bynk-check", "bynk-emit", "bynk-ide"];
/// The only file allowed to name them.
const RECOGNISER: &str = "bynk-check/src/claim_retired.rs";

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if name != "target" && name != "node_modules" && name != ".git" {
                walk(&p, out);
            }
        } else {
            out.push(p);
        }
    }
}

#[test]
fn the_catalogue_is_named_only_by_the_retired_recogniser() {
    let root = repo();
    let mut offenders = Vec::new();
    let mut scanned = 0usize;
    for krate in CRATES {
        let mut files = Vec::new();
        walk(&root.join(krate), &mut files);
        for f in files {
            let rel = f
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            // Binary and generated artefacts are not text; skip what is not UTF-8.
            let Ok(text) = fs::read_to_string(&f) else {
                continue;
            };
            scanned += 1;
            if rel == RECOGNISER {
                continue;
            }
            for (i, line) in text.lines().enumerate() {
                if NAMES.iter().any(|n| line.contains(n)) {
                    offenders.push(format!("{rel}:{}: {}", i + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        scanned > 500,
        "the scan must read the crates, not an empty tree ({scanned} files)"
    );
    assert!(
        offenders.is_empty(),
        "the retired claim catalogue is named outside `{RECOGNISER}`:\n{}",
        offenders.join("\n")
    );
    // The recogniser itself must still name both: if it stops, the retired call is no longer refused.
    let text = fs::read_to_string(root.join(RECOGNISER)).expect("read the recogniser");
    for n in NAMES {
        assert!(text.contains(n), "the recogniser must still refuse `{n}`");
    }
}
