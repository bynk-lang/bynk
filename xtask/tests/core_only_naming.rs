//! The standard-library boundary (ADR "The standard library has a bundled core and independent
//! packages", D3), enforced: the compiler's sources name only core units.
//!
//! A unit in the package or retired tier is named by compiler code through its quoted name
//! (`"bynk.crypto"`), a public `bynk-std` item named for it (`CRYPTO_UNIT`, `BYNK_CRYPTO_SRC`,
//! `cloudflare_binding_source`; derived from `bynk-std`'s source) or a helper that hard-codes it
//! (`is_crypto_key_type`). Each such file is listed in `ALLOWED` against the tier it names. The list
//! is a ratchet: a file that starts naming a non-core unit fails until someone decides it (and the
//! decision is a diff to this file), and a listed file that has stopped naming it fails too, so the
//! list can only shrink. Slices 4 (the retired tier), 7a (`bynk.crypto`) and 7b (`bynk.cloudflare`)
//! empty it. `bynk.range` has no entry because no compiler file names it.
//!
//! The scan reads each product crate's `src/`, drops comment lines and test code (an inline test
//! module ends the scan of its file; any other `#[cfg(test)]` item is skipped alone), and does not read
//! `bynk-std`, which defines the units. The crate list is held to the workspace's members. It also checks every unit constant in `bynk-std` is classified here, so a new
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

/// Quoted names, and helpers outside `bynk-std` that hard-code a unit, with the tier each belongs to.
/// A quoted unit name matches itself and any sub-unit (`"bynk.cloudflare.d1"`). The `bynk-std` items
/// that name a unit (constants and functions) are derived by `std_item_tokens`, not listed here.
const NON_CORE_TOKENS: &[(&str, &str)] = &[
    ("\"bynk.cloudflare", "package"),
    ("\"bynk.crypto", "package"),
    ("\"bynk.range", "package"),
    ("\"bynk.list\"", "retired"),
    ("\"bynk.map\"", "retired"),
    ("\"bynk.set\"", "retired"),
    ("\"bynk.string\"", "retired"),
    ("is_crypto_key_type", "package"),
];

/// The workspace members that are not product crates, so not scanned.
const NOT_PRODUCT: &[&str] = &[
    "bynk-std",
    "bynk-testkit",
    "bynk-tests",
    "tree-sitter-bynk",
    "xtask",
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
    ("bynk-check/src/tcp_options.rs", &["package"]),
    ("bynk-check/src/test_suites.rs", &["package"]),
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

/// The lines of a source file that count as code: comments dropped, test code dropped.
///
/// `#[cfg(test)]` on an inline module (`mod x {`) ends the scan, since test modules sit last; on any
/// other item (`mod x;`, a `use`, a helper `fn`) it skips just that item, by brace balance, and the
/// scan goes on.
fn code_lines(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim_start();
        if t.starts_with("#[cfg(test)]") {
            // The attributed item starts at the next line that is not another attribute.
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim_start().starts_with("#[") {
                j += 1;
            }
            let head = lines.get(j).map_or("", |l| l.trim_start());
            let is_mod = head.starts_with("mod ") || head.starts_with("pub mod ");
            if is_mod && head.trim_end().ends_with('{') {
                break;
            }
            // Skip the item: to its `;`, or to the close of its first brace block.
            let mut depth = 0i32;
            let mut opened = false;
            while j < lines.len() {
                for c in lines[j].chars() {
                    match c {
                        '{' => {
                            depth += 1;
                            opened = true;
                        }
                        '}' => depth -= 1,
                        _ => {}
                    }
                }
                let done = if opened {
                    depth <= 0
                } else {
                    lines[j].trim_end().ends_with(';')
                };
                j += 1;
                if done {
                    break;
                }
            }
            i = j;
            continue;
        }
        if !t.starts_with("//") {
            out.push(lines[i]);
        }
        i += 1;
    }
    out
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `token` occurs in `line` not as part of a longer identifier on its left. A token that starts with a
/// quote has no left boundary to check; one that ends in an identifier character is a prefix match
/// for sub-units only where the table says so (a quoted name), so identifiers are checked on both sides.
fn mentions(line: &str, token: &str) -> bool {
    let ident = token.chars().all(is_ident);
    let mut from = 0;
    while let Some(at) = line[from..].find(token) {
        let start = from + at;
        let end = start + token.len();
        let left_ok = !ident || !line[..start].chars().next_back().is_some_and(is_ident);
        let right_ok = !ident || !line[end..].chars().next().is_some_and(is_ident);
        if left_ok && right_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

/// The public `bynk-std` items that name a package or retired unit: any whose name mentions
/// `cloudflare` or `crypto`, and `[BYNK_]{LIST,MAP,SET,STRING,RANGE}_{UNIT,SRC}`. Derived from the
/// source so a new item named for a unit is caught without editing this test.
fn std_item_tokens() -> Vec<(String, &'static str)> {
    let text = fs::read_to_string(repo().join("bynk-std/src/lib.rs")).expect("read bynk-std");
    let mut out = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("pub ") else {
            continue;
        };
        let rest = rest
            .strip_prefix("const ")
            .or_else(|| rest.strip_prefix("static "))
            .or_else(|| rest.strip_prefix("fn "));
        let Some(rest) = rest else { continue };
        let name: String = rest.chars().take_while(|c| is_ident(*c)).collect();
        let lower = name.to_ascii_lowercase();
        let stem = ["list", "map", "set", "string", "range"]
            .iter()
            .find(|u| {
                let u = u.to_ascii_uppercase();
                [
                    format!("{u}_UNIT"),
                    format!("{u}_SRC"),
                    format!("BYNK_{u}_SRC"),
                ]
                .contains(&name)
            })
            .copied();
        if lower.contains("cloudflare") || lower.contains("crypto") {
            out.push((name, "package"));
        } else if let Some(stem) = stem {
            out.push((
                name,
                if stem == "range" {
                    "package"
                } else {
                    "retired"
                },
            ));
        }
    }
    out
}

/// The workspace's `members`, read from the root manifest.
fn workspace_members() -> BTreeSet<String> {
    let text = fs::read_to_string(repo().join("Cargo.toml")).expect("read Cargo.toml");
    let body = text
        .split("members = [")
        .nth(1)
        .and_then(|r| r.split(']').next())
        .expect("workspace members");
    body.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .flat_map(|l| {
            l.split(',')
                .map(str::trim)
                .map(String::from)
                .collect::<Vec<_>>()
        })
        .filter(|l| l.starts_with('"'))
        .map(|l| l.trim_matches('"').to_string())
        .collect()
}

/// Which tiers each file in the compiler crates names, by non-core token.
fn naming() -> (BTreeMap<String, BTreeSet<&'static str>>, usize) {
    let root = repo();
    let derived = std_item_tokens();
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
                    if mentions(line, token) {
                        found.entry(rel.clone()).or_default().insert(*tier);
                    }
                }
                for (token, tier) in &derived {
                    if mentions(line, token) {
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
fn the_scanned_crates_are_the_workspace_s_product_crates() {
    let members = workspace_members();
    let product: BTreeSet<String> = members
        .iter()
        .filter(|m| !NOT_PRODUCT.contains(&m.as_str()))
        .cloned()
        .collect();
    let scanned: BTreeSet<String> = CRATES.iter().map(|c| c.to_string()).collect();
    assert_eq!(
        scanned, product,
        "CRATES must be the workspace members less NOT_PRODUCT: a new product crate has to be scanned"
    );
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
