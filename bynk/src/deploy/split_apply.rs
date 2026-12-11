//! #5131 (gradual deployments, slice 4a): applying a split to one Worker, steps 3 to 5 of
//! `design/tracks/gradual-deployments.md` §5.2 with the reconciliation of §7.3, and the adjustment
//! and resume of §7.1 and §7.2. It reads and changes the account through the slice 2 seam
//! (`versions upload`, `versions deploy`, `deployments status`) and the ledger through
//! [`SplitLedger`], so every step boundary can be killed in a test and the run repeated.
//!
//! Slice 4b drives this for a whole project: provisioning and migrations (step 2), the order,
//! `bynk.split.partial`, the confirmation, and the secrets re-read before the upload.
//!
//! The rules, from §5 and §7:
//! - **The account is read first**, and the ledger's record is compared with it
//!   ([`reconcile`]): nothing is uploaded or routed on a state the ledger cannot account for.
//! - **The upload is recorded before it is routed** (`percentage = 0`: uploaded, not routed), so an
//!   interrupted run knows the candidate exists and resumes at the routing, never uploading again.
//! - **A `versions deploy` whose outcome is unknown is settled by reading the deployments**, never
//!   assumed: if the two versions are there at the right percentages it landed (its reply was
//!   lost), otherwise it did not.
//! - **The routing is confirmed** by reading the deployments again: the newest must be exactly the
//!   stable and the candidate at the asked percentages, else `bynk.split.unconfirmed` and the record
//!   stays as the upload wrote it.
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use crate::cloudflare::CloudflareApi;
use crate::deploy::apply::LedgerWriter;
use crate::deploy::ledger::{Accepts, Expects, SplitRecord};
use crate::deploy::plan::Entry;
use crate::deploy::split_checks::{AccountState, Reconciled, code, promoted_stale, reconcile};
use crate::deploy::{DeployLock, Deployment};

#[cfg(test)]
mod tests;

/// The message recorded on every deployment this makes (`workers/message`), which a promote and a
/// revert read to recognise Bynk's own (§8.2).
const MESSAGE: &str = crate::deploy::revert::SPLIT_MESSAGE;

/// Where a split is read and recorded: the ledger, through whichever writer the run has.
pub(crate) trait SplitLedger {
    /// The Worker's recorded split.
    fn split(&self, worker: &str) -> Option<SplitRecord>;
    /// Record `worker`'s split and write the ledger; a failure is the writer's text.
    fn record(&mut self, worker: &str, record: SplitRecord) -> Result<(), String>;
    /// Promote `worker`'s split in one write (#5132): the candidate's record replaces the
    /// Worker's, and the split goes.
    fn promote(&mut self, worker: &str) -> Result<(), String>;
}

/// [`SplitLedger`] over the run's [`LedgerWriter`]: each record is one atomic write of the lock
/// (ADR 0233).
pub(crate) struct WriterLedger<'a, 'l> {
    writer: &'a mut LedgerWriter<'l>,
    environment: &'a str,
}

impl<'a, 'l> WriterLedger<'a, 'l> {
    pub(crate) fn new(writer: &'a mut LedgerWriter<'l>, environment: &'a str) -> Self {
        WriterLedger {
            writer,
            environment,
        }
    }
}

impl SplitLedger for WriterLedger<'_, '_> {
    fn split(&self, worker: &str) -> Option<SplitRecord> {
        self.writer
            .lock()
            .splits(self.environment)
            .get(worker)
            .cloned()
    }

    fn record(&mut self, worker: &str, record: SplitRecord) -> Result<(), String> {
        let environment = self.environment.to_string();
        let worker = worker.to_string();
        self.writer
            .change(move |lock: &mut DeployLock| lock.record_split(&environment, &worker, record))
    }

    fn promote(&mut self, worker: &str) -> Result<(), String> {
        let (environment, name) = (self.environment.to_string(), worker.to_string());
        let mut promoted = false;
        self.writer.change(|lock: &mut DeployLock| {
            promoted = lock.promote_split(&environment, &name);
        })?;
        if promoted {
            Ok(())
        } else {
            Err(format!("`{worker}` has no split to promote in the ledger"))
        }
    }
}

