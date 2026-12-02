//! `cargo xtask os-probe` (CI/CD redesign S2.4, #4909; D5 of design/tracks/ci-cd-redesign.md).
//!
//! The OS tier (S2.2) runs on Windows and macOS only the tests whose result can differ by operating
//! system. What goes in it is decided by the product code under test: a source file that reads and
//! writes files, spawns processes, signals them, or branches on the platform is OS-dependent. This
//! probe keeps that decision from rotting. `.config/os-surface.toml` (the registry) has an entry for
//! every product source file that uses an OS API, in one of three states:
//!
//! ```toml
//! triage_ceiling = 150
//!
//! [files."bynk-driver/src/tools/wrangler.rs"]
//! covers = ["bynk-driver::os_wrangler spawn_uses_cmd_on_windows"]   # a test in the OS tier
//!
//! [files."bynk-project/src/lock.rs"]
//! exempt = "reads only paths it is given; no OS-dependent behaviour (checked 2026-12)"
//!
//! [files."bynk/src/job.rs"]
//! triage = true   # not yet decided
//! ```
//!
//! [`problems`] (the static half, no build) fails when: a file that uses an OS API has no entry; an
//! entry names a file that is gone or no longer uses one (stale); an `exempt` has no reason; an entry
//! is in no state or two; or the `triage` entries outnumber `triage_ceiling`. [`covers_problems`] (the
//! half that needs `cargo nextest list`) fails when a `covers` names a test the OS tier does not
//! list, and when the list cannot be had or is empty: a probe that parsed nothing must not read as a
//! pass. [`growth_problems`] compares with the registry at a base revision, so `triage` can only
//! fall: an entry may not be `triage` unless it was `triage` there, and the ceiling may not rise.
//!
//! The baseline is the files that matched when the probe landed, all `triage`; `--apply` writes it,
//! and afterwards only prunes (it never adds an entry: a new file is classified by hand).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use crate::greenfield_status::{in_test_range, rust_files, test_mod_ranges, top_level_crate_dirs};
use crate::module_lines::{gated_stems, is_test_only_file, repo_rel_slash};

/// The registry, from the repository root.
pub const REGISTRY: &str = ".config/os-surface.toml";

/// Top-level crates that are not product code: the repo's own tooling and its test crate.
pub const NOT_PRODUCT: [&str; 2] = ["xtask", "bynk-tests"];

/// The OS APIs, D5's list: files and folders, processes, the platform's environment, signals, and
/// `cfg` on the platform. Matched on code only (comment lines and `#[cfg(test)]` modules are
/// skipped), so a mention in prose does not register a file.
const API_PATTERN: &str = concat!(
    r"\bstd::fs\b|\btokio::fs\b",
    r"|\bfs::(read|read_to_string|write|create_dir|create_dir_all|remove_file|remove_dir|remove_dir_all|rename|copy|metadata|symlink_metadata|read_dir|canonicalize|File|OpenOptions)\b",
    r"|\bFile::(open|create|options)\b|\bOpenOptions\b|\bcanonicalize\(",
    r"|\bCommand::new\b|\bstd::process\b|\btokio::process\b",
    r"|\b(std::)?env::(temp_dir|current_dir|set_current_dir|set_var|remove_var)\b",
    r"|\bcfg(_attr)?!?\([^\]]*\b(windows|unix|target_os|target_family)\b",
    r"|\bstd::os::|\blibc::|\bnix::|\btokio::signal\b|\bSIG(TERM|INT|KILL|HUP|QUIT)\b",
);

fn api() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(API_PATTERN).expect("the OS API pattern is a valid regex"))
}

/// Whether the production code of `source` (outside its `#[cfg(test)]` modules, comments skipped)
/// uses an OS API.
pub fn uses_os_api(source: &str) -> bool {
    let lines: Vec<&str> = source.lines().collect();
    let tests = test_mod_ranges(&lines);
    lines.iter().enumerate().any(|(i, line)| {
        let code = line.trim_start();
        !in_test_range(i, &tests) && !code.starts_with("//") && api().is_match(code)
    })
}

