//! The standard-library boundary (ADR "The standard library has a bundled core and independent
//! packages", D3), enforced: the compiler's sources name only core units.
//!
//! A unit in the package or retired tier is named by compiler code through its quoted name
//! (`"bynk.crypto"`), its `bynk-std` constant (`CRYPTO_UNIT`) or a helper that hard-codes it
//! (`is_crypto_key_type`). Each such file is listed in `ALLOWED` against the tier it names. The list
//! is a ratchet: a file that starts naming a non-core unit fails until someone decides it (and the
//! decision is a diff to this file), and a listed file that has stopped naming it fails too, so the
//! list can only shrink. Slices 4 (the retired tier), 7a (`bynk.crypto`) and 7b (`bynk.cloudflare`)
//! empty it. `bynk.range` has no entry because no compiler file names it.
//!
//! The scan reads each product crate's `src/`, drops comment lines and everything from the first
//! `#[cfg(test)]` to the end of a file (test modules sit last), and does not read `bynk-std`, which
//! defines the units. It also checks every unit constant in `bynk-std` is classified here, so a new
//! unit has to be put in a tier on purpose.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Every `*_UNIT` name in `bynk-std`, by tier. `core` units may be named freely.
const CORE: &[&str] = &[
    "bynk",
    "bynk.decode",
    "bynk.html",
    "bynk.locale",
    "bynk.locale.types",
    "bynk.ordering",
    "bynk.testing",
    "bynk.url",
    "bynk.validation",
];
const PACKAGE: &[&str] = &["bynk.cloudflare", "bynk.crypto", "bynk.range"];
const RETIRED: &[&str] = &["bynk.list", "bynk.map", "bynk.set", "bynk.string"];

/// The tokens that name a non-core unit, with the tier each belongs to. A quoted unit name matches
/// itself and any sub-unit (`"bynk.cloudflare.d1"`).
const NON_CORE_TOKENS: &[(&str, &str)] = &[
    ("\"bynk.cloudflare", "package"),
    ("CLOUDFLARE_UNIT", "package"),
    ("CLOUDFLARE_BINDING_FILENAME", "package"),
    ("\"bynk.crypto", "package"),
    ("CRYPTO_UNIT", "package"),
    ("CRYPTO_KEY_TYPES", "package"),
    ("is_crypto_key_type", "package"),
    ("\"bynk.range", "package"),
    ("RANGE_UNIT", "package"),
    ("\"bynk.list\"", "retired"),
    ("LIST_UNIT", "retired"),
    ("\"bynk.map\"", "retired"),
    ("MAP_UNIT", "retired"),
    ("\"bynk.set\"", "retired"),
    ("SET_UNIT", "retired"),
    ("\"bynk.string\"", "retired"),
    ("STRING_UNIT", "retired"),
];

/// The product crates that make up the compiler and its tooling.
const CRATES: &[&str] = &[
    "bynk",
    "bynk-check",
    "bynk-driver",
    "bynk-emit",
    "bynk-fmt",
    "bynk-ide",
    "bynk-lsp",
    "bynk-model",
    "bynk-project",
    "bynk-registry-core",
    "bynk-strip",
    "bynk-syntax",
    "bynk-ts",
    "bynk-wasm",
];

