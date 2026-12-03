//! S3.3 (#4944): the shape of `ci-command.yml` (a write-capable token runs on `issue_comment`) and of the
//! dispatch path in `ci.yml`. Line-based, as `ci_triggers.rs` reads workflows. A change that interpolates
//! an event value into a script, checks out the pull request, widens `actions: write`, or lets a
//! dispatched run skip a check a pull request run makes, fails here with what it broke.

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(rel),
    )
    .unwrap()
}

fn code_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect()
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

#[test]
fn command_workflow_passes_every_value_through_env() {
    let text = read(".github/workflows/ci-command.yml");
    let lines = code_lines(&text);
    let mut i = 0;
    let mut runs = 0;
    while i < lines.len() {
        let l = lines[i];
        if let Some(rest) = l.trim_start().strip_prefix("run:") {
            runs += 1;
            assert!(!rest.contains("${{"), "a `run:` interpolates: {l}");
            let n = indent(l);
            let mut j = i + 1;
            while j < lines.len() && (lines[j].trim().is_empty() || indent(lines[j]) > n) {
                assert!(
                    !lines[j].contains("${{"),
                    "a `run:` block interpolates: {}",
                    lines[j]
                );
                j += 1;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    assert_eq!(runs, 2, "check and dispatch each have one step");
}

#[test]
fn command_workflow_never_touches_the_pull_request_code() {
    let text = read(".github/workflows/ci-command.yml");
    let code = code_lines(&text).join("\n");
    assert!(!code.contains("pull_request_target"));
    assert!(
        !code.contains("head.sha") && !code.contains("head.ref"),
        "no PR ref is used"
    );
    // Every checkout is the default branch's (no `ref:` input) and keeps no credentials.
    assert!(!code.contains("\n          ref:"), "a checkout names a ref");
    assert_eq!(
        code.matches("persist-credentials: false").count(),
        code.matches("actions/checkout@").count()
    );
    assert!(code.contains("types: [created]"), "created events only");
    assert!(
        code.contains("\npermissions: {}"),
        "top-level permissions start empty"
    );
}

#[test]
fn command_workflow_pins_actions_and_confines_actions_write() {
    let text = read(".github/workflows/ci-command.yml");
    for l in code_lines(&text) {
        if let Some(rest) = l
            .trim_start()
            .strip_prefix("- uses:")
            .or_else(|| l.trim_start().strip_prefix("uses:"))
        {
            let sha = rest.trim().split('@').nth(1).unwrap_or("");
            let sha = sha.split_whitespace().next().unwrap_or("");
            assert!(
                sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()),
                "not pinned: {l}"
            );
        }
    }
    let code = code_lines(&text).join("\n");
    assert_eq!(
        code.matches("actions: write").count(),
        1,
        "one job holds actions: write"
    );
    let dispatch = code.split("\n  dispatch:").nth(1).expect("a dispatch job");
    assert!(dispatch.contains("actions: write"), "and it is `dispatch`");
    assert!(
        dispatch.contains("needs.check.outputs.ok == 'true'"),
        "which runs only once check approved"
    );
}

#[test]
fn ci_yml_dispatch_path_cannot_report_for_another_commit() {
    let text = read(".github/workflows/ci.yml");
    let code = code_lines(&text).join("\n");
    // Inputs.
    let on = code.split("\njobs:").next().unwrap();
    assert!(
        on.contains("workflow_dispatch:") && on.contains("      pr:") && on.contains("      sha:")
    );
    // The guard runs in `changes`, after the checkout and before the path filter and the stage.
    let changes = code.split("\n  changes:").nth(1).unwrap();
    let guard = changes
        .find("bash scripts/ci/dispatch-guard.sh")
        .expect("guard step");
    assert!(guard > changes.find("actions/checkout@").unwrap());
    assert!(guard < changes.find("dorny/paths-filter").unwrap());
    assert!(guard < changes.find("id: stage").unwrap());
    // It is fed through env.
    assert!(
        changes.contains("WANTED_SHA: ${{ inputs.sha }}")
            && changes.contains("PR: ${{ inputs.pr }}")
    );
    // Dispatch is never self-hosted, and never promotes (no silent draft/ready toggle).
    assert!(code.contains("github.event_name != 'workflow_dispatch'"));
    let promote_block = code.split("\n  promote:").nth(1).unwrap();
    let promote_if = &promote_block[..promote_block.find("runs-on:").unwrap()];
    assert!(
        promote_if.contains("github.event.pull_request.head.repo.full_name == github.repository")
    );
    // The checks a pull request run makes are made by a dispatched run too.
    let dr = code.split("\n  dependency-review:").nth(1).unwrap();
    let dr_if = dr
        .lines()
        .find(|l| l.trim_start().starts_with("if:"))
        .unwrap();
    assert!(dr_if.contains("workflow_dispatch"), "{dr_if}");
    assert_eq!(
        code.matches("workflow_dispatch) BASE_SHA=").count(),
        2,
        "both base-revision checks"
    );
    assert!(code.contains("workflow_dispatch) [ \"$DISPATCH_DRAFT\" = true ]"));
}

#[test]
fn due_sweep_job_is_report_only_and_never_runs_for_a_pull_request() {
    let text = read(".github/workflows/due.yml");
    let code = code_lines(&text).join("\n");
    let sweep = code.split("\n  sweep:").nth(1).expect("a sweep job");
    let sweep = sweep.split("\n  report-sweep-failure:").next().unwrap();
    let sweep = sweep
        .split("\n  # The lazy trigger must not break unseen")
        .next()
        .unwrap();
    assert!(
        sweep.contains("github.event_name == 'push'"),
        "runs on a push to main"
    );
    assert!(
        !sweep.contains("'pull_request'"),
        "a pull request's run never reaches it"
    );
    assert!(
        !sweep.contains("actions: write"),
        "it only reports, so it cannot start anything"
    );
    assert!(sweep.contains("issues: write") && sweep.contains("actions: read"));
    assert!(
        sweep.contains("set -euo pipefail"),
        "a failed scan must fail the job"
    );
    assert!(
        sweep.contains("findings=$(bash scripts/ci/ci-sweep-scan.sh)")
            && sweep.contains("ci-sweep-report.sh"),
        "the scan runs on its own, then feeds the report"
    );
    assert!(
        sweep.contains("group: ci-sweep"),
        "one at a time with the cron's sweep"
    );
    for l in sweep.lines().filter(|l| l.trim_start().starts_with("run:")) {
        assert!(!l.contains("${{"), "a `run:` interpolates: {l}");
    }
}

#[test]
fn command_workflow_jobs_that_reply_can_write_comments_on_a_pull_request() {
    // Both jobs reply on the pull request through the issues endpoint. The first live run (#4954) was
    // refused with HTTP 403 (S3.3, #4944); which call it was is unproven, so the jobs hold both scopes a
    // comment could need until a named failure says otherwise.
    let text = read(".github/workflows/ci-command.yml");
    let code = code_lines(&text).join("\n");
    for job in ["check", "dispatch"] {
        let block = code
            .split(&format!("\n  {job}:"))
            .nth(1)
            .unwrap_or_else(|| panic!("a {job} job"));
        let block = block.split("\n    steps:").next().unwrap();
        assert!(block.contains("issues: write"), "{job}");
        assert!(block.contains("pull-requests: write"), "{job}");
    }
}