/// Every product source file that uses an OS API, as `crate/src/path.rs` with `/` separators.
/// Whole-test files and files declared `#[cfg(test)] mod x;` are test code, as `module-lines` and
/// the other probes read them.
pub fn scan(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for krate in top_level_crate_dirs(root) {
        let name = krate.file_name().unwrap().to_string_lossy().into_owned();
        if NOT_PRODUCT.contains(&name.as_str()) {
            continue;
        }
        let src = krate.join("src");
        let files: Vec<(String, String)> = rust_files(&src)
            .into_iter()
            .map(|(p, c)| (repo_rel_slash(&p, &src), c))
            .collect();
        let as_paths: Vec<(std::path::PathBuf, String)> = files
            .iter()
            .map(|(r, c)| (std::path::PathBuf::from(r), c.clone()))
            .collect();
        let gated = gated_stems(&as_paths);
        for (rel, contents) in &files {
            if !is_test_only_file(rel, &gated) && uses_os_api(contents) {
                out.insert(format!("{name}/src/{rel}"));
            }
        }
    }
    out
}

/// What the registry says of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Not yet decided: the baseline state. It may only fall.
    Triage,
    /// Covered by these OS-tier tests, each `<binary-id> <test name>` as `cargo nextest list` has it.
    Covers(Vec<String>),
    /// Not OS-dependent, for this reason.
    Exempt(String),
}

/// The registry: its ceiling and its entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    pub triage_ceiling: usize,
    pub files: BTreeMap<String, Entry>,
}

impl Registry {
    /// The files whose state is [`Entry::Triage`].
    pub fn triage(&self) -> BTreeSet<&str> {
        self.files
            .iter()
            .filter(|(_, e)| **e == Entry::Triage)
            .map(|(f, _)| f.as_str())
            .collect()
    }
}

/// The registry in `text`.
pub fn parse(text: &str) -> Result<Registry, String> {
    let doc: toml::Table =
        toml::from_str(text).map_err(|e| format!("{REGISTRY} does not parse: {e}"))?;
    let mut ceiling = None;
    let mut files = BTreeMap::new();
    for (key, value) in &doc {
        match key.as_str() {
            "triage_ceiling" => {
                let n = value
                    .as_integer()
                    .filter(|n| *n >= 0)
                    .ok_or_else(|| format!("{REGISTRY}: `triage_ceiling` is a number"))?;
                ceiling = Some(n as usize);
            }
            "files" => {
                let table = value
                    .as_table()
                    .ok_or_else(|| format!("{REGISTRY}: `files` is a table of tables"))?;
                for (file, entry) in table {
                    files.insert(file.clone(), entry_of(file, entry)?);
                }
            }
            other => return Err(format!("{REGISTRY}: unknown key `{other}`")),
        }
    }
    Ok(Registry {
        triage_ceiling: ceiling.ok_or_else(|| format!("{REGISTRY} has no `triage_ceiling`"))?,
        files,
    })
}

fn entry_of(file: &str, value: &toml::Value) -> Result<Entry, String> {
    let table = value
        .as_table()
        .ok_or_else(|| format!("{REGISTRY}: `{file}` is a table"))?;
    for key in table.keys() {
        if !["triage", "covers", "exempt"].contains(&key.as_str()) {
            return Err(format!("{REGISTRY}: `{file}` has an unknown key `{key}`"));
        }
    }
    let triage = table.get("triage");
    let covers = table.get("covers");
    let exempt = table.get("exempt");
    match (triage, covers, exempt) {
        (Some(t), None, None) => match t.as_bool() {
            Some(true) => Ok(Entry::Triage),
            _ => Err(format!(
                "{REGISTRY}: `{file}`: `triage` is `true` or absent"
            )),
        },
        (None, Some(c), None) => {
            let list = c
                .as_array()
                .ok_or_else(|| format!("{REGISTRY}: `{file}`: `covers` is a list of strings"))?
                .iter()
                .map(|v| v.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| format!("{REGISTRY}: `{file}`: `covers` is a list of strings"))?;
            Ok(Entry::Covers(list))
        }
        (None, None, Some(e)) => Ok(Entry::Exempt(
            e.as_str()
                .ok_or_else(|| format!("{REGISTRY}: `{file}`: `exempt` is a string"))?
                .to_string(),
        )),
        (None, None, None) => Err(format!(
            "{REGISTRY}: `{file}` is in no state: give it `covers`, `exempt` (with a reason) or, for a baseline file, `triage = true`"
        )),
        _ => Err(format!(
            "{REGISTRY}: `{file}` is in more than one state: it is `triage`, `covers` or `exempt`, not two"
        )),
    }
}

/// The registry of the repository at `root`.
pub fn load(root: &Path) -> Result<Registry, String> {
    let text = fs::read_to_string(root.join(REGISTRY))
        .map_err(|e| format!("cannot read {REGISTRY}: {e}"))?;
    parse(&text)
}