/// What the candidate carries into the ledger once it is routed (§4.1): its build identity (also
/// written when it is uploaded, so a resume can tell it is the same build), its contracts and
/// sampling rate.
#[derive(Debug, Clone, Default)]
pub(crate) struct Recorded {
    pub(crate) build: Option<String>,
    pub(crate) contracts: BTreeMap<String, String>,
    /// The foreign callers' contracts and the contract owners (#5132), moved by a promotion.
    pub(crate) foreign: BTreeMap<String, BTreeMap<String, String>>,
    pub(crate) contract_owners: BTreeMap<String, String>,
    pub(crate) expects: Expects,
    pub(crate) trace_sample: Option<u32>,
}

/// One Worker's start, adjustment or resume.
pub(crate) struct Request<'a> {
    /// The Worker's ledger key.
    pub(crate) worker: &'a str,
    /// Its script on the account.
    pub(crate) script: &'a str,
    /// Where its generated config is (`versions upload` runs from there).
    pub(crate) worker_dir: &'a Path,
    pub(crate) environment: &'a str,
    /// 1 to 99.
    pub(crate) percentage: u8,
    /// The version serving alone when the plan was made.
    pub(crate) stable: &'a str,
    /// The arguments `versions upload` is given: the tag, the message and the facts variable.
    pub(crate) upload_args: &'a [String],
    pub(crate) candidate: &'a Recorded,
    /// D11(b): the callee candidates this candidate is pinned to (callee Worker key → version
    /// id), as baked into `upload_args`'s `BYNK_SPLIT_PINS`. Empty when it pins nothing.
    pub(crate) pins: &'a BTreeMap<String, String>,
}

/// What a run did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The candidate is routed `percentage` of the traffic (uploaded now, or resumed).
    Started { percentage: u8 },
    /// The same candidate went from `from` to `to`.
    Adjusted { from: u8, to: u8 },
    /// It was already split at the asked percentage.
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Applied {
    pub(crate) outcome: Outcome,
    /// The candidate's version id.
    pub(crate) candidate: String,
}

/// The step a run stopped at (§5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Reading the Worker's deployments.
    Read,
    /// `versions upload`.
    Upload,
    /// Recording the upload at 0%.
    RecordUploaded,
    /// `versions deploy`.
    Route,
    /// Reading the deployments back.
    Confirm,
    /// Recording the routing.
    RecordRouted,
}

impl Step {
    fn says(self) -> &'static str {
        match self {
            Step::Read => "reading the Worker's deployments",
            Step::Upload => "uploading the candidate (`wrangler versions upload`)",
            Step::RecordUploaded => "recording the uploaded candidate in the ledger",
            Step::Route => "routing traffic to the candidate (`wrangler versions deploy`)",
            Step::Confirm => "confirming the routing against the account",
            Step::RecordRouted => "recording the routing in the ledger",
        }
    }
}

/// Why a run stopped.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stopped {
    /// A refusal: the account or the ledger is not what the run can act on. Nothing changed.
    Refused(Vec<Entry>),
    /// A step failed; `candidate` is the version it had uploaded, when it had.
    Failed {
        step: Step,
        message: String,
        candidate: Option<String>,
    },
    /// The routing did not read back as asked (`bynk.split.unconfirmed`).
    Unconfirmed(Entry),
}

impl Stopped {
    /// The step it stopped at, when it ran one.
    #[cfg(test)]
    pub(crate) fn step(&self) -> Option<Step> {
        match self {
            Stopped::Refused(_) => None,
            Stopped::Failed { step, .. } => Some(*step),
            Stopped::Unconfirmed(_) => Some(Step::Confirm),
        }
    }

