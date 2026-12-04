//! The CI gate registry (#4827, CI/CD S0.2; D8 of `design/tracks/ci-cd-redesign.md`).
//!
//! `.github/gates.toml` maps every job of every workflow to one gate, and every gate to an owner
//! who acts on its failure. [`check`] fails on a job that is in no gate, a job that is in two, a
//! gate that names a workflow or a job that does not exist, a gate with no owner, a cadence or an
//! alert sink it does not know, and a `blocking` gate other than the one required check. It reports;
//! it never rewrites the registry.
//!
//! The pure part is [`problems`], over the registry and the jobs each workflow declares, so a
//! test can feed it an unmapped job. [`check`] reads the repository and calls it.
//!
//! The alert sink that edits the one "CI health" issue is [`crate::ci_health`].

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::Deserialize;

/// The registry's path, relative to the repository root.
pub const REGISTRY: &str = ".github/gates.toml";

/// The one gate that is a required status check (D8: "only `ci-green` is required").
pub const REQUIRED_GATE: &str = "ci-green";

/// How often a gate normally runs, as the longest gap that is not a sign something is wrong.
const CADENCES: [&str; 4] = ["per-merge", "daily", "weekly", "on-dispatch"];

/// Where a gate's failure is seen: the pull request's own status, or the one tracking issue.
const ALERT_SINKS: [&str; 2] = ["pull-request", "ci-health"];

/// One gate of `gates.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gate {
    /// The GitHub login that acts on the gate's failure.
    pub owner: String,
    pub cadence: String,
    pub blocking: bool,
    pub alerts: String,
    /// The workflow file the jobs are in, relative to the repository root.
    pub workflow: String,
    pub jobs: Vec<String>,
    /// A gate that a job of its own workflow reports to the CI health issue (S1.2, #4946), so a
    /// failed run of that workflow is not this gate's failure: the run reporter
    /// (`scripts/ci/run-report.py`) ignores it when it looks for a workflow's one periodic gate.
    #[serde(default)]
    pub self_reported: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    gate: BTreeMap<String, Gate>,
}

/// The gates of a registry's text, by id.
pub fn parse(text: &str) -> Result<BTreeMap<String, Gate>, String> {
    toml::from_str::<Registry>(text)
        .map(|r| r.gate)
        .map_err(|e| format!("{REGISTRY} does not parse: {e}"))
}

/// The gates of the repository at `root`.
pub fn load(root: &Path) -> Result<BTreeMap<String, Gate>, String> {
    let text = fs::read_to_string(root.join(REGISTRY))
        .map_err(|e| format!("cannot read {REGISTRY}: {e}"))?;
    parse(&text)
}

/// The job ids a workflow file declares: the two-space-indented keys under its top-level `jobs:`.
/// A line-based read, as the `ci-green` job's own check of `ci.yml` is, so no YAML parser is
/// needed for a file whose shape every workflow here shares.
pub fn workflow_jobs(text: &str) -> Vec<String> {
    let mut jobs = Vec::new();
    let mut in_jobs = false;
    for line in text.lines() {
        if !in_jobs {
            in_jobs = line.trim_end() == "jobs:";
            continue;
        }
        // A new top-level key ends the block; comments and blank lines do not.
        if line
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace() && c != '#')
        {
            break;
        }
        // A job id is indented two spaces; a deeper line is one of its keys.
        let Some(rest) = line.strip_prefix("  ").filter(|r| !r.starts_with(' ')) else {
            continue;
        };
        // `name:` or `name:   # why`.
        let key = rest.split(" #").next().unwrap_or(rest).trim_end();
        if let Some(name) = key.strip_suffix(':')
            && !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            jobs.push(name.to_string());
        }
    }
    jobs
}

/// The workflows of `root` (`.github/workflows/*.yml` and `*.yaml`), each as its repository-relative path and
/// the jobs it declares.
pub fn workflows(root: &Path) -> Result<BTreeMap<String, Vec<String>>, String> {
    let dir = root.join(".github/workflows");
    let entries = fs::read_dir(&dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut out = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        // GitHub runs `.yaml` workflows as well as `.yml`.
        if !matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("yml" | "yaml")
        ) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        out.insert(format!(".github/workflows/{name}"), workflow_jobs(&text));
    }
    Ok(out)
}

