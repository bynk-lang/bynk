//! #5193: a `bynk fmt` gate over the fixture corpora that opt in.
//!
//! `examples/`, the first-party standard library and the docs' code examples
//! each have a fmt gate; `bynk-tests/tests/fixtures/` had none, so a corpus
//! formatted by hand (`locked_behaviour`, #5157) could drift unnoticed. The
//! gate is an explicit, opt-in list rather than the whole of `fixtures/`:
//! many corpora must stay as written, because their spans, goldens or
//! deliberately malformed source are what is under test.
//!
//! To cover another corpus, add it to `GATED` once it is already clean (or a
//! pure formatting change moves no golden span or expectation). Every corpus
//! under `fixtures/` is named in exactly one of the two lists below, so a new
//! corpus directory fails `every_fixture_corpus_is_classified` until a person
//! decides which side it belongs on.

use std::path::{Path, PathBuf};

use bynk_fmt::{FormatOptions, format_source};

/// Corpora whose `.bynk` sources must be `bynk-fmt`-clean.
const GATED: &[&str] = &[
    "locked_behaviour",
    // Behaviour-only (a CLI-rooting check, no golden or span): reformatted in #5193.
    "cli_rooting",
];

/// Corpora left out on purpose, each with the reason.
const EXEMPT: &[(&str, &str)] = &[
    (
        "barrel",
        "emitted barrel is a path-keyed golden; reformatting moves it (needs a re-bless)",
    ),
    (
        "behaviour",
        "emitted-output goldens and source maps pin the source positions",
    ),
    (
        "diagnose",
        "diagnostic spans and rendered output are the thing under test",
    ),
    (
        "explain",
        "bad.bynk/good.bynk pairs; the examples are quoted verbatim in `bynk explain`",
    ),
    (
        "fix_goldens",
        "before.bynk/after.bynk pairs for `--fix`; `before` is the source the fix rewrites and `after` its exact output, byte for byte",
    ),
    ("hints", "hint positions are under test"),
    ("index", "symbol-index positions are under test"),
    ("inlay", "inlay-hint positions are under test"),
    ("inline_values", "inline-value positions are under test"),
    ("locals", "local-binding spans are under test"),
    (
        "negative",
        "deliberately malformed or mis-spanned source; diagnostics carry the spans",
    ),
    (
        "positive",
        "emitted snapshots and source maps pin the source positions (re-bless needed)",
    ),
    ("semantic", "semantic-token spans are under test"),
    ("shared", "holds no .bynk sources"),
    (
        "suggestions",
        "machine-applicable fix edits are span-keyed against this source",
    ),
];

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn bynk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            bynk_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "bynk") {
            out.push(p);
        }
    }
}

#[test]
fn every_gated_fixture_source_is_fmt_clean() {
    let opts = FormatOptions::default();
    let root = fixtures_root();
    let mut failures = Vec::new();
    for corpus in GATED {
        let mut files = Vec::new();
        bynk_files(&root.join(corpus), &mut files);
        assert!(
            !files.is_empty(),
            "gated corpus `{corpus}` has no .bynk files"
        );
        for f in files {
            let rel = f.strip_prefix(&root).unwrap().display().to_string();
            let src = std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("read {rel}: {e}"));
            match format_source(&src, &opts) {
                Ok(formatted) if formatted == src => {}
                Ok(_) => failures.push(format!("{rel}: not bynk-fmt-clean")),
                Err(e) => {
                    failures.push(format!("{rel}: format failed ({} errors)", e.errors.len()))
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "these fixture sources are not bynk-fmt-clean; run `cargo run -q -p bynk -- fmt \
         bynk-tests/tests/fixtures/<corpus>` (or `bynk fmt <file>`) to fix them:\n{}",
        failures.join("\n")
    );
}

#[test]
fn every_fixture_corpus_is_classified() {
    let mut on_disk: Vec<String> = std::fs::read_dir(fixtures_root())
        .expect("read fixtures/")
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = GATED
        .iter()
        .map(|s| s.to_string())
        .chain(EXEMPT.iter().map(|(s, _)| s.to_string()))
        .collect();
    listed.sort();
    assert_eq!(
        on_disk, listed,
        "every directory under bynk-tests/tests/fixtures/ must be in exactly one of GATED \
         or EXEMPT (with a reason) in integration/fixture_fmt_gate.rs"
    );
}