    /// The codes of its entries.
    #[cfg(test)]
    pub(crate) fn codes(&self) -> Vec<&str> {
        match self {
            Stopped::Refused(entries) => entries.iter().map(|e| e.code.as_str()).collect(),
            Stopped::Unconfirmed(entry) => vec![entry.code.as_str()],
            Stopped::Failed { .. } => Vec::new(),
        }
    }
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stopped::Refused(entries) => {
                let lines: Vec<String> = entries.iter().map(Entry::line).collect();
                write!(f, "{}", lines.join("; "))
            }
            Stopped::Unconfirmed(entry) => write!(f, "{}", entry.line()),
            Stopped::Failed {
                step,
                message,
                candidate,
            } => {
                write!(f, "stopped {}: {message}", step.says())?;
                if let (Step::RecordUploaded, Some(version)) = (step, candidate) {
                    write!(
                        f,
                        "; the candidate `{version}` was uploaded but is not recorded, so a re-run uploads another (Cloudflare keeps a version 30 days)"
                    )?;
                }
                Ok(())
            }
        }
    }
}

fn failed(step: Step, message: impl Into<String>) -> Stopped {
    Stopped::Failed {
        step,
        message: message.into(),
        candidate: None,
    }
}

/// The Worker's current deployment, or the step-1 failure.
fn read(api: &dyn CloudflareApi, script: &str) -> Result<Deployment, Stopped> {
    api.deployments_status(script)
        .map_err(|e| failed(Step::Read, e.to_string()))
}

/// Whether `deployment` is exactly the stable and the candidate at the asked percentages.
fn is_split(deployment: &Deployment, (stable, candidate): (&str, &str), percentage: u8) -> bool {
    let at = |version: &str| {
        deployment
            .versions
            .iter()
            .find(|(v, _)| v == version)
            .map(|(_, p)| *p)
    };
    deployment.versions.len() == 2
        && at(stable) == Some(100 - u32::from(percentage))
        && at(candidate) == Some(u32::from(percentage))
}

/// §7.1: a candidate already recorded belongs to its build; another build, or none to compare, is
/// `bynk.split.open`.
fn same_build(req: &Request<'_>, record: &SplitRecord) -> Result<(), Stopped> {
    if record.build.is_some() && record.build == req.candidate.build {
        return Ok(());
    }
    Err(Stopped::Refused(vec![
        Entry::new(
            code::OPEN,
            "a gradual deployment is open for this Worker and this build is not the open candidate (or the two cannot be told apart): `--promote` it, `bynk revert` it, or `--percentage` again for the same build",
        )
        .with("worker", req.script),
    ]))
}

/// The record of a routed split: the candidate's facts and the deployment that made it.
fn routed(
    req: &Request<'_>,
    (stable, candidate): (&str, &str),
    deployment: &Deployment,
    accepts: Accepts,
) -> SplitRecord {
    SplitRecord {
        stable: stable.to_string(),
        candidate: candidate.to_string(),
        percentage: req.percentage,
        deployment: Some(deployment.id.clone()),
        contracts: req.candidate.contracts.clone(),
        expects: req.candidate.expects.clone(),
        foreign: req.candidate.foreign.clone(),
        contract_owners: req.candidate.contract_owners.clone(),
        build: req.candidate.build.clone(),
        trace_sample: req.candidate.trace_sample,
        accepts,
        pins: req.pins.clone(),
    }
}

/// D11(b): a candidate caller uploaded with pins to one callee candidate must not be routed or
/// adjusted once that callee's candidate is another version (it was reverted and split again): the
/// pin would name a version the callee no longer serves, so the caller's calls would reach the
/// stable callee. The entry records what was baked in; the run computes what it would bake in now.
fn pins_current(req: &Request<'_>, record: &SplitRecord) -> Result<(), Stopped> {
    if record.pins == *req.pins {
        return Ok(());
    }
    Err(Stopped::Refused(vec![
        Entry::new(
            code::PIN_STALE,
            format!(
                "this candidate was uploaded pinned to {} and its callees' candidates are now {}: a pin to a version the callee no longer serves would send its calls to the callee's stable. `bynk revert` this Worker and split it again",
                pin_list(&record.pins),
                pin_list(req.pins)
            ),
        )
        .with("worker", req.script),
    ]))
}

