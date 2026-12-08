//! #5210: `bynk lock forget-split`, the remedy for the two disagreements `bynk revert` refuses on a
//! split Worker (`split.rs`): the account is split between other versions than the ledger records,
//! or the history shows another stable than the ledger names. It removes that one Worker's `splits`
//! entry from `bynk.deploy.lock`, through bynk, so that the next `bynk revert` reads the split from
//! the account's history.
//!
//! It never writes to the account: the only thing it reads from Cloudflare is the Worker's
//! deployments, and the only thing it writes is the ledger. It refuses where forgetting is not the
//! remedy: a ledger that agrees with the account (a revert, or `bynk deploy --promote`, handles
//! that split, and the record carries the candidate's contracts a promotion needs), an account that
//! is not split (an ordinary revert removes a stale record), and a history that cannot place the
//! stable (forgetting would leave a revert refusing, and no bynk command settles that case).

use super::*;
use serde::Serialize;

/// What the command's token needs: it reads the Worker's deployments and nothing else.
const TOKEN_NEEDS: &str =
    "an API token with \"Workers Scripts: Read\" (the command only reads the Worker's deployments)";

/// What `bynk lock forget-split` is asked for.
#[derive(Debug, Clone, Default)]
pub struct ForgetSplitOptions {
    pub environment: String,
    /// The one context (dotted name) or Worker directory, as `bynk revert` names a Worker.
    pub context: Option<String>,
    /// `context` was given as `--worker NAME`.
    pub by_worker: bool,
    pub dry_run: bool,
    pub json: bool,
    pub yes: bool,
}

/// The command that forgets `worker`'s split in `environment`, as the refusals name it.
pub(crate) fn command(worker: &str, environment: &str) -> String {
    let env = if environment == "default" {
        String::new()
    } else {
        format!(" --env {environment}")
    };
    format!("bynk lock forget-split --worker {worker}{env}")
}

/// A version and the share of the traffic the account gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Share {
    pub(crate) version: String,
    pub(crate) percentage: u32,
}

/// The split the ledger records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Recorded {
    pub(crate) stable: String,
    pub(crate) candidate: String,
    pub(crate) percentage: u8,
}

/// What a following `bynk revert` would do once the record is gone: put `deploy` back at 100%.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RevertWould {
    pub(crate) deploy: String,
    pub(crate) over: String,
}

/// The plan: what the ledger records, what the account shows, and what a revert would then do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Plan {
    pub(crate) environment: String,
    pub(crate) worker: String,
    pub(crate) ledger: Recorded,
    /// The account's newest deployment.
    pub(crate) account: Vec<Share>,
    /// The version that served alone before the split, from the history.
    pub(crate) history_stable: String,
    pub(crate) revert_would: RevertWould,
    pub(crate) dry_run: bool,
}

impl Plan {
    fn render(&self) -> String {
        let account = self
            .account
            .iter()
            .map(|s| format!("`{}` {}%", s.version, s.percentage))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "bynk lock forget-split: Worker `{worker}`, environment `{env}`\n\
             \x20 the ledger records: stable `{ls}`, candidate `{lc}`, {lp}%\n\
             \x20 the account has:    {account}\n\
             \x20 the history says:   `{hs}` served alone before the split\n\
             \x20 forgetting removes the record, with the candidate's recorded contracts, expects and build; a following `bynk revert --worker {worker}` would then deploy `{deploy}` at 100% over `{over}`\n\
             \x20 nothing changes on Cloudflare\n",
            worker = self.worker,
            env = self.environment,
            ls = self.ledger.stable,
            lc = self.ledger.candidate,
            lp = self.ledger.percentage,
            hs = self.history_stable,
            deploy = self.revert_would.deploy,
            over = self.revert_would.over,
        )
    }
}

