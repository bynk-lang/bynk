//! #5150: every file `cargo xtask sync` reads must start the Rust test job when it changes.
//!
//! #5110 bumped Wrangler by editing only `bynk-tests/tests/wrangler/package.json`. No `changes`
//! filter in `ci.yml` covered that path, so the PR and its merge-queue group skipped the job that
//! runs `cargo xtask sync --check` and the `feature_sync` tests, and `main` went red. The `rust`
//! filter is what starts that job, so this reads it (as text, like `ci_triggers.rs`: xtask has no
//! YAML crate) and checks that it matches each input `xtask::sync` and `xtask::tools` read. A new
//! pinned input that is added to those constants and not to the filter fails here, naming it.

use std::fs;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The patterns of the named `changes` filter, with `- *global` expanded. The filters sit under
/// `filters: |` of the `dorny/paths-filter` step, one block per key, a pattern per `- '…'` line.
fn filter_patterns(ci: &str, name: &str) -> Vec<String> {
    let lines: Vec<&str> = ci.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim() == "filters: |")
        .expect("ci.yml has a paths-filter `filters: |` block");
    let block_indent = lines[start + 1].len() - lines[start + 1].trim_start().len();
    let mut blocks: Vec<(String, Vec<String>)> = Vec::new();
    for line in &lines[start + 1..] {
        let indent = line.len() - line.trim_start().len();
        let text = line.trim();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        if indent < block_indent {
            break;
        }
        if indent == block_indent {
            let key = text.split(':').next().unwrap().to_string();
            blocks.push((key, Vec::new()));
        } else if let Some(item) = text.strip_prefix("- ") {
            blocks
                .last_mut()
                .unwrap()
                .1
                .push(item.trim().trim_matches('\'').to_string());
        }
    }
    let global: Vec<String> = blocks
        .iter()
        .find(|(k, _)| k == "global")
        .map(|(_, items)| items.clone())
        .expect("a `global` filter");
    blocks
        .iter()
        .find(|(k, _)| k == name)
        .unwrap_or_else(|| panic!("no `{name}` filter"))
        .1
        .iter()
        .flat_map(|item| {
            if item == "*global" {
                global.clone()
            } else {
                vec![item.clone()]
            }
        })
        .collect()
}

/// picomatch's `*` (no `/`), `**` (any depth) and literals: all the filter uses.
fn matches(pattern: &str, path: &str) -> bool {
    fn go(p: &[&str], s: &[&str]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(&"**"), _) => (0..=s.len()).any(|n| go(&p[1..], &s[n..])),
            (Some(seg), Some(part)) => segment(seg, part) && go(&p[1..], &s[1..]),
            _ => false,
        }
    }
    fn segment(pat: &str, text: &str) -> bool {
        match pat.split_once('*') {
            None => pat == text,
            Some((head, tail)) => {
                text.starts_with(head)
                    && (0..=text.len() - head.len()).any(|n| segment(tail, &text[head.len() + n..]))
            }
        }
    }
    let p: Vec<&str> = pattern.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    go(&p, &s)
}

/// Every file `cargo xtask sync` (and the tool-pin check it runs) reads, relative to the root.
fn sync_inputs() -> Vec<String> {
    use xtask::sync;
    let mut inputs: Vec<String> = [
        sync::MANIFEST,
        sync::PINS_RS,
        sync::FEATURE_SCRIPT,
        sync::FEATURE_JSON,
        sync::LOCK,
        sync::TYPESCRIPT_MANIFEST,
        sync::TYPESCRIPT_MAJOR_FILE,
        sync::SPEC_SCRIPT,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    inputs.extend(sync::PIN_PRINTERS.iter().map(|s| s.to_string()));
    inputs.extend(
        sync::PIN_WORKFLOWS
            .iter()
            .map(|name| format!(".github/workflows/{name}")),
    );
    inputs.extend(xtask::tools::input_files(&root()));
    inputs.sort();
    inputs.dedup();
    inputs
}

#[test]
fn the_rust_filter_covers_every_input_of_the_sync_check() {
    let ci = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    let patterns = filter_patterns(&ci, "rust");
    let uncovered: Vec<String> = sync_inputs()
        .into_iter()
        .filter(|input| !patterns.iter().any(|p| matches(p, input)))
        .collect();
    assert!(
        uncovered.is_empty(),
        "a change to one of these files would not start the Rust test job, so `cargo xtask sync \
         --check` and the feature_sync tests would not run on it (#5110, #5150). Add each to the \
         `rust` filter in .github/workflows/ci.yml:\n  {}",
        uncovered.join("\n  ")
    );
}

#[test]
fn the_filter_matcher_reads_globs_as_the_action_does() {
    assert!(matches("**/*.rs", "bynk-driver/src/tools/pins.rs"));
    assert!(matches("**/*.rs", "lib.rs"));
    assert!(matches("features/**", "features/src/bynk/install.sh"));
    assert!(matches("scripts/ci/**", "scripts/ci/wrangler-spec.sh"));
    assert!(matches("tools.toml", "tools.toml"));
    assert!(!matches("tools.toml", "other/tools.toml"));
    assert!(!matches("*.toml", "a/b.toml"));
    assert!(!matches(
        "site/src/content/docs/book/**",
        "site/src/content/docs/reference/a.md"
    ));
}
