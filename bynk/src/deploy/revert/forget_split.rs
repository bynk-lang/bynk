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
    /// Always `true`: a refusal is a [`refusal_document`] with `ok: false`, not a plan.
    pub(crate) ok: bool,
    pub(crate) environment: String,
    pub(crate) worker: String,
    /// Why the record is forgotten: `disagreement` (the account is split, and the ledger names
    /// another pair or another stable), `promoted_outside_bynk` (the account serves the recorded
    /// candidate alone), `rolled_back_outside_bynk` (it serves the recorded stable alone) or
    /// `not_split` (it serves another version alone).
    pub(crate) case: &'static str,
    pub(crate) ledger: Recorded,
    /// The account's newest deployment.
    pub(crate) account: Vec<Share>,
    /// The version that served alone before the split, from the history; absent when the account
    /// is no longer split.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) history_stable: Option<String>,
    /// What a following revert deploys; absent when the account is no longer split, where a
    /// revert is an ordinary one (to the previous deployment).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) revert_would: Option<RevertWould>,
    /// What forgetting means here, in words.
    pub(crate) note: String,
    pub(crate) dry_run: bool,
}

/// What `--format json` writes for a refusal or a failed read: the same document shape as a plan,
/// with `ok: false` and the reason (`revert`'s plan says `ok` the same way).
pub(crate) fn refusal_document(
    environment: &str,
    worker: &str,
    dry_run: bool,
    message: &str,
) -> serde_json::Value {
    serde_json::json!({
        "ok": false,
        "environment": environment,
        "worker": worker,
        "dry_run": dry_run,
        "refusal": message,
    })
}

impl Plan {
    fn render(&self) -> String {
        let account = self
            .account
            .iter()
            .map(|s| format!("`{}` {}%", s.version, s.percentage))
            .collect::<Vec<_>>()
            .join(", ");
        let mut out = format!(
            "bynk lock forget-split: Worker `{worker}`, environment `{env}`\n\
             \x20 the ledger records: stable `{ls}`, candidate `{lc}`, {lp}%\n\
             \x20 the account has:    {account}\n",
            worker = self.worker,
            env = self.environment,
            ls = self.ledger.stable,
            lc = self.ledger.candidate,
            lp = self.ledger.percentage,
        );
        if let Some(stable) = &self.history_stable {
            out.push_str(&format!(
                "  the history says:   `{stable}` served alone before the split\n"
            ));
        }
        out.push_str(&format!(
            "  {}\n  nothing changes on Cloudflare\n",
            self.note
        ));
        out
    }
}