/// Whether forgetting `record` is the remedy for what `deployments` (newest first) show, and if
/// so the plan; else why not. Pure: nothing here reads the account or the file.
pub(crate) fn assess(
    record: &SplitRecord,
    deployments: &[Deployment],
    worker: &str,
    environment: &str,
    dry_run: bool,
) -> Result<Plan, String> {
    // `revert`'s own view with the record: an `Err` is the disagreement it refuses.
    match split::locate_split(deployments, Some(record), worker, environment) {
        Ok(Some(found)) => {
            return Err(format!(
                "the ledger and the account agree about `{worker}`'s split (`{}` serving, `{}` the candidate): there is nothing to forget. `bynk revert --worker {worker}` takes it back to its stable, and `bynk deploy --promote` finishes it; forgetting the record would drop the contracts it holds for the candidate",
                found.stable, found.candidate
            ));
        }
        Ok(None) => {
            return Err(format!(
                "the account serves one version for `{worker}`, so the ledger's split record is stale and not a disagreement about a split: an ordinary `bynk revert --worker {worker}` removes it"
            ));
        }
        Err(_) => {}
    }
    // The history's own view, with no record: what a revert would do after the record is gone.
    let found = match split::locate_split(deployments, None, worker, environment) {
        Ok(Some(found)) => found,
        // `Ok(None)` cannot follow the `Err` above (the newest deployment is a split), but a
        // refusal is the safe answer if it ever did.
        Ok(None) => return Err(format!("`{worker}` is not split on the account")),
        Err(why) => {
            return Err(format!(
                "the history cannot place `{worker}`'s stable ({why}); forgetting the record would leave `bynk revert` refusing. `bynk deploy --promote` finishes the split, or put the stable back with `wrangler versions deploy`"
            ));
        }
    };
    let account = deployments
        .first()
        .map(|d| {
            d.versions
                .iter()
                .map(|(version, percentage)| Share {
                    version: version.clone(),
                    percentage: *percentage,
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Plan {
        environment: environment.to_string(),
        worker: worker.to_string(),
        ledger: Recorded {
            stable: record.stable.clone(),
            candidate: record.candidate.clone(),
            percentage: record.percentage,
        },
        account,
        history_stable: found.stable.clone(),
        revert_would: RevertWould {
            deploy: found.stable,
            over: found.candidate,
        },
        dry_run,
    })
}

/// `bynk lock forget-split`: read the ledger and the account, show the plan, and (unless
/// `--dry-run`) remove the Worker's `splits` entry once confirmed.
pub fn forget_split(root: &Path, opts: &ForgetSplitOptions) -> ExitCode {
    match run(root, opts) {
        Ok(code) => code,
        Err(message) => {
            emsg!("bynk: error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// What `run` has read: the ledger, where it lives, the Worker, and the plan.
pub(crate) struct Read {
    pub(crate) lock: DeployLock,
    pub(crate) lock_path: std::path::PathBuf,
    pub(crate) worker: String,
    pub(crate) plan: Plan,
}

/// Read the ledger and the Worker's deployments, and decide whether forgetting is the remedy.
/// Nothing is written, here or to the account.
pub(crate) fn read_plan(root: &Path, opts: &ForgetSplitOptions) -> Result<Read, String> {
    let environment = opts.environment.as_str();
    let lock_path = root.join(LOCK_FILE);
    let lock = read_lock(&lock_path)?;
    let Some(name) = opts.context.as_deref() else {
        return Err("name the Worker with `--worker NAME` or `--context NAME`".to_string());
    };
    let select = RevertOptions {
        environment: environment.to_string(),
        by_worker: opts.by_worker,
        ..RevertOptions::default()
    };
    let worker = select_worker(&lock, &lock.deployed_workers(environment), name, &select)?;
    let Some(record) = lock.splits(environment).get(&worker).cloned() else {
        return Err(format!(
            "the ledger records no split for `{worker}` in environment `{environment}`: there is nothing to forget"
        ));
    };
    let rest = match crate::cloudflare::rest::for_purpose("forget-split", TOKEN_NEEDS) {
        Ok(rest) => rest,
        Err(CloudflareError::Credentials(missing)) => {
            let message = format!("{missing}; the token needs \"Workers Scripts: Read\"");
            if opts.json
                && let Some(unset) = crate::cloudflare::rest::missing_credentials()
            {
                println!("{}", unset.error_document(&message));
            }
            return Err(message);
        }
        Err(other) => return Err(other.to_string()),
    };
    let script = deployed_worker_name(environment, &lock.script_of(environment, &worker));
    let deployments = rest_deployments(&rest, &script)
        .map_err(|e| format!("could not read the deployments of `{script}`: {e}"))?;
    let plan = assess(&record, &deployments, &worker, environment, opts.dry_run)?;
    Ok(Read {
        lock,
        lock_path,
        worker,
        plan,
    })
}

fn run(root: &Path, opts: &ForgetSplitOptions) -> Result<ExitCode, String> {
    let Read {
        mut lock,
        lock_path,
        worker,
        plan,
    } = read_plan(root, opts)?;
    if opts.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?
        );
    } else {
        print!("{}", plan.render());
    }
    if opts.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    if !confirm(opts.yes) {
        return Ok(ExitCode::FAILURE);
    }
    lock.remove_split(&opts.environment, &worker);
    write_lock(&lock_path, &lock)?;
    eprintln!("bynk: forgot the recorded split of `{worker}`; commit bynk.deploy.lock");
    Ok(ExitCode::SUCCESS)
}

fn confirm(yes: bool) -> bool {
    if yes {
        return true;
    }
    if !io::stdin().is_terminal() {
        emsg!(
            "bynk: error: refusing to change bynk.deploy.lock in a non-interactive session without --yes"
        );
        return false;
    }
    eprint!("Forget this split? [y/N] ");
    let _ = io::stderr().flush();
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(id: &str, trigger: &str, versions: &[(&str, u32)]) -> Deployment {
        Deployment {
            id: id.into(),
            created_on: "2026-01-01T00:00:00Z".into(),
            trigger: Some(trigger.into()),
            message: None,
            versions: versions.iter().map(|(v, p)| (v.to_string(), *p)).collect(),
        }
    }

    fn record(stable: &str, candidate: &str, percentage: u8) -> SplitRecord {
        SplitRecord {
            stable: stable.into(),
            candidate: candidate.into(),
            percentage,
            ..SplitRecord::default()
        }
    }

    /// `s` served alone, then the account split it 90/10 with `c`.
    fn split_history() -> Vec<Deployment> {
        vec![
            dep("d3", "deployment", &[("s", 90), ("c", 10)]),
            dep("d2", "upload", &[("s", 100)]),
            dep("d1", "upload", &[("old", 100)]),
        ]
    }

    fn assess_for(record: &SplitRecord, h: &[Deployment]) -> Result<Plan, String> {
        assess(record, h, "w", "default", false)
    }

    #[test]
    fn the_command_names_the_worker_and_a_non_default_environment() {
        assert_eq!(command("w", "default"), "bynk lock forget-split --worker w");
        assert_eq!(
            command("w", "staging"),
            "bynk lock forget-split --worker w --env staging"
        );
    }

    /// A ledger that names the other version as the stable is the disagreement it is for: the plan
    /// shows the ledger, the account and the history side by side, and what a revert would then do.
    #[test]
    fn a_ledger_that_names_the_wrong_stable_is_forgettable_and_the_plan_says_what_a_revert_does() {
        let plan = assess_for(&record("c", "s", 10), &split_history()).unwrap();
        assert_eq!(plan.ledger.stable, "c");
        assert_eq!(plan.history_stable, "s");
        assert_eq!(
            plan.account,
            vec![
                Share {
                    version: "s".into(),
                    percentage: 90
                },
                Share {
                    version: "c".into(),
                    percentage: 10
                }
            ]
        );
        assert_eq!(
            plan.revert_would,
            RevertWould {
                deploy: "s".into(),
                over: "c".into()
            }
        );
        let text = plan.render();
        assert!(
            text.contains("would then deploy `s` at 100% over `c`"),
            "{text}"
        );
        assert!(text.contains("nothing changes on Cloudflare"), "{text}");
    }

    /// An account split between other versions than the ledger's is forgettable too.
    #[test]
    fn a_ledger_split_of_other_versions_is_forgettable() {
        let plan = assess_for(&record("x", "y", 10), &split_history()).unwrap();
        assert_eq!(plan.revert_would.deploy, "s");
    }

    /// A ledger that agrees with the account has nothing to forget: a revert or a promotion handles
    /// it, and forgetting would drop the candidate's recorded contracts. A share that only lags is
    /// not a disagreement either.
    #[test]
    fn a_ledger_that_agrees_is_refused_naming_revert_and_promote() {
        for percentage in [10, 20] {
            let err = assess_for(&record("s", "c", percentage), &split_history()).unwrap_err();
            assert!(err.contains("agree"), "{err}");
            assert!(err.contains("`bynk revert --worker w`"), "{err}");
            assert!(err.contains("`bynk deploy --promote`"), "{err}");
        }
    }

    /// An account that serves one version leaves a stale record, which an ordinary revert removes.
    #[test]
    fn an_account_that_is_not_split_is_refused() {
        let h = [dep("d2", "upload", &[("s", 100)])];
        let err = assess_for(&record("s", "c", 10), &h).unwrap_err();
        assert!(
            err.contains("an ordinary `bynk revert --worker w` removes it"),
            "{err}"
        );
    }

    /// A history that cannot place the stable: forgetting would leave a revert refusing, so it is
    /// refused here, naming what settles it.
    #[test]
    fn a_history_that_cannot_place_the_stable_is_refused() {
        let h = [dep("d1", "deployment", &[("s", 90), ("c", 10)])];
        let err = assess_for(&record("x", "y", 10), &h).unwrap_err();
        assert!(err.contains("cannot place"), "{err}");
        assert!(err.contains("`bynk deploy --promote`"), "{err}");
        assert!(err.contains("wrangler versions deploy"), "{err}");
    }

    /// The plan is data for a CI run: the same facts, with the keys a script reads.
    #[test]
    fn the_plan_is_json_with_the_same_facts() {
        let plan = assess(
            &record("c", "s", 10),
            &split_history(),
            "w",
            "staging",
            true,
        )
        .unwrap();
        let json = serde_json::to_value(&plan).unwrap();
        assert_eq!(json["worker"], "w");
        assert_eq!(json["environment"], "staging");
        assert_eq!(json["ledger"]["stable"], "c");
        assert_eq!(json["history_stable"], "s");
        assert_eq!(json["revert_would"]["deploy"], "s");
        assert_eq!(json["revert_would"]["over"], "c");
        assert_eq!(json["account"][0]["version"], "s");
        assert_eq!(json["dry_run"], true);
    }

    /// Only the one Worker's entry in the one environment goes; everything else is as it was.
    #[test]
    fn forgetting_removes_only_that_workers_entry() {
        let mut lock = DeployLock::default();
        lock.record_split("default", "w", record("c", "s", 10));
        lock.record_split("default", "other", record("a", "b", 5));
        lock.record_split("staging", "w", record("e", "f", 7));
        assert!(lock.remove_split("default", "w"));
        assert!(lock.splits("default").get("w").is_none());
        assert_eq!(
            lock.splits("default").get("other"),
            Some(&record("a", "b", 5))
        );
        assert_eq!(lock.splits("staging").get("w"), Some(&record("e", "f", 7)));
        assert!(
            !lock.remove_split("default", "w"),
            "a second forget finds nothing"
        );
    }
}
