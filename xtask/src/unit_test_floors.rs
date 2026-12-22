//! The unit-test floors (slice 3.4 of the back-half paydown track, spine #3676).
//!
//! Each product crate has a floor on its **own-unit-test density**: test functions
//! under the crate's `src/`, per 1,000 production lines. The floors are committed in
//! `xtask/unit-test-floors.txt`, and `xtask/tests/unit_test_floors_ratchet.rs` is the gate.
//!
//! Density, not coverage, because it costs nothing to read: the coverage of each crate by
//! its own tests needs an instrumented build of the workspace. The review that set the
//! floors records both (`design/reviews/2026-12-21-unit-test-coverage-review.md`).
//!
//! Only a crate's own unit tests count. Tests under `tests/`, and the `bynk-tests` corpus,
//! do not: the floor is there so that code added to a crate brings tests that run without
//! the rest of the toolchain. Production lines are [`crate::module_lines`]'s measure, so a
//! test helper is neither production code nor a test.
//!
//! The rule is a ratchet:
//!
//! 1. a crate may not fall below its floor;
//! 2. every product crate has a floor, and every floor names one;
//! 3. `cargo xtask unit-test-floors --apply` raises floors from the tree and never lowers
//!    one. Lowering a floor is an edit by hand, justified in review.
//!
//! A floor is set at [`HEADROOM_PERCENT`] under the measured density. Without that gap a
//! small change that needs no new test would turn the gate red, and two pull requests that
//! each pass alone could fail together in the merge queue.

use std::path::Path;

use crate::greenfield_status::{rust_files, top_level_crate_dirs};
use crate::module_lines::measure_workspace;

/// The committed floors, relative to the repository root.
pub const FLOORS_FILE: &str = "xtask/unit-test-floors.txt";

/// How far under the measured density a new floor is set, in per cent.
pub const HEADROOM_PERCENT: usize = 5;

/// Crates that hold no product code, so a floor on their own tests would say nothing: the
/// integration corpus, its fixtures, this automation crate, and the grammar's test binding.
const NOT_PRODUCT: [&str; 4] = ["bynk-tests", "bynk-testkit", "xtask", "tree-sitter-bynk"];

/// One crate's own unit tests and production lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Density {
    pub krate: String,
    pub tests: usize,
    pub lines: usize,
}

impl Density {
    /// Tests per 1,000 production lines, in tenths and rounded down.
    pub fn tenths(&self) -> usize {
        10_000 * self.tests / self.lines.max(1)
    }

    /// The floor this reading supports, in tenths: [`HEADROOM_PERCENT`] under the density.
    pub fn supported_floor(&self) -> usize {
        self.tenths() * (100 - HEADROOM_PERCENT) / 100
    }
}

/// A density in tenths, as written in the floors file: `76` is `7.6`.
pub fn show(tenths: usize) -> String {
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// `#[test]` and `#[tokio::test]` functions in `source`. An attribute counts when it starts its line, so one
/// named in a comment or a string does not.
fn count_tests(source: &str) -> usize {
    source
        .lines()
        .map(str::trim_start)
        .filter(|l| l.starts_with("#[test]") || l.starts_with("#[tokio::test"))
        .count()
}

/// Every product crate's density, by crate name.
pub fn measure(root: &Path) -> Vec<Density> {
    let lines = measure_workspace(root);
    top_level_crate_dirs(root)
        .into_iter()
        .filter_map(|dir| {
            let krate = dir.file_name()?.to_string_lossy().to_string();
            if NOT_PRODUCT.contains(&krate.as_str()) {
                return None;
            }
            let tests = rust_files(&dir.join("src"))
                .iter()
                .map(|(_, contents)| count_tests(contents))
                .sum();
            let prefix = format!("{krate}/");
            let lines = lines
                .iter()
                .filter(|(file, _)| file.starts_with(&prefix))
                .map(|(_, n)| n)
                .sum();
            Some(Density {
                krate,
                tests,
                lines,
            })
        })
        .collect()
}

/// The committed floors in tenths, from `crate = tests per 1,000 production lines` with one
/// decimal; `#` starts a comment.
pub fn read_floors(root: &Path) -> Result<Vec<(String, usize)>, String> {
    let text = std::fs::read_to_string(root.join(FLOORS_FILE))
        .map_err(|e| format!("cannot read {FLOORS_FILE}: {e}"))?;
    parse_floors(&text)
}

fn parse_floors(text: &str) -> Result<Vec<(String, usize)>, String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .map(|l| {
            l.split_once('=')
                .and_then(|(k, n)| Some((k.trim().to_string(), parse_tenths(n.trim())?)))
                .ok_or_else(|| {
                    format!("{FLOORS_FILE}: unparseable line {l:?}: write `crate = 7.6`")
                })
        })
        .collect()
}