/// Files that name a non-core unit today, and which tiers they name. Only ever shrinks.
const ALLOWED: &[(&str, &[&str])] = &[
    ("bynk-check/src/annotation_consts.rs", &["package"]),
    ("bynk-check/src/checker/ai.rs", &["package"]),
    ("bynk-check/src/checker/analytics.rs", &["package"]),
    ("bynk-check/src/checker/calls.rs", &["retired"]),
    ("bynk-check/src/checker/codable.rs", &["package"]),
    ("bynk-check/src/checker/collections.rs", &["retired"]),
    ("bynk-check/src/checker/d1.rs", &["package"]),
    ("bynk-check/src/checker/peek.rs", &["package"]),
    ("bynk-check/src/checker/vector.rs", &["package"]),
    ("bynk-check/src/context_checks.rs", &["package"]),
    ("bynk-check/src/d1_migrations.rs", &["package"]),
    ("bynk-check/src/project_model.rs", &["package"]),
    ("bynk-check/src/queue_batch.rs", &["package"]),
    ("bynk-check/src/symbols.rs", &["package"]),
    ("bynk-check/src/templates.rs", &["package"]),
    ("bynk-check/src/worker_bindings.rs", &["package"]),
    ("bynk-driver/src/project/pipeline.rs", &["package"]),
    ("bynk-emit/src/emitter/bindings.rs", &["package"]),
    ("bynk-emit/src/emitter/compose/plan.rs", &["package"]),
    ("bynk-emit/src/emitter/wrangler.rs", &["package"]),
    (
        "bynk-emit/src/emitter/wrangler/environment.rs",
        &["package"],
    ),
    ("bynk-emit/src/testgen/integration_module.rs", &["package"]),
    ("bynk-emit/src/testgen/stubs.rs", &["package"]),
    ("bynk-emit/src/testgen/test_module.rs", &["package"]),
    ("bynk-ide/src/first_party_docs.rs", &["package"]),
    ("bynk-syntax/src/diagnostics.rs", &["package"]),
    ("bynk-wasm/src/reference.rs", &["retired"]),
    ("bynk/src/cloudflare/rest.rs", &["package"]),
];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The lines of a source file that count as code: comments dropped, test modules dropped.
fn code_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("#[cfg(test)]") {
            break;
        }
        if t.starts_with("//") {
            continue;
        }
        out.push(line);
    }
    out
}

/// Which tiers each file in the compiler crates names, by non-core token.
fn naming() -> (BTreeMap<String, BTreeSet<&'static str>>, usize) {
    let root = repo();
    let mut found: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
    let mut scanned = 0usize;
    for krate in CRATES {
        let mut files = Vec::new();
        walk(&root.join(krate).join("src"), &mut files);
        for f in files {
            let Ok(text) = fs::read_to_string(&f) else {
                continue;
            };
            scanned += 1;
            let rel = f
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            for line in code_lines(&text) {
                for (token, tier) in NON_CORE_TOKENS {
                    if line.contains(token) {
                        found.entry(rel.clone()).or_default().insert(*tier);
                    }
                }
            }
        }
    }
    (found, scanned)
}

#[test]
fn the_compiler_names_only_core_units_beyond_the_recorded_exceptions() {
    let (found, scanned) = naming();
    assert!(
        scanned > 300,
        "the scan must read the crates, not an empty tree ({scanned} files)"
    );
    let allowed: BTreeMap<&str, BTreeSet<&str>> = ALLOWED
        .iter()
        .map(|(f, tiers)| (*f, tiers.iter().copied().collect()))
        .collect();

    let mut problems = Vec::new();
    for (file, tiers) in &found {
        match allowed.get(file.as_str()) {
            None => problems.push(format!(
                "{file} names a {} unit and is not an allowed exception: the compiler names only core units \
                 (add a marker the package declares, or put the unit in the core)",
                tiers.iter().copied().collect::<Vec<_>>().join(" and ")
            )),
            Some(ok) => {
                for t in tiers {
                    if !ok.contains(t) {
                        problems.push(format!("{file} newly names a {t} unit"));
                    }
                }
            }
        }
    }
    for (file, ok) in &allowed {
        let now = found.get(*file);
        for t in ok {
            if !now.is_some_and(|s| s.contains(t)) {
                problems.push(format!(
                    "{file} no longer names a {t} unit: remove it from ALLOWED, which only shrinks"
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn every_unit_constant_in_bynk_std_has_a_tier() {
    let text = fs::read_to_string(repo().join("bynk-std/src/lib.rs")).expect("read bynk-std");
    let classified: BTreeSet<&str> = CORE.iter().chain(PACKAGE).chain(RETIRED).copied().collect();
    let mut seen = 0;
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("pub const ") else {
            continue;
        };
        let Some((name, value)) = rest.split_once(": &str = \"") else {
            continue;
        };
        if !name.ends_with("_UNIT") {
            continue;
        }
        seen += 1;
        let value = value.trim_end_matches("\";");
        assert!(
            classified.contains(value),
            "`{name}` = {value:?} is in no tier: add it to CORE, PACKAGE or RETIRED in this test"
        );
    }
    assert!(
        seen >= 15,
        "the scan must find bynk-std's unit constants ({seen})"
    );
    // Every package and retired unit must be one the token table can detect.
    for unit in PACKAGE.iter().chain(RETIRED) {
        assert!(
            NON_CORE_TOKENS.iter().any(|(t, _)| t
                .trim_start_matches('"')
                .starts_with(unit.trim_end_matches('"'))),
            "no token detects {unit}"
        );
    }
}