fn pin_list(pins: &BTreeMap<String, String>) -> String {
    if pins.is_empty() {
        return "no callee".to_string();
    }
    pins.iter()
        .map(|(callee, version)| format!("`{callee}` at `{version}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the Worker's recorded split says it added to `bynk.contracts.lock` (D11(a)): kept by every
/// later write of the entry, so the record of what a revert removes is never lost to a step.
fn accepts_of(ledger: &dyn SplitLedger, req: &Request<'_>) -> Accepts {
    ledger
        .split(req.worker)
        .map(|record| record.accepts)
        .unwrap_or_default()
}

/// Start, adjust or resume `req`'s split, whichever the account and the ledger call for.
pub(crate) fn apply_start(
    api: &dyn CloudflareApi,
    ledger: &mut dyn SplitLedger,
    req: &Request<'_>,
) -> Result<Applied, Stopped> {
    if !(1..=99).contains(&req.percentage) {
        return Err(failed(
            Step::Read,
            format!(
                "a split's percentage is 1 to 99, not {}: nothing was read or changed",
                req.percentage
            ),
        ));
    }
    let status = read(api, req.script)?;
    let record = ledger.split(req.worker);
    let (reconciled, found) = reconcile(req.script, AccountState::Newest(&status), record.as_ref());
    let stale = |why: &str| {
        Stopped::Refused(vec![
            Entry::new(code::LEDGER_STALE, why).with("worker", req.script),
        ])
    };
    match reconciled {
        Reconciled::Refused => Err(Stopped::Refused(found.refusals)),
        Reconciled::Promoted => Err(Stopped::Refused(vec![promoted_stale(req.script)])),
        Reconciled::Clear => {
            if status.sole_version() != Some(req.stable) {
                return Err(stale(
                    "the version serving the Worker is not the one the plan saw (something was deployed since): nothing has changed; plan again",
                ));
            }
            let candidate = upload(api, ledger, req)?;
            route(api, ledger, req, &candidate)?;
            Ok(Applied {
                outcome: Outcome::Started {
                    percentage: req.percentage,
                },
                candidate,
            })
        }
        // Uploaded and recorded at 0%, the stable alone on the account: route, no second upload.
        Reconciled::ResumeRoute => {
            let record = record.expect("a resume has a record");
            if record.stable != req.stable {
                return Err(stale(
                    "the recorded stable is not the one the plan saw: nothing has changed; plan again",
                ));
            }
            // D11(a): an entry made before the candidate was uploaded (it records what the split
            // added to the contracts lock) has no candidate to route to: upload it, then route.
            if record.is_pending() {
                let candidate = upload(api, ledger, req)?;
                route(api, ledger, req, &candidate)?;
                return Ok(Applied {
                    outcome: Outcome::Started {
                        percentage: req.percentage,
                    },
                    candidate,
                });
            }
            same_build(req, &record)?;
            pins_current(req, &record)?;
            route(api, ledger, req, &record.candidate)?;
            Ok(Applied {
                outcome: Outcome::Started {
                    percentage: req.percentage,
                },
                candidate: record.candidate,
            })
        }
        Reconciled::Open { percentage: now } => {
            let record = record.expect("an open split has a record");
            // The recorded stable is not compared with the plan's: once a split is open the plan
            // derives its stable from the ledger, so the two cannot differ (unlike a resume).
            same_build(req, &record)?;
            pins_current(req, &record)?;
            let pair = (record.stable.as_str(), record.candidate.as_str());
            let candidate = record.candidate.clone();
            if now == req.percentage {
                // Routed already. A record that lags (0% after a lost write, or an older share
                // after a lost adjustment) is brought up to what the account has (§7.3 row 3).
                if record.percentage != now {
                    ledger
                        .record(
                            req.worker,
                            routed(req, pair, &status, record.accepts.clone()),
                        )
                        .map_err(|e| failed(Step::RecordRouted, e))?;
                }
                let outcome = match record.percentage {
                    0 => Outcome::Started { percentage: now },
                    recorded if recorded != now => Outcome::Adjusted {
                        from: recorded,
                        to: now,
                    },
                    _ => Outcome::Unchanged,
                };
                return Ok(Applied { outcome, candidate });
            }
            route(api, ledger, req, &candidate)?;
            Ok(Applied {
                outcome: Outcome::Adjusted {
                    from: now,
                    to: req.percentage,
                },
                candidate,
            })
        }
    }
}

/// Step 3: `versions upload`, then record `{stable, candidate, percentage = 0}` before anything is
/// routed. Returns the candidate's version id.
fn upload(
    api: &dyn CloudflareApi,
    ledger: &mut dyn SplitLedger,
    req: &Request<'_>,
) -> Result<String, Stopped> {
    let candidate = api
        .versions_upload(req.worker_dir, req.upload_args, req.environment)
        .map_err(|e| failed(Step::Upload, e.to_string()))?;
    let uploaded = SplitRecord {
        stable: req.stable.to_string(),
        candidate: candidate.clone(),
        percentage: 0,
        build: req.candidate.build.clone(),
        accepts: accepts_of(ledger, req),
        pins: req.pins.clone(),
        ..SplitRecord::default()
    };
    ledger
        .record(req.worker, uploaded)
        .map_err(|e| Stopped::Failed {
            step: Step::RecordUploaded,
            message: e,
            candidate: Some(candidate.clone()),
        })?;
    Ok(candidate)
}

/// Steps 4 and 5: `versions deploy`, read the deployments back, and record the routing. A
/// `versions deploy` that failed is settled by that read: the two versions at the asked
/// percentages mean it landed.
fn route(
    api: &dyn CloudflareApi,
    ledger: &mut dyn SplitLedger,
    req: &Request<'_>,
    candidate: &str,
) -> Result<(), Stopped> {
    let stable = split_stable(ledger, req);
    let asked = [
        (stable.as_str(), 100 - u32::from(req.percentage)),
        (candidate, u32::from(req.percentage)),
    ];
    let deployed = api.versions_deploy(req.script, &asked, MESSAGE);
    let after = api.deployments_status(req.script);
    let pair = (stable.as_str(), candidate);
    match (deployed, after) {
        (_, Ok(after)) if is_split(&after, pair, req.percentage) => {
            let accepts = accepts_of(ledger, req);
            ledger
                .record(req.worker, routed(req, pair, &after, accepts))
                .map_err(|e| failed(Step::RecordRouted, e))
        }
        // It did not land, or its answer was lost and the account says nothing happened.
        (Err(e), Ok(_)) => Err(failed(Step::Route, e.said())),
        (Err(e), Err(read)) => Err(failed(
            Step::Route,
            format!("{}; and the deployments could not be read to settle it ({read})", e.said()),
        )),
        (Ok(()), Err(e)) => Err(failed(Step::Confirm, e.to_string())),
        (Ok(()), Ok(after)) => Err(Stopped::Unconfirmed(
            Entry::new(
                code::UNCONFIRMED,
                format!(
                    "the account's newest deployment is not `{stable}` at {}% and `{candidate}` at {}%: it holds {}; the ledger is unchanged, so a re-run records the split if the account comes to show it, and otherwise `bynk revert` or `bynk deploy --promote` settles it from the account",
                    100 - u32::from(req.percentage),
                    req.percentage,
                    after
                        .versions
                        .iter()
                        .map(|(v, p)| format!("`{v}` at {p}%"))
                        .collect::<Vec<_>>()
                        .join(" and ")
                ),
            )
            .with("worker", req.script),
        )),
    }
}

/// The stable of the Worker's split: the recorded one, or the version the plan saw serving alone.
fn split_stable(ledger: &dyn SplitLedger, req: &Request<'_>) -> String {
    ledger
        .split(req.worker)
        .map_or_else(|| req.stable.to_string(), |record| record.stable)
}

/// The message recorded on the deployment a promotion makes, which `bynk revert` reads (§8.2).
const PROMOTE_MESSAGE: &str = crate::deploy::revert::PROMOTE_MESSAGE;

/// What a promotion did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Promoted {
    /// The candidate's version id, now the only version.
    pub(crate) candidate: String,
    /// The account already showed it alone: only the record was made.
    pub(crate) already: bool,
}

/// §8.1 steps 4 to 6 for one Worker: `versions deploy <candidate>@100%`, read the deployments
/// back, and move the candidate's record into the Worker's in one write. The account is read
/// first (§7.3): a candidate already alone at 100% is a promotion whose record was lost, and is
/// recorded without deploying again. Nothing is built, uploaded or provisioned.
pub(crate) fn apply_promote(
    api: &dyn CloudflareApi,
    ledger: &mut dyn SplitLedger,
    (worker, script): (&str, &str),
) -> Result<Promoted, Stopped> {
    let status = read(api, script)?;
    let record = ledger.split(worker);
    let (reconciled, found) = reconcile(script, AccountState::Newest(&status), record.as_ref());
    let record_it = |ledger: &mut dyn SplitLedger| {
        ledger
            .promote(worker)
            .map_err(|e| failed(Step::RecordRouted, e))
    };
    match (reconciled, record) {
        (Reconciled::Refused, _) => Err(Stopped::Refused(found.refusals)),
        (Reconciled::Promoted, Some(record)) => {
            record_it(ledger)?;
            Ok(Promoted {
                candidate: record.candidate,
                already: true,
            })
        }
        (Reconciled::Open { .. }, Some(record)) => {
            let candidate = record.candidate;
            let deployed = api.versions_deploy(script, &[(candidate.as_str(), 100)], PROMOTE_MESSAGE);
            let after = api.deployments_status(script);
            match (deployed, after) {
                (_, Ok(after)) if after.sole_version() == Some(candidate.as_str()) => {
                    record_it(ledger)?;
                    Ok(Promoted {
                        candidate,
                        already: false,
                    })
                }
                // It did not land, or its answer was lost and the account says nothing happened.
                (Err(e), Ok(_)) => Err(failed(Step::Route, e.said())),
                (Err(e), Err(read)) => Err(failed(
                    Step::Route,
                    format!("{}; and the deployments could not be read to settle it ({read})", e.said()),
                )),
                (Ok(()), Err(e)) => Err(failed(Step::Confirm, e.to_string())),
                (Ok(()), Ok(after)) => Err(Stopped::Unconfirmed(
                    Entry::new(
                        code::UNCONFIRMED,
                        format!(
                            "the account's newest deployment is not `{candidate}` alone at 100%: it holds {}; the ledger still records the split, so a re-run records the promotion if the account comes to show the candidate alone, and otherwise `bynk revert` settles it from the account",
                            held(&after)
                        ),
                    )
                    .with("worker", script),
                )),
            }
        }
        // A split that stopped before it uploaded anything: nothing was uploaded to promote.
        (Reconciled::ResumeRoute, Some(record)) if record.is_pending() => {
            Err(Stopped::Refused(vec![
                Entry::new(
                    code::NONE,
                    "this split stopped before it uploaded anything (its ledger entry records only what it adds to `bynk.contracts.lock`), so there is nothing to promote: carry it on with `--percentage`, or `bynk revert` it, which drops the record and those lock entries and changes nothing on the account",
                )
                .with("worker", script),
            ]))
        }
        // No split, or one uploaded and not routed: there is nothing to promote.
        _ => Err(Stopped::Refused(vec![
            Entry::new(
                code::NONE,
                "no gradual deployment is open for this Worker, or its candidate is uploaded but not routed: there is nothing to promote",
            )
            .with("worker", script),
        ])),
    }
}

/// What a deployment holds, as a sentence part.
fn held(deployment: &Deployment) -> String {
    deployment
        .versions
        .iter()
        .map(|(v, p)| format!("`{v}` at {p}%"))
        .collect::<Vec<_>>()
        .join(" and ")
}
