//! Drift guard: #1676 — every workflow that runs the workspace suite runs it
//! with the same harness and the same profile, so the retry and isolation
//! policy is decided once, in `.config/nextest.toml`'s `ci` profile.
//!
//! The three gates drifted once already: the PR gate ran nextest under `--profile
//! ci` (one process per test, one retry) while the release ran `cargo test`
//! (threads in a shared process, no retry), so a release could fail a test the
//! PR gate passed for a harness reason alone. This guard turns the next such
//! drift into a failing test rather than a comment that quietly became false.

use std::path::PathBuf;

/// The command every suite-running gate invokes.
const SUITE_COMMAND: &str = "cargo nextest run --workspace --locked --profile ci";

/// The workflows that run the workspace suite: the PR gate, the release gate,
/// and the bootstrap's verify job.
const SUITE_WORKFLOWS: [&str; 3] = ["ci.yml", "release.yml", "release-bootstrap.yml"];

fn workflow(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../.github/workflows")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"))
}

/// The non-comment lines of a workflow, so prose that *mentions* a command
/// (as these workflows' comments do) is never mistaken for a step that runs it.
fn run_lines(yaml: &str) -> Vec<&str> {
    yaml.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .collect()
}

#[test]
fn every_suite_gate_runs_nextest_under_the_ci_profile() {
    for name in SUITE_WORKFLOWS {
        let yaml = workflow(name);
        assert!(
            run_lines(&yaml).iter().any(|l| l.ends_with(SUITE_COMMAND)),
            "{name} must run the workspace suite as `{SUITE_COMMAND}` — the one \
             harness and profile every gate shares (.config/nextest.toml). A \
             release that needs a different policy gets a named profile there, \
             not a different command here."
        );
    }
}

#[test]
fn no_suite_gate_runs_the_workspace_suite_under_cargo_test() {
    for name in SUITE_WORKFLOWS {
        let yaml = workflow(name);
        let offenders: Vec<&str> = run_lines(&yaml)
            .into_iter()
            .filter(|l| l.contains("cargo test --workspace"))
            .collect();
        assert!(
            offenders.is_empty(),
            "{name} runs the workspace suite under `cargo test` (threads in one \
             process, no retry) — use `{SUITE_COMMAND}` like the other gates: \
             {offenders:?}"
        );
    }
}

/// The `ci` profile's worst case for one hung test, in minutes: killed at
/// `period × terminate-after`, then retried once and hung again. Read from
/// `.config/nextest.toml`'s `slow-timeout` and `retries` lines.
fn hang_budget_minutes() -> u64 {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.config/nextest.toml");
    let toml = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"));
    let line = |key: &str| {
        run_lines(&toml)
            .into_iter()
            .find(|l| l.starts_with(key))
            .unwrap_or_else(|| panic!("`.config/nextest.toml` has no `{key}` line"))
            .to_string()
    };
    let number_after = |s: &str, key: &str| -> u64 {
        let rest = &s[s.find(key).unwrap_or_else(|| panic!("no `{key}` in `{s}`")) + key.len()..];
        rest.trim_start_matches(|c: char| !c.is_ascii_digit())
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or_else(|_| panic!("no number after `{key}` in `{s}`"))
    };
    let slow = line("slow-timeout");
    let period_secs = number_after(&slow, "period");
    let terminate_after = number_after(&slow, "terminate-after");
    let retries = number_after(&line("retries"), "count");
    (period_secs * terminate_after * (retries + 1)).div_ceil(60)
}

/// A workflow job that runs nextest under `--profile ci`, with the limits that
/// can cancel its run: the job's own `timeout-minutes` and the lowest one on a
/// step that runs the tests (`None` when it sets none).
#[derive(Debug, PartialEq)]
struct CiJob {
    name: String,
    job_limit: Option<u64>,
    run_step_limit: Option<u64>,
}

