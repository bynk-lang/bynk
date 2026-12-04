//! S1.2 (#4946): the release-time checks are wired where D7.2 says, and each still catches a
//! deliberate regression.
//!
//! The checks themselves (`tests/release_checks.rs`) are `#[ignore]`d, so no pull request runs
//! them. What a pull request does run is this file: it pins [`MOVED`] to the test file and to both
//! release workflows (a moved check cannot be left running nowhere), and it asks each check of a
//! stale scratch tree to show it still fails.

use std::fs;
use std::path::{Path, PathBuf};

use xtask::editor_contract::{SNAPSHOT_PATH, render};
use xtask::greenfield_status::{GATED_PROBES, Probe};
use xtask::release_checks::{
    MOVED, decisions_index_problems, editor_contract_problems, greenfield_table_problems,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    fs::read_to_string(repo().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

/// The names of `#[test]` functions in `src`, with whether each is `#[ignore]`d.
fn tests_in(src: &str) -> Vec<(String, bool)> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if l.trim() != "#[test]" {
            continue;
        }
        let mut ignored = false;
        let mut j = i + 1;
        while let Some(next) = lines.get(j) {
            let t = next.trim();
            if t.starts_with("#[ignore") {
                ignored = true;
            } else if let Some(rest) = t.strip_prefix("fn ") {
                let name = rest.split('(').next().unwrap().trim();
                out.push((name.to_string(), ignored));
                break;
            } else if !t.starts_with("#[") {
                break;
            }
            j += 1;
        }
    }
    out
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn every_moved_check_is_an_ignored_test_in_the_release_checks_binary() {
    let found = tests_in(&read("xtask/tests/release_checks.rs"));
    let mut names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
    names.sort();
    let mut moved: Vec<&str> = MOVED.to_vec();
    moved.sort();
    assert_eq!(
        names, moved,
        "release_checks.rs and MOVED must name the same tests"
    );
    for (name, ignored) in &found {
        assert!(
            ignored,
            "{name} is not #[ignore]d, so every pull request would run it: a release check is \
             `#[ignore]` and run by the release with `-- --ignored`"
        );
    }
}

#[test]
fn a_moved_check_is_not_also_run_on_pull_requests() {
    let mut files = Vec::new();
    rs_files(&repo().join("xtask/tests"), &mut files);
    for f in files {
        if f.file_name().is_some_and(|n| n == "release_checks.rs") {
            continue;
        }
        for (name, _) in tests_in(&fs::read_to_string(&f).unwrap()) {
            assert!(
                !MOVED.contains(&name.as_str()),
                "{} still defines moved check `{name}`: it belongs only in release_checks.rs",
                f.display()
            );
        }
    }
}

#[test]
fn the_release_dry_run_and_the_release_both_run_the_moved_checks() {
    for wf in [
        ".github/workflows/release-dry-run.yml",
        ".github/workflows/release.yml",
    ] {
        let text = read(wf);
        assert!(
            text.contains("--test release_checks -- --ignored"),
            "{wf} must run `cargo test -p xtask --locked --test release_checks -- --ignored`"
        );
    }
    // The release job is what the publish gate waits on: it is a job of its own that needs
    // `verify`, runs the binary, and `tests-passed` needs it and refuses unless it succeeded.
    let release = read(".github/workflows/release.yml");
    let job = release
        .split("\n  release-checks:\n")
        .nth(1)
        .and_then(|rest| rest.split("\n  # ").next())
        .expect("a release-checks job");
    assert!(job.contains("needs: verify"), "{job}");
    assert!(
        job.contains("cargo test --package xtask --locked --test release_checks -- --ignored"),
        "{job}"
    );
    assert!(release.contains("needs: [plan, test, release-checks]"));
    assert!(release.contains("CHECKS: ${{ needs.release-checks.result }}"));
    assert!(release.contains("if [ \"$CHECKS\" != \"success\" ]; then"));
    // And nothing that runs on a pull request, the queue or after a merge does.
    let ci = read(".github/workflows/ci.yml");
    assert!(
        !ci.contains("--test release_checks"),
        "ci.yml runs the release-time checks; they run only in the release dry run and the release"
    );
}

/// A scratch tree with `files` (path, text), under a unique directory.
fn scratch(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("bynk-release-checks-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for (rel, text) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    dir
}

#[test]
fn a_stale_editor_contract_snapshot_fails_the_release_check() {
    let current = scratch("ec-ok", &[(SNAPSHOT_PATH, &render())]);
    assert!(editor_contract_problems(&current).is_empty());
    let stale = scratch("ec-stale", &[(SNAPSHOT_PATH, &format!("{}\n ", render()))]);
    let problems = editor_contract_problems(&stale);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("stale"), "{problems:?}");
    let missing = scratch("ec-none", &[]);
    assert_eq!(editor_contract_problems(&missing).len(), 1);
}

#[test]
fn the_decisions_index_release_check_names_a_missing_row_and_a_dangling_link() {
    let ok = scratch(
        "di-ok",
        &[
            ("design/decisions/0001-a.md", "x"),
            ("design/decisions/README.md", "| 1 | [a](0001-a.md) | s |\n"),
        ],
    );
    assert!(decisions_index_problems(&ok).is_empty());

    let missing = scratch(
        "di-missing",
        &[
            ("design/decisions/0001-a.md", "x"),
            ("design/decisions/0002-b.md", "x"),
            ("design/decisions/README.md", "| 1 | [a](0001-a.md) | s |\n"),
        ],
    );
    let p = decisions_index_problems(&missing);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].contains("0002-b.md") && p[0].contains("no row"),
        "{p:?}"
    );

    let dangling = scratch(
        "di-dangling",
        &[
            ("design/decisions/0001-a.md", "x"),
            (
                "design/decisions/README.md",
                "| 1 | [a](0001-a.md) | s |\n| 2 | [b](0002-b.md) | s |\n",
            ),
        ],
    );
    let p = decisions_index_problems(&dangling);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].contains("0002-b.md") && p[0].contains("does not exist"),
        "{p:?}"
    );
}