/// The account's newest deployment, as shares.
fn shares(deployments: &[Deployment]) -> Vec<Share> {
    deployments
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
        .unwrap_or_default()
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
    let recorded = Recorded {
        stable: record.stable.clone(),
        candidate: record.candidate.clone(),
        percentage: record.percentage,
    };
    let plan = |case, history: Option<split::SplitFound>, note: String| Plan {
        ok: true,
        environment: environment.to_string(),
        worker: worker.to_string(),
        case,
        ledger: recorded.clone(),
        account: shares(deployments),
        history_stable: history.as_ref().map(|f| f.stable.clone()),
        revert_would: history.map(|f| RevertWould {
            deploy: f.stable,
            over: f.candidate,
        }),
        note,
        dry_run,
    };
    // `revert`'s own view with the record: an `Err` is the disagreement it refuses.
    match split::locate_split(deployments, Some(record), worker, environment) {
        Ok(Some(found)) => {
            return Err(format!(
                "the ledger and the account agree about `{worker}`'s split (`{}` serving, `{}` the candidate): there is nothing to forget. `bynk revert --worker {worker}` takes it back to its stable, and `bynk deploy --promote` finishes it; forgetting the record would drop the contracts it holds for the candidate",
                found.stable, found.candidate
            ));
        }
        // The account serves one version while the ledger still records a split: it was ended
        // outside bynk. An ordinary `bynk revert` would roll the code back to the previous
        // deployment just to clear the record, so forgetting it is the way to clear it.
        Ok(None) => {
            let alone = deployments.first().and_then(|d| d.sole_version());
            let (case, what) = match alone {
                Some(v) if v == record.candidate => (
                    "promoted_outside_bynk",
                    format!(
                        "the account serves the recorded candidate `{v}` alone: the split was promoted outside bynk. Forgetting drops the candidate's recorded contracts, expects and build, which `bynk deploy --promote` would have moved into the Worker's record; that record still describes the stable `{}`, and the next `bynk deploy` records the build it pushes",
                        record.stable
                    ),
                ),
                Some(v) if v == record.stable => (
                    "rolled_back_outside_bynk",
                    format!(
                        "the account serves the recorded stable `{v}` alone: the split was put back outside bynk. Forgetting drops only the stale record; the Worker's own record already describes the stable"
                    ),
                ),
                Some(v) => (
                    "not_split",
                    format!(
                        "the account serves `{v}` alone, which the recorded split does not name, so the record is stale. Forgetting drops it"
                    ),
                ),
                None => (
                    "not_split",
                    "the account serves no single version, so the record is stale. Forgetting drops it"
                        .to_string(),
                ),
            };
            let note = format!(
                "{what}. Forgetting changes no code; a `bynk revert --worker {worker}` with the record in place would roll the code back to the previous deployment just to clear it"
            );
            return Ok(plan(case, None, note));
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
    let note = format!(
        "forgetting removes the record, with the candidate's recorded contracts, expects and build; a following `bynk revert --worker {worker}` would then deploy `{}` at 100% over `{}`",
        found.stable, found.candidate
    );
    Ok(plan("disagreement", Some(found), note))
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

/// Why nothing was planned: the reason, and whether it is the missing credentials (which
/// `--format json` writes as the same structured error as `bynk revert`'s, not as a refusal).
pub(crate) struct Failure {
    pub(crate) message: String,
    credentials: bool,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure {
            message,
            credentials: false,
        }
    }
}

/// Read the ledger and the Worker's deployments, and decide whether forgetting is the remedy.
/// Nothing is written, here or to the account.
pub(crate) fn read_plan(root: &Path, opts: &ForgetSplitOptions) -> Result<Read, Failure> {
    let environment = opts.environment.as_str();
    let lock_path = root.join(LOCK_FILE);
    let lock = read_lock(&lock_path)?;
    let Some(name) = opts.context.as_deref() else {
        return Err("name the Worker with `--worker NAME` or `--context NAME`"
            .to_string()
            .into());
    };
    let select = RevertOptions {
        environment: environment.to_string(),
        by_worker: opts.by_worker,
        ..RevertOptions::default()
    };
    let worker = select_worker(&lock, &lock.deployed_workers(environment), name, &select)?;
    // As `revert::plan` does, before the account is read: a Worker of a move under way is not
    // changed from here either (the ledger holds its move's record).
    if let Some(finding) = move_open_finding(&lock, environment, &worker) {
        return Err(format!("`{worker}` is left alone: {}", finding.detail).into());
    }
    let Some(record) = lock.splits(environment).get(&worker).cloned() else {
        return Err(format!(
            "the ledger records no split for `{worker}` in environment `{environment}`: there is nothing to forget"
        )
        .into());
    };
    let rest = match crate::cloudflare::rest::for_purpose("forget-split", TOKEN_NEEDS) {
        Ok(rest) => rest,
        Err(CloudflareError::Credentials(missing)) => {
            return Err(Failure {
                message: format!("{missing}; the token needs \"Workers Scripts: Read\""),
                credentials: true,
            });
        }
        Err(other) => return Err(other.to_string().into()),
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
    let read = match read_plan(root, opts) {
        Ok(read) => read,
        Err(failure) => {
            // #3797's rule: a client that asked for JSON gets the failure as data, beside the
            // stderr line (the missing credentials as `revert` writes them, anything else as a
            // refusal document with `ok: false`).
            if opts.json {
                if failure.credentials {
                    if let Some(unset) = crate::cloudflare::rest::missing_credentials() {
                        println!("{}", unset.error_document(&failure.message));
                    }
                } else {
                    let worker = opts.context.as_deref().unwrap_or_default();
                    println!(
                        "{}",
                        refusal_document(&opts.environment, worker, opts.dry_run, &failure.message)
                    );
                }
            }
            return Err(failure.message);
        }
    };
    let Read {
        mut lock,
        lock_path,
        worker,
        plan,
    } = read;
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
        assert_eq!(plan.history_stable.as_deref(), Some("s"));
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
            Some(RevertWould {
                deploy: "s".into(),
                over: "c".into()
            })
        );
        assert_eq!(plan.case, "disagreement");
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
        assert_eq!(plan.revert_would.unwrap().deploy, "s");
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

    /// The account serves one version while the ledger still records a split: it was ended outside
    /// bynk. Forgetting is allowed (an ordinary revert would roll the code back to clear the
    /// record), and the plan says which way it ended.
    #[test]
    fn a_split_promoted_outside_bynk_is_forgettable_and_says_so() {
        // `wrangler versions deploy c@100%`: the recorded candidate alone.
        let h = [
            dep("d4", "deployment", &[("c", 100)]),
            dep("d3", "deployment", &[("s", 90), ("c", 10)]),
            dep("d2", "upload", &[("s", 100)]),
        ];
        let plan = assess_for(&record("s", "c", 10), &h).unwrap();
        assert_eq!(plan.case, "promoted_outside_bynk");
        assert_eq!(plan.history_stable, None);
        assert_eq!(plan.revert_would, None);
        let text = plan.render();
        assert!(text.contains("promoted outside bynk"), "{text}");
        assert!(text.contains("`c`"), "{text}");
        assert!(
            text.contains("would roll the code back"),
            "an ordinary revert is not the remedy: {text}"
        );
        assert!(
            text.contains("`bynk deploy`"),
            "what re-records the contracts: {text}"
        );
        assert!(
            plan.note.contains("contracts"),
            "the dropped contracts are named: {}",
            plan.note
        );
    }

    /// The account serves the recorded stable alone: the split was put back outside bynk.
    #[test]
    fn a_split_rolled_back_outside_bynk_is_forgettable_and_says_so() {
        let h = [
            dep("d4", "deployment", &[("s", 100)]),
            dep("d3", "deployment", &[("s", 90), ("c", 10)]),
            dep("d2", "upload", &[("s", 100)]),
        ];
        let plan = assess_for(&record("s", "c", 10), &h).unwrap();
        assert_eq!(plan.case, "rolled_back_outside_bynk");
        assert!(plan.render().contains("put back outside bynk"));
        assert_eq!(plan.revert_would, None);
    }

    /// Some other version serving alone is still a stale record, and still forgettable.
    #[test]
    fn a_split_the_account_has_moved_past_to_another_version_is_forgettable() {
        let h = [dep("d4", "deployment", &[("z", 100)])];
        let plan = assess_for(&record("s", "c", 10), &h).unwrap();
        assert_eq!(plan.case, "not_split");
        assert_eq!(plan.account.len(), 1);
    }

    /// A Worker of an agent move under way is left alone, as `revert::plan` leaves it, before the
    /// account is read (no credentials are needed to be told so).
    #[test]
    fn a_worker_of_a_move_under_way_is_refused_before_the_account_is_read() {
        use crate::deploy::ledger::{AgentMoveEntry, AgentMoveRecord, MoveStep};
        let dir =
            std::env::temp_dir().join(format!("bynk-forget-split-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut lock = DeployLock::default();
        lock.record_deployed("default", "shop", Some(BTreeMap::new()));
        lock.record_split("default", "shop", record("s", "c", 10));
        lock.open_move(
            "default",
            AgentMoveRecord {
                move_id: "3f9c2a71".into(),
                step: MoveStep::Receiving,
                started: "2026-11-27T10:15:02Z".into(),
                bynk: "0.0.0".into(),
                done: Vec::new(),
                moves: vec![AgentMoveEntry {
                    context: "shop.orders".into(),
                    classes: vec!["Counter".into()],
                    from_worker: "shop".into(),
                    from_script: "shop".into(),
                    to_worker: "core".into(),
                    to_script: "core".into(),
                }],
                deployments: BTreeMap::new(),
                namespaces: BTreeMap::new(),
                committed: Vec::new(),
            },
        );
        write_lock(&dir.join(LOCK_FILE), &lock).unwrap();
        let opts = ForgetSplitOptions {
            environment: "default".into(),
            context: Some("shop".into()),
            by_worker: true,
            ..ForgetSplitOptions::default()
        };
        let failure = read_plan(&dir, &opts).err().expect("refused");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            failure.message.contains("agent move `3f9c2a71`"),
            "{}",
            failure.message
        );
        assert!(
            failure.message.contains("`shop` is left alone"),
            "{}",
            failure.message
        );
    }

    /// A refusal under `--format json` is a document with `ok: false` and the reason.
    #[test]
    fn a_refusal_document_says_ok_false_and_why() {
        let doc = refusal_document("staging", "w", true, "the ledger records no split");
        assert_eq!(doc["ok"], false);
        assert_eq!(doc["environment"], "staging");
        assert_eq!(doc["worker"], "w");
        assert_eq!(doc["dry_run"], true);
        assert_eq!(doc["refusal"], "the ledger records no split");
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
        assert_eq!(json["ok"], true);
        assert_eq!(json["case"], "disagreement");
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