impl CiJob {
    /// The limit that cancels a hung run first: the lower of the two.
    fn effective_limit(&self) -> Option<u64> {
        match (self.job_limit, self.run_step_limit) {
            (Some(j), Some(s)) => Some(j.min(s)),
            (j, s) => j.or(s),
        }
    }
}

/// Each workflow job that runs nextest under `--profile ci`. Jobs are the
/// two-space keys under `jobs:`; a step is the job's when it falls before the
/// next such key, and starts at a six-space `- `. The job's own limit is the
/// four-space `timeout-minutes:` key. A step's, at eight spaces, limits that
/// step and not the job (`release.yml` gives its build and run steps their
/// own); it is recorded when the step runs the tests, that is, runs nextest
/// under the ci profile without `--no-run`, because that step's limit is the
/// one that cuts a hung test short.
fn ci_profile_jobs(yaml: &str) -> Vec<CiJob> {
    #[derive(Default)]
    struct Step {
        limit: Option<u64>,
        builds: bool,
        runs: bool,
    }
    fn end_step(step: &mut Step, job: &mut (CiJob, bool)) {
        let step = std::mem::take(step);
        job.1 |= step.runs || step.builds;
        if step.runs
            && let Some(m) = step.limit
        {
            job.0.run_step_limit = Some(job.0.run_step_limit.map_or(m, |c| c.min(m)));
        }
    }
    let mut out: Vec<(CiJob, bool)> = Vec::new();
    let mut step = Step::default();
    let mut in_jobs = false;
    for raw in yaml.lines() {
        if raw.trim_start().starts_with('#') {
            continue;
        }
        if raw == "jobs:" {
            in_jobs = true;
            continue;
        }
        if !in_jobs {
            continue;
        }
        let new_job = raw
            .strip_prefix("  ")
            .filter(|key| !key.starts_with(' '))
            .and_then(|key| key.strip_suffix(':'));
        if (new_job.is_some() || raw.starts_with("      - "))
            && let Some(job) = out.last_mut()
        {
            end_step(&mut step, job);
        }
        if let Some(name) = new_job {
            out.push((
                CiJob {
                    name: name.to_string(),
                    job_limit: None,
                    run_step_limit: None,
                },
                false,
            ));
        } else if let Some(job) = out.last_mut() {
            if let Some(m) = raw.strip_prefix("    timeout-minutes:") {
                job.0.job_limit = m.trim().parse().ok();
            }
            if let Some(m) = raw.strip_prefix("        timeout-minutes:") {
                step.limit = m.trim().parse().ok();
            }
            let line = raw.trim();
            if line.contains("cargo nextest run") && line.contains("--profile ci") {
                if line.contains("--no-run") {
                    step.builds = true;
                } else {
                    step.runs = true;
                }
            }
        }
    }
    if let Some(job) = out.last_mut() {
        end_step(&mut step, job);
    }
    out.into_iter()
        .filter(|(_, runs)| *runs)
        .map(|(job, _)| job)
        .collect()
}

/// Every job that runs the `ci` profile leaves room for its worst hang: a
/// hung test killed by `slow-timeout`, retried, and hung again, plus the
/// build and the rest of the suite. Without that room the job's own
/// `timeout-minutes` cancels the run first, with the hung test unnamed and
/// every later job skipped: the v0.330.4 release (#1929).
#[test]
fn every_ci_profile_job_outlasts_a_hung_test_and_its_retry() {
    /// The build and the rest of the suite, alongside the hang. A cold
    /// Windows leg takes about 10 minutes end to end.
    const HEADROOM_MINUTES: u64 = 15;
    let need = hang_budget_minutes() + HEADROOM_MINUTES;
    let mut seen = 0;
    for name in SUITE_WORKFLOWS {
        for job in ci_profile_jobs(&workflow(name)) {
            seen += 1;
            assert!(
                job.job_limit.is_some(),
                "{name} job `{}` runs the ci profile with no `timeout-minutes`",
                job.name
            );
            let minutes = job.effective_limit().unwrap_or(0);
            assert!(
                minutes >= need,
                "{name} job `{}` is cancelled after {minutes} minutes (the lower of the \
                 job's `timeout-minutes` and that of the step that runs the tests), but a \
                 hung test and its retry take {} minutes under `.config/nextest.toml`'s \
                 `slow-timeout` and `retries`, plus {HEADROOM_MINUTES} for the build and \
                 the rest of the suite: raise that limit to at least {need}, or tighten \
                 the profile",
                job.name,
                need - HEADROOM_MINUTES
            );
        }
    }
    assert!(
        seen >= SUITE_WORKFLOWS.len(),
        "found only {seen} ci-profile jobs"
    );
}