/// What is wrong with `gates`, given the jobs each workflow declares. Empty when it is sound.
pub fn problems(
    gates: &BTreeMap<String, Gate>,
    workflows: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let mut out = Vec::new();
    // (workflow, job) → the gates that claim it.
    let mut claimed: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for (id, gate) in gates {
        out.extend(gate_problems(id, gate, workflows));
        for job in &gate.jobs {
            claimed
                .entry((gate.workflow.as_str(), job.as_str()))
                .or_default()
                .push(id);
        }
    }
    for ((workflow, job), owners) in &claimed {
        if owners.len() > 1 {
            out.push(format!(
                "{workflow}: job `{job}` is in {} gates ({}); a job belongs to exactly one",
                owners.len(),
                owners.join(", ")
            ));
        }
    }
    for (workflow, jobs) in workflows {
        for job in jobs {
            if !claimed.contains_key(&(workflow.as_str(), job.as_str())) {
                out.push(format!(
                    "{workflow}: job `{job}` is in no gate. Add it to a gate in {REGISTRY} (or make a new gate for it, with an owner)"
                ));
            }
        }
    }
    out
}

/// The problems with one gate on its own: its fields, and that the workflow and jobs it names exist.
fn gate_problems(id: &str, gate: &Gate, workflows: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    if gate.owner.trim().is_empty() {
        out.push(format!("gate `{id}` has no owner"));
    }
    if !CADENCES.contains(&gate.cadence.as_str()) {
        out.push(format!(
            "gate `{id}`: cadence `{}` is not one of {}",
            gate.cadence,
            CADENCES.join(", ")
        ));
    }
    if !ALERT_SINKS.contains(&gate.alerts.as_str()) {
        out.push(format!(
            "gate `{id}`: alerts `{}` is not one of {}",
            gate.alerts,
            ALERT_SINKS.join(", ")
        ));
    }
    // The required check reports as the pull request's own status; nothing else may be required.
    if gate.blocking != (id == REQUIRED_GATE) {
        out.push(if gate.blocking {
            format!("gate `{id}` is blocking, but only `{REQUIRED_GATE}` is a required check")
        } else {
            format!("gate `{REQUIRED_GATE}` is the required check and must be blocking")
        });
    }
    if (gate.alerts == "pull-request") != (id == REQUIRED_GATE) {
        out.push(format!(
            "gate `{id}`: only `{REQUIRED_GATE}` alerts on the pull request; the rest alert on `ci-health`"
        ));
    }
    if gate.jobs.is_empty() {
        out.push(format!("gate `{id}` lists no jobs"));
    }
    let listed: BTreeSet<&String> = gate.jobs.iter().collect();
    if listed.len() != gate.jobs.len() {
        out.push(format!("gate `{id}` lists a job twice"));
    }
    match workflows.get(&gate.workflow) {
        None => out.push(format!(
            "gate `{id}` names workflow `{}`, which does not exist",
            gate.workflow
        )),
        Some(declared) => {
            for job in &gate.jobs {
                if !declared.contains(job) {
                    out.push(format!(
                        "gate `{id}` names job `{job}`, which {} does not declare",
                        gate.workflow
                    ));
                }
            }
        }
    }
    out
}