fn probes(reads: &str) -> Vec<Probe> {
    GATED_PROBES
        .iter()
        .map(|name| Probe {
            name,
            gated: true,
            reads: reads.to_string(),
        })
        .collect()
}

fn table(rows: &[(&str, &str)]) -> String {
    let mut t = String::from("| Probe | Gated | Reads |\n|---|---|---|\n");
    for (name, reads) in rows {
        t.push_str(&format!("| `{name}` | yes | {reads} |\n"));
    }
    t
}

#[test]
fn a_stale_greenfield_table_fails_the_release_check_unless_a_pending_file_names_the_move() {
    fn rows(moved: &'static str) -> Vec<(&'static str, &'static str)> {
        GATED_PROBES
            .iter()
            .map(|n| (*n, if *n == GATED_PROBES[0] { moved } else { "1" }))
            .collect()
    }
    let current = scratch(
        "gf-ok",
        &[("design/greenfield-status.md", &table(&rows("1")))],
    );
    assert!(greenfield_table_problems(&probes("1"), &current).is_empty());

    let stale = scratch(
        "gf-stale",
        &[("design/greenfield-status.md", &table(&rows("2")))],
    );
    let problems = greenfield_table_problems(&probes("1"), &stale);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains(GATED_PROBES[0]) && problems[0].contains("\"2\""),
        "{problems:?}"
    );

    // The probe list out of step with the gated run is its own failure.
    let short = &probes("1")[1..];
    assert!(
        greenfield_table_problems(short, &current)
            .iter()
            .any(|p| p.contains("GATED_PROBES"))
    );
}

/// The stamp absorbs a gated probe's unacknowledged move and says so: the routine stamp reports it
/// on the CI health issue as the gate `greenfield-unacknowledged`, failing while the latest stamp
/// absorbed one and passing once a stamp has none.
#[test]
fn the_routine_stamp_reports_unacknowledged_moves_and_clears_them() {
    let wf = read(".github/workflows/stamp-batch.yml");
    // The stamp step publishes what it absorbed, and that it ran.
    assert!(wf.contains("unacknowledged: ${{ steps.stamp.outputs.unacknowledged }}"));
    assert!(wf.contains("ran: ${{ steps.stamp.outputs.ran }}"));
    assert!(wf.contains("echo \"ran=true\" >> \"$GITHUB_OUTPUT\""));
    // One reporting job, after the stamp, that runs whenever a stamp ran.
    let job = wf
        .split("\n  report-unacknowledged:\n")
        .nth(1)
        .expect("a report-unacknowledged job");
    assert!(job.contains("needs: stamp"));
    assert!(job.contains("if: always() && needs.stamp.outputs.ran == 'true'"));
    assert!(job.contains("uses: ./.github/workflows/ci-health.yml"));
    assert!(job.contains("gate: greenfield-unacknowledged"));
    // Failing with names, passing without: the later clean stamp clears the report.
    assert!(job.contains(
        "state: ${{ needs.stamp.outputs.unacknowledged != '' && 'failing' || 'passing' }}"
    ));
    // The job needs only to read the repository and write the issue.
    assert!(job.contains("contents: read") && job.contains("issues: write"));
    assert!(!job.contains("contents: write"));
    // The gate is registered, owned and not blocking.
    let gates = read(".github/gates.toml");
    assert!(gates.contains("[gate.\"greenfield-unacknowledged\"]"));
    assert!(gates.contains("jobs = [\"report-unacknowledged\"]"));
}

#[test]
fn the_release_cut_derives_what_the_release_checks() {
    // A stale snapshot and a stale table row: after the derivation both release checks pass.
    let rows = |moved: &'static str| -> Vec<(&'static str, &'static str)> {
        GATED_PROBES
            .iter()
            .map(|n| (*n, if *n == GATED_PROBES[0] { moved } else { "1" }))
            .collect()
    };
    let root = scratch(
        "derive",
        &[
            (SNAPSHOT_PATH, "stale"),
            ("design/greenfield-status.md", &table(&rows("2"))),
        ],
    );
    assert!(!editor_contract_problems(&root).is_empty());
    assert!(!greenfield_table_problems(&probes("1"), &root).is_empty());
    let moved = xtask::release_checks::derive_for_release(&root, &probes("1")).unwrap();
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(moved[0].name, GATED_PROBES[0]);
    assert!(editor_contract_problems(&root).is_empty());
    assert!(greenfield_table_problems(&probes("1"), &root).is_empty());
    // A second derivation finds nothing to absorb.
    assert!(
        xtask::release_checks::derive_for_release(&root, &probes("1"))
            .unwrap()
            .is_empty()
    );
}
