//! The CI gate registry (#4827): `.github/gates.toml` maps every workflow job to one gate, and every
//! gate has the maintainer as its owner. `cargo xtask gates --check` runs [`xtask::gates::check`] in
//! `cargo xtask ci` (so in the pre-push hook); this runs it in the suite CI runs, so a pull request
//! that adds a workflow job without a gate fails here with the job named.

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// A copy of the repository's registry and workflows in a temporary tree, for a test to break.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-gates-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let workflows = dir.join(".github/workflows");
    fs::create_dir_all(&workflows).expect("make the scratch tree");
    fs::copy(
        root().join(".github/gates.toml"),
        dir.join(".github/gates.toml"),
    )
    .expect("copy");
    for entry in fs::read_dir(root().join(".github/workflows")).expect("read workflows") {
        let path = entry.expect("entry").path();
        if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("yml" | "yaml")
        ) {
            fs::copy(&path, workflows.join(path.file_name().expect("name"))).expect("copy");
        }
    }
    dir
}

#[test]
fn the_registry_matches_the_workflows() {
    let problems = xtask::gates::check(&root());
    assert!(
        problems.is_empty(),
        "`.github/gates.toml` and the workflows disagree. Map each job to a gate (with an owner) in \
         the registry, in the same pull request that adds the job. Run `cargo xtask gates --check` \
         to check locally.\n  {}",
        problems.join("\n  ")
    );
}

/// The acceptance test of the slice: a job that is in no gate fails the check.
#[test]
fn a_job_in_no_gate_fails_the_check() {
    let dir = scratch("unmapped");
    assert_eq!(
        xtask::gates::check(&dir),
        Vec::<String>::new(),
        "the copy starts sound"
    );
    fs::write(
        dir.join(".github/workflows/new.yml"),
        "name: new\non: workflow_dispatch\njobs:\n  sneaky:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n",
    )
    .expect("add a workflow");
    let problems = xtask::gates::check(&dir);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains(".github/workflows/new.yml")
            && problems[0].contains("`sneaky` is in no gate"),
        "{problems:?}"
    );
    let _ = fs::remove_dir_all(dir);
}

/// GitHub runs `.yaml` workflows too: one with a job in no gate fails the check like a `.yml` one.
#[test]
fn a_yaml_workflow_is_checked_too() {
    let dir = scratch("yaml");
    fs::write(
        dir.join(".github/workflows/other.yaml"),
        "name: other\non: workflow_dispatch\njobs:\n  quiet:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n",
    )
    .expect("add a workflow");
    let problems = xtask::gates::check(&dir);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("other.yaml") && p.contains("`quiet` is in no gate")),
        "{problems:?}"
    );
    let _ = fs::remove_dir_all(dir);
}

/// A job added to a workflow that already has a gate is just as unmapped.
#[test]
fn a_new_job_in_a_mapped_workflow_fails_the_check() {
    let dir = scratch("new-job");
    let fuzz = dir.join(".github/workflows/fuzz.yml");
    let mut text = fs::read_to_string(&fuzz).expect("read fuzz.yml");
    text.push_str("\n  extra:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n");
    fs::write(&fuzz, text).expect("write fuzz.yml");
    let problems = xtask::gates::check(&dir);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("fuzz.yml") && p.contains("`extra` is in no gate")),
        "{problems:?}"
    );
    let _ = fs::remove_dir_all(dir);
}

/// A gate whose owner is removed, and a gate whose workflow is renamed away, fail too.
#[test]
fn a_gate_without_an_owner_or_a_workflow_fails_the_check() {
    let dir = scratch("owner");
    let registry = dir.join(".github/gates.toml");
    let text = fs::read_to_string(&registry).expect("read the registry");
    fs::write(
        &registry,
        text.replacen("owner = \"accuser\"", "owner = \"\"", 1),
    )
    .expect("write");
    assert!(
        xtask::gates::check(&dir)
            .iter()
            .any(|p| p.contains("has no owner"))
    );
    fs::write(&registry, text).expect("restore");
    fs::rename(
        dir.join(".github/workflows/fuzz.yml"),
        dir.join(".github/workflows/fuzz-renamed.yml"),
    )
    .expect("rename");
    let problems = xtask::gates::check(&dir);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("fuzz.yml") && p.contains("does not exist")),
        "{problems:?}"
    );
    let _ = fs::remove_dir_all(dir);
}

/// "Every gate has the maintainer as owner": the maintainer is the repository's default code owner.
#[test]
fn every_gate_is_owned_by_the_maintainer() {
    let owners = fs::read_to_string(root().join(".github/CODEOWNERS")).expect("read CODEOWNERS");
    let maintainer = owners
        .lines()
        .find_map(|l| l.strip_prefix("* @"))
        .map(str::trim)
        .expect("a default owner in CODEOWNERS");
    let gates = xtask::gates::load(&root()).expect("load the registry");
    assert!(!gates.is_empty());
    for (id, gate) in &gates {
        assert_eq!(
            gate.owner, maintainer,
            "gate `{id}` is not owned by the maintainer"
        );
    }
}

/// The alert sink's own workflow is a gate (so it is checked like the rest), and the required check
/// is the only blocking gate.
#[test]
fn the_sink_is_a_gate_and_only_ci_green_blocks() {
    let gates = xtask::gates::load(&root()).expect("load the registry");
    assert_eq!(
        gates["ci-health"].workflow,
        ".github/workflows/ci-health.yml"
    );
    let blocking: Vec<&String> = gates
        .iter()
        .filter(|(_, g)| g.blocking)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(blocking, [xtask::gates::REQUIRED_GATE]);
    assert!(Path::new(&root().join(".github/workflows/ci-health.yml")).exists());
}