/// A step's own `timeout-minutes` is not the job's: `release.yml`'s test job
/// limits its build step and its run step separately, below the job's, and the
/// guard once read the last such line in the job as the job's limit. The step
/// that runs the tests is read too, because its limit is the one that cancels
/// a hung test: a build step's is not.
#[test]
fn a_steps_timeout_is_not_the_jobs() {
    let yaml = "\
jobs:
  build:
    timeout-minutes: 100
    steps:
      - name: Build the tests
        run: cargo nextest run --workspace --locked --profile ci --no-run
        timeout-minutes: 35
      - name: Run tests
        run: cargo nextest run --workspace --locked --profile ci
        timeout-minutes: 60
  lint:
    timeout-minutes: 5
    steps:
      - run: cargo clippy
  bare:
    steps:
      - run: cargo nextest run --workspace --locked --profile ci
        timeout-minutes: 60
";
    let job = |name: &str, job_limit, run_step_limit| CiJob {
        name: name.to_string(),
        job_limit,
        run_step_limit,
    };
    assert_eq!(
        ci_profile_jobs(yaml),
        vec![
            job("build", Some(100), Some(60)),
            job("bare", None, Some(60))
        ],
        "the job's own limit apart from the run step's, and none for a job that sets only a step's"
    );
}

/// The run step's limit can be the one that cuts a hung test short, so a job
/// whose run step is limited below the budget is caught even when the job's
/// own limit is generous (the bot's finding on #4813).
#[test]
fn a_run_step_limited_below_the_hang_budget_is_caught() {
    let yaml = "\
jobs:
  build:
    timeout-minutes: 100
    steps:
      - name: Run tests
        run: cargo nextest run --workspace --locked --profile ci
        timeout-minutes: 10
";
    let jobs = ci_profile_jobs(yaml);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].job_limit, Some(100));
    assert_eq!(
        jobs[0].effective_limit(),
        Some(10),
        "the run step's 10 minutes, not the job's 100, is what cancels a hung test"
    );
}

/// C4c (#2940): the PR gate runs the Linux suite as two parallel jobs, one per
/// profile, and every other OS (and the release gates) the whole suite. If a
/// profile's job went missing, its tests would run nowhere.
#[test]
fn the_pr_gate_runs_the_linux_tiers_as_parallel_jobs() {
    let yaml = workflow("ci.yml");
    let lines = run_lines(&yaml);
    for profile in ["ci-lower", "ci-system"] {
        assert!(
            lines.iter().any(
                |l| l.contains("cargo nextest run --workspace --locked --profile")
                    && l.ends_with(profile)
            ),
            "ci.yml must run `--profile {profile}` (the Linux tier split, C4c)"
        );
    }
    let jobs = ci_profile_jobs(&yaml);
    for job in ["test", "test-system"] {
        assert!(
            jobs.iter().any(|j| j.name == job),
            "ci.yml job `{job}` must run nextest under a `ci` profile"
        );
    }
    // The system job must not wait for the unit job (a `needs:` edge would
    // serialise them and slow the green path); it watches it instead.
    assert!(
        lines
            .iter()
            .any(|l| l.contains("scripts/ci/run-unless-sibling-fails.sh")),
        "test-system must run under the sibling watcher"
    );
}
