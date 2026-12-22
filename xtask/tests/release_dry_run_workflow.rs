//! The release dry run can write nothing outside its runner (S5.1, #4908). This pins the properties
//! the maintainer was promised: it is dispatch-only, its token is `contents: read` and nothing
//! broader, it uses no secret and no App token, it has no push, tag or release step, it keeps no
//! credential in `.git/config`, and it refuses a diff outside the allowlist before it validates.
//! A change that adds one of those fails here and must be argued in review (S5.2 is where a push
//! belongs, with its own ruling).

use std::fs;
use std::path::PathBuf;

fn workflow() -> String {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/release-dry-run.yml");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"))
}

/// The workflow without its comment lines, so a note that says "no `git push`" is not read as one.
fn code() -> String {
    workflow()
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn it_is_dispatch_only() {
    let code = code();
    let on: Vec<&str> = code
        .lines()
        .skip_while(|l| !l.starts_with("on:"))
        .skip(1)
        .take_while(|l| l.starts_with(' '))
        .filter(|l| l.starts_with("  ") && !l.starts_with("   "))
        .collect();
    assert_eq!(on, ["  workflow_dispatch:"], "no other trigger: {on:?}");
}

#[test]
fn its_token_is_contents_read_and_no_job_widens_it() {
    let code = code();
    let blocks: Vec<usize> = code.match_indices("permissions:").map(|(i, _)| i).collect();
    assert_eq!(
        blocks.len(),
        1,
        "one `permissions:` block, at the workflow level, and none per job"
    );
    let after = &code[blocks[0]..];
    let block: Vec<&str> = after
        .lines()
        .skip(1)
        .take_while(|l| l.starts_with(' '))
        .collect();
    assert_eq!(
        block,
        ["  contents: read"],
        "the only permission is `contents: read`"
    );
    assert!(
        code.lines().any(|l| l == "permissions:"),
        "the block is top-level, so it covers every job"
    );
    for wider in ["write", "id-token", "write-all", "read-all"] {
        assert!(
            !code.contains(wider),
            "`{wider}` has no place in a read-only workflow"
        );
    }
}

#[test]
fn it_has_no_secret_no_app_token_and_nothing_that_pushes() {
    let code = code();
    for banned in [
        "secrets.",
        "secrets:",
        "create-github-app-token",
        "STAMP_APP",
        "github.token",
        "GITHUB_TOKEN",
        "GH_TOKEN",
        "git push",
        "git tag",
        "gh release",
        "gh api",
        "gh pr",
        "softprops",
        "refs/tags",
        "--atomic",
        "x-access-token",
    ] {
        assert!(
            !code.contains(banned),
            "release-dry-run.yml must not contain `{banned}`"
        );
    }
}

#[test]
fn it_keeps_no_credential_in_the_checkout() {
    let code = code();
    let checkouts = code.matches("actions/checkout@").count();
    assert_eq!(checkouts, 1);
    assert_eq!(
        code.matches("persist-credentials: false").count(),
        checkouts,
        "every checkout drops its credentials"
    );
}

#[test]
fn the_allowlist_gate_runs_after_the_cut_and_before_the_validation() {
    let code = code();
    let at = |needle: &str| {
        code.find(needle)
            .unwrap_or_else(|| panic!("no step runs `{needle}`"))
    };
    let (stamp, version, cut, check, validate) = (
        at("stamp --apply"),
        at("scripts/bump-version.sh"),
        at("release-page --apply"),
        at("release-diff --base"),
        at("cargo test --package xtask"),
    );
    assert!(
        stamp < version && version < cut && cut < check && check < validate,
        "order: stamp, version, cut, allowlist, validate"
    );
    // The allowlist check is its own step, so a refusal fails the job there and names the paths.
    let step = &code[code[..check].rfind("- name:").unwrap()..check];
    assert!(
        step.contains("Refuse a diff outside the allowlist"),
        "{step}"
    );
    assert!(
        !step.contains("continue-on-error"),
        "the refusal must fail the job"
    );
    assert!(
        !code.contains("continue-on-error"),
        "no step may swallow a failure"
    );
}

/// A dispatch input is attacker-shaped text to a shell. The workflow takes none today; if one is
/// added it must be validated first and reach a script only through `env:` (the ruling on #4908).
#[test]
fn an_expression_reaches_a_script_only_through_env_and_an_input_is_validated_first() {
    let code = code();
    for (i, line) in code.lines().enumerate() {
        if !line.contains("${{") {
            continue;
        }
        let trimmed = line.trim_start();
        let is_env_assignment = trimmed.split_once(": ").is_some_and(|(name, value)| {
            name.chars().all(|c| c.is_ascii_uppercase() || c == '_')
                && value.starts_with("${{")
                && value.ends_with("}}")
        });
        assert!(
            is_env_assignment,
            "line {}: `${{{{ }}}}` may appear only as an `env:` value, never inside a script: {line}",
            i + 1
        );
    }
    assert!(
        !code.contains("github.event.inputs"),
        "read an input as `inputs.NAME` in an env value"
    );
    if code.contains("\n      ") && code.contains("inputs:") {
        assert!(
            code.contains("^[0-9]+\\.[0-9]+\\.[0-9]+$"),
            "a workflow that takes an input must validate it against a strict semver pattern first"
        );
    }
}
