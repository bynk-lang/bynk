//! The triggers of the scheduled and deploy workflows (S3.4, #4897; D12 and D13a of
//! design/tracks/ci-cd-redesign.md).
//!
//! CodeQL and Scorecard run on a schedule and on dispatch, not per commit: per-commit runs cost about
//! 325 runner-hours in 22 days for no required check, and `due.yml` can only raise an alert for a
//! silent schedule if there is a schedule. The docs deploy has one trigger, so a merge produces one
//! run of it. `macos-tsc.yml` is retired. A pull request that puts one of these back fails here with
//! the workflow and the trigger named.

use std::fs;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The event names under a workflow's top-level `on:`: the two-space-indented keys of its block,
/// or the names of `on: name` / `on: [a, b]`. A line-based read, as `xtask::gates` reads jobs.
fn parse_triggers(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("on:") {
            let rest = rest.trim();
            if rest.is_empty() {
                inside = true;
            } else {
                found.extend(
                    rest.trim_matches(['[', ']'])
                        .split(',')
                        .map(|n| n.trim().to_string()),
                );
            }
            continue;
        }
        if inside {
            if !line.is_empty() && !line.starts_with(' ') && !line.starts_with('#') {
                break;
            }
            if let Some(key) = line.strip_prefix("  ")
                && !key.starts_with(' ')
                && !key.starts_with('#')
                && let Some((name, _)) = key.split_once(':')
            {
                found.push(name.to_string());
            }
        }
    }
    found
}

fn triggers(workflow: &str) -> Vec<String> {
    let text = fs::read_to_string(root().join(".github/workflows").join(workflow))
        .unwrap_or_else(|e| panic!("read {workflow}: {e}"));
    let found = parse_triggers(&text);
    assert!(!found.is_empty(), "{workflow} has no `on:` triggers");
    found
}

fn has(workflow: &str, event: &str) -> bool {
    triggers(workflow).iter().any(|t| t == event)
}

#[test]
fn a_scan_runs_on_a_schedule_and_on_dispatch_and_not_per_commit() {
    for workflow in ["codeql.yml", "codeql-emitted.yml", "scorecard.yml"] {
        let found = triggers(workflow);
        for wanted in ["schedule", "workflow_dispatch"] {
            assert!(
                found.iter().any(|t| t == wanted),
                "{workflow} must keep its `{wanted}` trigger (D12: a quiet schedule is what `due.yml` alerts on): {found:?}"
            );
        }
        for banned in ["push", "pull_request", "pull_request_target", "merge_group"] {
            assert!(
                !found.iter().any(|t| t == banned),
                "{workflow} must not run on `{banned}` (D12: scans are daily or weekly, not per commit): {found:?}"
            );
        }
    }
}

#[test]
fn the_scans_are_registered_at_their_cadence() {
    let gates = xtask::gates::load(&root()).expect("load the registry");
    for (gate, cadence, workflow) in [
        ("codeql", "daily", ".github/workflows/codeql.yml"),
        (
            "codeql-emitted",
            "daily",
            ".github/workflows/codeql-emitted.yml",
        ),
        ("scorecard", "weekly", ".github/workflows/scorecard.yml"),
    ] {
        let g = gates
            .get(gate)
            .unwrap_or_else(|| panic!("no `{gate}` gate"));
        assert_eq!(g.cadence, cadence, "{gate}");
        assert_eq!(g.workflow, workflow, "{gate}");
        assert!(!g.blocking, "{gate} is not a required check");
        assert_eq!(
            g.alerts, "ci-health",
            "{gate} alerts on silence through due.yml"
        );
    }
}

#[test]
fn a_merge_produces_one_docs_deploy() {
    // One trigger: the merge's `push`. A `workflow_run` on CI as well made two runs per merge.
    assert!(has("deploy-site.yml", "push"));
    for banned in ["workflow_run", "schedule", "pull_request", "merge_group"] {
        assert!(
            !has("deploy-site.yml", banned),
            "deploy-site.yml must not also trigger on `{banned}` (D13a: one deploy run per merge)"
        );
    }
}

/// Only a commit with a passed queue run gets a judging run of the docs deploy, so only those bound a
/// range. A commit bounded by its own green CI run (the stamp's) would drop out of every range and
/// its site changes would never be judged (the review of #4898).
#[test]
fn a_deploy_range_is_bounded_by_queue_passed_commits_alone() {
    let text = fs::read_to_string(root().join(".github/workflows/deploy-site.yml")).unwrap();
    let decide = text
        .split("\n  deploy:\n")
        .next()
        .expect("the decide job comes before the deploy job");
    let prev = decide
        .lines()
        .skip_while(|l| !l.contains("prev=$("))
        .take(3)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(prev.contains("queue_green"), "{prev}");
    assert!(
        !decide.contains("main_green"),
        "`decide` must not bound a range by `main`'s own green push runs: {prev}"
    );
}

#[test]
fn the_macos_tsc_workflow_is_retired() {
    assert!(
        !root().join(".github/workflows/macos-tsc.yml").exists(),
        "macos-tsc.yml is retired (E2): the nightly's full `ci` profile on macOS and the release gate \
         run the corpus tsc check there"
    );
    let gates = xtask::gates::load(&root()).expect("load the registry");
    assert!(
        gates.values().all(|g| !g.workflow.contains("macos-tsc")),
        "no gate maps the retired workflow"
    );
}

#[test]
fn the_trigger_reader_reads_a_block_an_inline_name_and_a_list() {
    // The reader is what the tests above stand on, so it is tried on each shape.
    let block = "name: a\non:\n  push:\n    branches: [main]\n  # a comment\n  schedule:\n    - cron: \"0 7 * * *\"\npermissions: {}\njobs:\n  build:\n    runs-on: x\n";
    assert_eq!(parse_triggers(block), ["push", "schedule"]);
    assert_eq!(
        parse_triggers("on: workflow_dispatch\njobs: {}\n"),
        ["workflow_dispatch"]
    );
    assert_eq!(
        parse_triggers("on: [push, pull_request]\n"),
        ["push", "pull_request"]
    );
    assert_eq!(triggers("codeql.yml"), ["schedule", "workflow_dispatch"]);
}