/// What is wrong with the repository at `root`: the registry, against its workflows.
pub fn check(root: &Path) -> Vec<String> {
    let gates = match load(root) {
        Ok(g) => g,
        Err(e) => return vec![e],
    };
    match workflows(root) {
        Ok(w) => problems(&gates, &w),
        Err(e) => vec![e],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(owner: &str, workflow: &str, jobs: &[&str]) -> Gate {
        Gate {
            owner: owner.into(),
            cadence: "daily".into(),
            blocking: false,
            alerts: "ci-health".into(),
            workflow: workflow.into(),
            jobs: jobs.iter().map(|j| (*j).to_string()).collect(),
            self_reported: false,
        }
    }

    fn required(workflow: &str, jobs: &[&str]) -> Gate {
        Gate {
            blocking: true,
            alerts: "pull-request".into(),
            cadence: "per-merge".into(),
            ..gate("me", workflow, jobs)
        }
    }

    fn wf(entries: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        entries
            .iter()
            .map(|(w, js)| {
                (
                    (*w).to_string(),
                    js.iter().map(|j| (*j).to_string()).collect(),
                )
            })
            .collect()
    }

    fn sound() -> (BTreeMap<String, Gate>, BTreeMap<String, Vec<String>>) {
        let gates = BTreeMap::from([
            (
                "ci-green".to_string(),
                required("a.yml", &["build", "ci-green"]),
            ),
            ("fuzz".to_string(), gate("me", "b.yml", &["fuzz"])),
        ]);
        (
            gates,
            wf(&[("a.yml", &["build", "ci-green"]), ("b.yml", &["fuzz"])]),
        )
    }

    #[test]
    fn a_sound_registry_has_no_problems() {
        let (g, w) = sound();
        assert_eq!(problems(&g, &w), Vec::<String>::new());
    }

    #[test]
    fn a_job_in_no_gate_is_reported() {
        let (g, mut w) = sound();
        w.get_mut("b.yml").unwrap().push("new-job".into());
        let p = problems(&g, &w);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].contains("b.yml") && p[0].contains("`new-job` is in no gate"),
            "{p:?}"
        );
    }

    #[test]
    fn a_job_in_two_gates_is_reported() {
        let (mut g, w) = sound();
        g.insert("other".into(), gate("me", "b.yml", &["fuzz"]));
        let p = problems(&g, &w);
        assert!(
            p.iter().any(|m| m.contains("`fuzz` is in 2 gates")),
            "{p:?}"
        );
    }

    #[test]
    fn a_gate_naming_a_missing_workflow_or_job_is_reported() {
        let (mut g, w) = sound();
        g.insert("ghost".into(), gate("me", "gone.yml", &["x"]));
        g.get_mut("fuzz").unwrap().jobs.push("renamed".into());
        let p = problems(&g, &w);
        assert!(
            p.iter()
                .any(|m| m.contains("workflow `gone.yml`, which does not exist")),
            "{p:?}"
        );
        assert!(
            p.iter()
                .any(|m| m.contains("job `renamed`, which b.yml does not declare")),
            "{p:?}"
        );
    }

    #[test]
    fn a_gate_with_no_owner_is_reported() {
        let (mut g, w) = sound();
        g.get_mut("fuzz").unwrap().owner = "  ".into();
        let p = problems(&g, &w);
        assert!(
            p.iter().any(|m| m.contains("gate `fuzz` has no owner")),
            "{p:?}"
        );
    }

    #[test]
    fn only_the_required_gate_may_block_or_alert_on_the_pull_request() {
        let (mut g, w) = sound();
        g.get_mut("fuzz").unwrap().blocking = true;
        let p = problems(&g, &w);
        assert!(
            p.iter()
                .any(|m| m.contains("only `ci-green` is a required check")),
            "{p:?}"
        );
        let (mut g, w) = sound();
        g.get_mut("ci-green").unwrap().blocking = false;
        let p = problems(&g, &w);
        assert!(p.iter().any(|m| m.contains("must be blocking")), "{p:?}");
        let (mut g, w) = sound();
        g.get_mut("fuzz").unwrap().alerts = "pull-request".into();
        let p = problems(&g, &w);
        assert!(
            p.iter()
                .any(|m| m.contains("only `ci-green` alerts on the pull request")),
            "{p:?}"
        );
    }

    #[test]
    fn an_unknown_cadence_or_sink_is_reported() {
        let (mut g, w) = sound();
        g.get_mut("fuzz").unwrap().cadence = "hourly".into();
        g.get_mut("fuzz").unwrap().alerts = "slack".into();
        let p = problems(&g, &w);
        assert!(p.iter().any(|m| m.contains("cadence `hourly`")), "{p:?}");
        assert!(p.iter().any(|m| m.contains("alerts `slack`")), "{p:?}");
    }

    #[test]
    fn jobs_are_read_from_the_jobs_block_only() {
        let text = "name: x\non:\n  push:\n    branches: [main]\njobs:\n  # a comment\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n\n  test-os:   # why\n    needs: build\n  ci-green:\n    if: always()\nenv:\n  other: 1\n";
        assert_eq!(workflow_jobs(text), ["build", "test-os", "ci-green"]);
    }

    #[test]
    fn a_registry_with_an_unknown_field_does_not_parse() {
        let text = "[gate.x]\nowner = \"a\"\ncadence = \"daily\"\nblocking = false\nalerts = \"ci-health\"\nworkflow = \"w\"\njobs = []\nextra = 1\n";
        assert!(parse(text).is_err());
    }
}