/// The registry as committed at `rev`, from the git repository at `root`: `None` when there is no
/// registry at that revision (this change introduces it), an error when git cannot be run, the
/// revision does not resolve, or the file there does not parse.
pub fn registry_at(root: &Path, rev: &str) -> Result<Option<Registry>, String> {
    let known = std::process::Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !known.status.success() {
        return Err(format!(
            "revision `{rev}` does not resolve to a commit (a typo, or not fetched): the ratchet cannot compare against it"
        ));
    }
    let out = std::process::Command::new("git")
        .args(["show", &format!("{rev}:{REGISTRY}")])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Ok(None);
    }
    parse(&String::from_utf8_lossy(&out.stdout))
        .map(Some)
        .map_err(|e| format!("the registry at {rev}: {e}"))
}

/// The static rules: `scanned` is what [`scan`] found.
pub fn problems(registry: &Registry, scanned: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for file in scanned {
        if !registry.files.contains_key(file) {
            out.push(format!(
                "{file} uses an OS API and has no entry in {REGISTRY}: cover it with an OS-tier test (`covers`) or say why it is not OS-dependent (`exempt`); a new file cannot be added as `triage`"
            ));
        }
    }
    for (file, entry) in &registry.files {
        if !scanned.contains(file) {
            out.push(format!(
                "{REGISTRY} has an entry for {file}, which is gone or no longer uses an OS API: remove it (`cargo xtask os-probe --apply`)"
            ));
        }
        match entry {
            Entry::Exempt(reason) if reason.trim().is_empty() => {
                out.push(format!("{file}: an `exempt` needs a reason"));
            }
            Entry::Covers(tests) if tests.is_empty() => {
                out.push(format!("{file}: `covers` names no test"));
            }
            _ => {}
        }
    }
    let n = registry.triage().len();
    if n > registry.triage_ceiling {
        out.push(format!(
            "{n} files are `triage` but `triage_ceiling` is {}: the number of undecided files may only fall",
            registry.triage_ceiling
        ));
    }
    out
}

/// The half that needs the OS tier's test list: every `covers` names a test in it. An empty list is
/// an error, not "nothing to check".
pub fn covers_problems(registry: &Registry, os_tests: &BTreeSet<String>) -> Vec<String> {
    if os_tests.is_empty() {
        return vec![
            "the OS tier lists no tests: `cargo nextest list --profile ci-os-tier` returned nothing, so no `covers` can be checked"
                .to_string(),
        ];
    }
    let mut out = Vec::new();
    for (file, entry) in &registry.files {
        if let Entry::Covers(tests) = entry {
            for t in tests {
                if !os_tests.contains(t) {
                    out.push(format!(
                        "{file}: `covers` names `{t}`, which the OS tier (`ci-os-tier`) does not list"
                    ));
                }
            }
        }
    }
    out
}

/// `head` against the registry at the base: `triage` only falls.
pub fn growth_problems(head: &Registry, base: &Registry) -> Vec<String> {
    let mut out = Vec::new();
    if head.triage_ceiling > base.triage_ceiling {
        out.push(format!(
            "`triage_ceiling` rose from {} to {}: the number of undecided files may only fall",
            base.triage_ceiling, head.triage_ceiling
        ));
    }
    let was = base.triage();
    for file in head.triage() {
        if !was.contains(file) {
            out.push(format!(
                "{file} is `triage` but was not at the base: a new file, or one already decided, cannot be added as `triage`"
            ));
        }
    }
    out
}

/// The registry's text: a header, the ceiling and the entries.
pub fn render(registry: &Registry) -> String {
    let mut out = String::from(
        "# The OS surface (CI/CD redesign S2.4, #4909; D5 of design/tracks/ci-cd-redesign.md).\n\
         #\n\
         # Every product source file that uses an OS API (files, processes, signals, the platform's\n\
         # environment, `cfg` on the platform) has an entry. `cargo xtask os-probe` fails on a file with\n\
         # none, on an entry for a file that is gone, on an `exempt` with no reason, and on a `covers`\n\
         # that names a test the OS tier (`ci-os-tier`) does not list.\n\
         #\n\
         #   covers = [\"<binary-id> <test name>\"]   OS-tier tests that exercise it\n\
         #   exempt = \"why\"                         not OS-dependent, with the reason\n\
         #   triage = true                          not yet decided: the baseline state\n\
         #\n\
         # `triage` only falls: `triage_ceiling` may not rise and a file cannot become `triage`\n\
         # (`cargo xtask os-probe --check-growth --base REV`). Decide a file by replacing `triage`\n\
         # with `covers` or `exempt`, then run `cargo xtask os-probe --apply` to lower the ceiling.\n\n",
    );
    out.push_str(&format!("triage_ceiling = {}\n", registry.triage_ceiling));
    for (file, entry) in &registry.files {
        out.push_str(&format!("\n[files.\"{file}\"]\n"));
        match entry {
            Entry::Triage => out.push_str("triage = true\n"),
            Entry::Exempt(r) => out.push_str(&format!("exempt = {}\n", toml_string(r))),
            Entry::Covers(tests) => {
                let list: Vec<String> = tests.iter().map(|t| toml_string(t)).collect();
                out.push_str(&format!("covers = [{}]\n", list.join(", ")));
            }
        }
    }
    out
}

