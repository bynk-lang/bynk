//! The one-action release (S5.1 #4908, S5.2): what `release-cut.yml` may do, and where. The `cut` job
//! runs the build and the tests and can write nothing outside its runner: a read-only token, no
//! secret, nothing that pushes. The `land` job runs only when a publish was asked for, checks what it
//! was handed, and mints the App token after the last step that runs any of the repository's code. A
//! change that moves one of those lines fails here and must be argued in review.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The workflow without its comment lines, so a note that says "no push" is not read as one.
fn code() -> String {
    let path = repo().join(".github/workflows/release-cut.yml");
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {path:?}: {e}"))
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// (what comes before the jobs, the `cut` job, the `land` job).
fn parts() -> (String, String, String) {
    let code = code();
    let (head, jobs) = code.split_once("\njobs:\n  cut:\n").expect("a cut job");
    let (cut, land) = jobs.split_once("\n  land:\n").expect("a land job after it");
    let another = land
        .lines()
        .any(|l| l.starts_with("  ") && !l.starts_with("   "));
    assert!(!another, "a third job needs its own rules here");
    (head.to_string(), cut.to_string(), land.to_string())
}

fn at(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("nothing runs `{needle}`"))
}

fn assert_order(text: &str, needles: &[&str]) {
    for pair in needles.windows(2) {
        assert!(
            at(text, pair[0]) < at(text, pair[1]),
            "`{}` must come before `{}`",
            pair[0],
            pair[1]
        );
    }
}

#[test]
fn it_is_dispatched_by_hand_and_is_a_dry_run_unless_asked() {
    let (head, _, land) = parts();
    let on: Vec<&str> = head
        .lines()
        .skip_while(|l| !l.starts_with("on:"))
        .skip(1)
        .take_while(|l| l.starts_with(' '))
        .filter(|l| !l.starts_with("   "))
        .collect();
    assert_eq!(on, ["  workflow_dispatch:"], "no other trigger");
    let publish = &head[at(&head, "      publish:")..];
    assert!(publish.contains("type: boolean\n        default: false"));
    assert!(land.contains("\n    if: inputs.publish\n"), "{land}");
    assert!(land.contains("needs: cut\n"));
}

#[test]
fn the_job_that_runs_the_build_can_write_nothing() {
    let (head, cut, _) = parts();
    assert!(head.contains("\npermissions:\n  contents: read\n"));
    for wide in ["write", "read-all"] {
        assert!(!head.contains(wide) && !cut.contains(wide), "`{wide}`");
    }
    for banned in [
        "secrets.",
        "create-github-app-token",
        "git push",
        "git tag",
        "gh release",
        "refs/tags",
        "x-access-token",
        "--method",
    ] {
        assert!(!cut.contains(banned), "`cut` must not contain `{banned}`");
    }
    // Its token goes to the two steps that ask GitHub something, before any of the build runs.
    assert_eq!(cut.matches("github.token").count(), 2);
    assert_order(
        &cut,
        &["check-releaser.sh", "release-ready.sh", "stamp --apply"],
    );
    assert!(!cut[at(&cut, "stamp --apply")..].contains("github.token"));
}

#[test]
fn neither_checkout_keeps_a_credential() {
    let (_, cut, land) = parts();
    for job in [&cut, &land] {
        assert_eq!(job.matches("actions/checkout@").count(), 1);
        assert_eq!(job.matches("persist-credentials: false").count(), 1);
    }
    assert!(land.contains("ref: ${{ needs.cut.outputs.base }}"));
}

#[test]
fn the_cut_is_checked_before_it_is_handed_on() {
    let (_, cut, _) = parts();
    assert_order(
        &cut,
        &[
            "stamp --apply",
            "release-version.sh valid \"$VERSION\"",
            "scripts/bump-version.sh \"$ver\"",
            "release-page --apply",
            "release-diff --base",
            "cargo test --package xtask --locked\n",
            "--test release_checks -- --ignored",
            "release-version --dev",
            "git bundle create",
        ],
    );
    assert!(!cut.contains("continue-on-error"));
}

#[test]
fn the_token_is_minted_after_the_last_step_that_runs_the_repositorys_code() {
    let (_, _, land) = parts();
    assert!(!land.contains("contents: write"), "the App token pushes");
    assert_order(
        &land,
        &[
            "check-releaser.sh",
            "cargo build",
            "check-release-commits.sh",
            "create-github-app-token",
            "release-ready.sh",
            "git push --atomic",
            "deploy-site.yml",
        ],
    );
    let after = &land[at(&land, "create-github-app-token")..];
    for runner in ["cargo", "npm", "node ", "xtask"] {
        assert!(!after.contains(runner), "`{runner}` runs beside the token");
    }
    assert_eq!(land.matches("steps.app-token.outputs.token").count(), 1);
    // `main` and the tag, both or neither, and never by force.
    assert!(after.contains("\"release-dev:refs/heads/main\" \"release-cut:refs/tags/v$VERSION\""));
    assert_eq!(land.matches("git push").count(), 1);
    assert!(!land.contains("--force") && !land.contains("\"+"));
}

/// An input is attacker-shaped text to a shell, so no expression stands inside a script: each is a
/// whole `key: value` of the YAML, and a script reads it from its environment.
#[test]
fn an_expression_never_stands_inside_a_script() {
    for line in code().lines().filter(|l| l.contains("${{")) {
        let whole = line.trim().split_once(": ").is_some_and(|(key, value)| {
            key.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && value.starts_with("${{")
                && value.ends_with("}}")
        });
        assert!(whole, "{line}");
    }
}

/// The base's CI run tests the code at the development version, so what reads the version is tested
/// again at the release's. A new test file that reads it is added to that step.
#[test]
fn every_test_that_reads_the_version_runs_on_the_release_commit() {
    let (_, cut, _) = parts();
    let mut reads = BTreeSet::new();
    for entry in fs::read_dir(repo()).unwrap() {
        let krate = entry.unwrap().file_name().into_string().unwrap();
        if krate == "xtask" || !repo().join(&krate).join("Cargo.toml").exists() {
            continue;
        }
        let Ok(tests) = fs::read_dir(repo().join(&krate).join("tests")) else {
            continue;
        };
        for test in tests {
            let path = test.unwrap().path();
            if path.extension().is_some_and(|e| e == "rs")
                && fs::read_to_string(&path)
                    .unwrap()
                    .contains("env!(\"CARGO_PKG_VERSION\")")
            {
                let stem = path.file_stem().unwrap().to_str().unwrap().to_string();
                reads.insert((krate.clone(), stem));
            }
        }
    }
    assert!(reads.len() >= 3, "{reads:?}");
    for (krate, test) in reads {
        assert!(
            cut.lines()
                .any(|l| l.contains(&format!("--package {krate} "))
                    && l.split_whitespace().any(|w| w == test)),
            "{krate}/tests/{test}.rs reads the version: add it to \"Test what reads the version\""
        );
    }
}