/// `7.6` as `76`: digits, a point and one digit.
fn parse_tenths(n: &str) -> Option<usize> {
    let (whole, tenth) = n.split_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || !digits(tenth) || tenth.len() != 1 {
        return None;
    }
    Some(10 * whole.parse::<usize>().ok()? + tenth.parse::<usize>().ok()?)
}

/// The floors file's text for a measurement. A crate keeps its committed floor when that is
/// the higher of the two.
pub fn render_floors(measured: &[Density], floors: &[(String, usize)]) -> String {
    let mut s = format!(
        "# Floors on each product crate's own unit tests (back-half paydown 3.4, #3676).\n\
         # `crate = n`: at least n test functions under the crate's `src/` for every 1,000\n\
         # production lines there. Tests in `tests/` and in `bynk-tests` do not count. A crate may\n\
         # not fall below its floor: add unit tests with the code. `cargo xtask unit-test-floors`\n\
         # prints the readings, and `--apply` raises each floor to {HEADROOM_PERCENT}% under its reading. It never\n\
         # lowers one; lowering a floor is an edit by hand, justified in review.\n"
    );
    for d in measured {
        let committed = floors
            .iter()
            .find(|(k, _)| *k == d.krate)
            .map_or(0, |(_, n)| *n);
        let floor = committed.max(d.supported_floor());
        s.push_str(&format!("{} = {}\n", d.krate, show(floor)));
    }
    s
}

/// What is wrong, if anything: a crate under its floor, a crate with none, and a floor that
/// names no product crate.
pub fn violations(measured: &[Density], floors: &[(String, usize)]) -> Vec<String> {
    let mut out = Vec::new();
    for d in measured {
        match floors.iter().find(|(k, _)| *k == d.krate) {
            None => out.push(format!(
                "{} has no floor: record one with `cargo xtask unit-test-floors --apply`",
                d.krate
            )),
            Some((_, floor)) if d.tenths() < *floor => {
                let need = (floor * d.lines).div_ceil(10_000);
                out.push(format!(
                    "{} has {} unit tests for {} production lines ({} per 1,000), under its \
                     floor of {}: add at least {}",
                    d.krate,
                    d.tests,
                    d.lines,
                    show(d.tenths()),
                    show(*floor),
                    need - d.tests
                ));
            }
            Some(_) => {}
        }
    }
    for (krate, _) in floors {
        if !measured.iter().any(|d| d.krate == *krate) {
            out.push(format!(
                "{krate} has a floor but is no product crate here: remove it from {FLOORS_FILE}"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(krate: &str, tests: usize, lines: usize) -> Density {
        Density {
            krate: krate.into(),
            tests,
            lines,
        }
    }

    fn f(krate: &str, floor: usize) -> (String, usize) {
        (krate.to_string(), floor)
    }

    #[test]
    fn an_attribute_counts_only_where_it_starts_a_line() {
        let src = "#[test]\nfn a() {}\n    #[tokio::test(flavor = \"x\")]\n    async fn b() {}\n// #[test]\nlet s = \"#[test]\";\n";
        assert_eq!(count_tests(src), 2);
    }

    #[test]
    fn a_new_floor_sits_under_the_reading() {
        let reading = d("a", 40, 2000);
        assert_eq!(show(reading.tenths()), "20.0");
        assert_eq!(show(reading.supported_floor()), "19.0");
        assert_eq!(d("a", 0, 500).supported_floor(), 0);
    }

    #[test]
    fn a_crate_under_its_floor_is_told_how_many_tests_it_needs() {
        let v = violations(&[d("a", 27, 2000)], &[f("a", 140)]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].ends_with("floor of 14.0: add at least 1"), "{v:?}");
        assert!(violations(&[d("a", 28, 2000)], &[f("a", 140)]).is_empty());
    }

    #[test]
    fn a_crate_with_no_floor_and_a_floor_with_no_crate_are_reported() {
        let v = violations(&[d("new", 1, 10)], &[f("gone", 30)]);
        assert!(v.iter().any(|x| x.contains("new has no floor")), "{v:?}");
        assert!(v.iter().any(|x| x.contains("gone has a floor")), "{v:?}");
    }

    #[test]
    fn apply_raises_a_floor_and_never_lowers_one() {
        let text = render_floors(
            &[d("up", 50, 1000), d("down", 10, 1000)],
            &[f("up", 200), f("down", 300)],
        );
        assert_eq!(
            parse_floors(&text).unwrap(),
            vec![f("up", 475), f("down", 300)]
        );
    }

    #[test]
    fn a_line_that_is_not_a_floor_is_an_error() {
        for bad in ["a: 2.0", "a = 2", "a = 2.05", "a = many", "a = +2.0"] {
            assert!(parse_floors(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_floors("a = 2.5 # why\n").unwrap(), vec![f("a", 25)]);
    }
}