fn toml_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The registry `--apply` writes: with none yet, the baseline (every matching file `triage`, the
/// ceiling their number); with one, the same minus the entries that are stale, with the ceiling
/// lowered to the `triage` entries left. It never adds an entry or raises the ceiling.
pub fn applied(existing: Option<&Registry>, scanned: &BTreeSet<String>) -> Registry {
    match existing {
        None => Registry {
            triage_ceiling: scanned.len(),
            files: scanned.iter().map(|f| (f.clone(), Entry::Triage)).collect(),
        },
        Some(r) => {
            let files: BTreeMap<String, Entry> = r
                .files
                .iter()
                .filter(|(f, _)| scanned.contains(*f))
                .map(|(f, e)| (f.clone(), e.clone()))
                .collect();
            let triage = files.values().filter(|e| **e == Entry::Triage).count();
            Registry {
                triage_ceiling: r.triage_ceiling.min(triage),
                files,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_production_use_of_an_os_api_registers_a_file() {
        for code in [
            "use std::fs;\nfn f() {}\n",
            "fn f() { std::fs::read(\"x\"); }\n",
            "fn f() { let _ = Command::new(\"sh\"); }\n",
            "#[cfg(windows)]\nfn f() {}\n",
            "#[cfg(any(windows, target_os = \"macos\"))]\nfn f() {}\n",
            "#[cfg(all(unix, feature = \"x\"))]\nfn f() {}\n",
            "fn f() { let _ = cfg!(not(any(windows, unix))); }\n",
            "#[cfg_attr(windows, allow(dead_code))]\nfn f() {}\n",
            "fn f() { std::env::current_dir(); }\n",
            "fn f() { let _ = if cfg!(unix) { 1 } else { 2 }; }\n",
            "use std::os::unix::fs::PermissionsExt;\n",
            "fn f() { libc::kill(1, libc::SIGTERM); }\n",
            "fn f() { let p = path.canonicalize(); }\n",
        ] {
            assert!(uses_os_api(code), "{code}");
        }
    }

    #[test]
    fn prose_tests_and_unrelated_code_do_not() {
        for code in [
            "// uses std::fs and Command::new\nfn f() {}\n",
            "/// reads with std::fs::read\nfn f() {}\n",
            "fn f() { let signal = 1; let fs = 2; }\n",
            "fn f() { println!(\"{}\", 1); }\n",
            "#[cfg(test)]\nmod tests {\n    use std::fs;\n    fn t() { std::fs::read(\"x\"); }\n}\nfn prod() {}\n",
        ] {
            assert!(!uses_os_api(code), "{code}");
        }
    }

    #[test]
    fn code_after_a_test_module_still_counts() {
        let code =
            "#[cfg(test)]\nmod tests {\n    fn t() {}\n}\nfn f() { std::fs::read(\"x\"); }\n";
        assert!(uses_os_api(code));
    }

    fn reg(ceiling: usize, files: &[(&str, Entry)]) -> Registry {
        Registry {
            triage_ceiling: ceiling,
            files: files
                .iter()
                .map(|(f, e)| (f.to_string(), e.clone()))
                .collect(),
        }
    }
    fn set(files: &[&str]) -> BTreeSet<String> {
        files.iter().map(|f| f.to_string()).collect()
    }

    #[test]
    fn a_file_with_no_entry_and_an_entry_for_no_file_are_named() {
        let r = reg(1, &[("a/src/old.rs", Entry::Triage)]);
        let p = problems(&r, &set(&["a/src/new.rs"]));
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p[0].contains("a/src/new.rs") && p[0].contains("no entry"),
            "{p:?}"
        );
        assert!(
            p[1].contains("a/src/old.rs") && p[1].contains("gone"),
            "{p:?}"
        );
    }

    #[test]
    fn an_exempt_needs_a_reason_and_a_covers_a_test() {
        let r = reg(
            0,
            &[
                ("a/src/x.rs", Entry::Exempt("  ".into())),
                ("a/src/y.rs", Entry::Covers(vec![])),
            ],
        );
        let p = problems(&r, &set(&["a/src/x.rs", "a/src/y.rs"]));
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p[0].contains("needs a reason") && p[1].contains("names no test"),
            "{p:?}"
        );
    }

    #[test]
    fn more_triage_than_the_ceiling_is_a_problem() {
        let r = reg(
            1,
            &[("a/src/x.rs", Entry::Triage), ("a/src/y.rs", Entry::Triage)],
        );
        let p = problems(&r, &set(&["a/src/x.rs", "a/src/y.rs"]));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].contains("2 files are `triage` but `triage_ceiling` is 1"),
            "{p:?}"
        );
    }

    #[test]
    fn a_covers_must_name_a_listed_test_and_an_empty_list_is_an_error() {
        let r = reg(
            0,
            &[(
                "a/src/x.rs",
                Entry::Covers(vec!["a::os_x t".into(), "a::os_x gone".into()]),
            )],
        );
        let listed = set(&["a::os_x t"]);
        let p = covers_problems(&r, &listed);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].contains("a::os_x gone") && p[0].contains("does not list"),
            "{p:?}"
        );
        let p = covers_problems(&r, &BTreeSet::new());
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("lists no tests"), "{p:?}");
        assert_eq!(
            covers_problems(&r, &set(&["a::os_x t", "a::os_x gone"])),
            Vec::<String>::new()
        );
    }

    #[test]
    fn triage_may_only_fall() {
        let base = reg(
            2,
            &[("a/src/x.rs", Entry::Triage), ("a/src/y.rs", Entry::Triage)],
        );
        // Decided, and a lower ceiling: fine.
        let ok = reg(
            1,
            &[
                ("a/src/x.rs", Entry::Triage),
                ("a/src/y.rs", Entry::Exempt("r".into())),
            ],
        );
        assert_eq!(growth_problems(&ok, &base), Vec::<String>::new());
        // A new triage entry, and a raised ceiling.
        let bad = reg(
            3,
            &[("a/src/x.rs", Entry::Triage), ("a/src/z.rs", Entry::Triage)],
        );
        let p = growth_problems(&bad, &base);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p.iter().any(|l| l.contains("rose from 2 to 3")));
        assert!(
            p.iter()
                .any(|l| l.contains("a/src/z.rs") && l.contains("was not at the base"))
        );
        // A decided file made triage again is also growth.
        let base2 = reg(1, &[("a/src/x.rs", Entry::Exempt("r".into()))]);
        let back = reg(1, &[("a/src/x.rs", Entry::Triage)]);
        assert_eq!(growth_problems(&back, &base2).len(), 1);
    }

    #[test]
    fn apply_writes_a_baseline_then_only_prunes_and_lowers() {
        let scanned = set(&["a/src/x.rs", "a/src/y.rs"]);
        let first = applied(None, &scanned);
        assert_eq!(first.triage_ceiling, 2);
        assert_eq!(first.triage().len(), 2);
        // y is decided, z appears (never added), x is gone.
        let r = reg(
            2,
            &[
                ("a/src/x.rs", Entry::Triage),
                ("a/src/y.rs", Entry::Exempt("r".into())),
            ],
        );
        let next = applied(Some(&r), &set(&["a/src/y.rs", "a/src/z.rs"]));
        assert_eq!(next.files.keys().collect::<Vec<_>>(), ["a/src/y.rs"]);
        assert_eq!(next.triage_ceiling, 0, "lowered to the triage entries left");
    }

    #[test]
    fn the_registry_round_trips_and_a_bad_entry_is_refused() {
        let r = reg(
            1,
            &[
                ("a/src/c.rs", Entry::Covers(vec!["a::os_c t".into()])),
                ("a/src/e.rs", Entry::Exempt("a \"reason\"".into())),
                ("a/src/t.rs", Entry::Triage),
            ],
        );
        assert_eq!(parse(&render(&r)).unwrap(), r);
        for bad in [
            "triage_ceiling = 0\n[files.\"a\"]\n",
            "triage_ceiling = 0\n[files.\"a\"]\ntriage = true\nexempt = \"r\"\n",
            "triage_ceiling = 0\n[files.\"a\"]\ntriage = false\n",
            "triage_ceiling = 0\n[files.\"a\"]\nunknown = 1\n",
            "[files.\"a\"]\ntriage = true\n",
            "triage_ceiling = -1\n",
            "mystery = 1\ntriage_ceiling = 0\n",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
