//! #3073: `bynk revert` — make the previous deployment live again, after
//! checking what makes that unsafe.
//!
//! The mechanism is Cloudflare's own version rollback, driven by Bynk. What
//! Bynk adds is the judgement: it reads the facts each version carries about
//! itself ([`Facts`], set at deploy), compares the live and target versions,
//! and refuses, naming each reason, when going back would fault agents on
//! newer records, run on a schema the target was not built for, break a
//! contract a live peer holds, or bind a resource the ledger no longer
//! records. Every unknown is a refusal. Nothing is rebuilt and no `.bynk/`
//! build tree is needed, so it works from a fresh CI checkout.
//!
//! Everything that touches the account sits behind [`Account`], so the checks,
//! the history walk and the execution are exercised against a fake. The real
//! implementation ([`LiveAccount`]) rests on Cloudflare behaviour the
//! proposal lists as gated probes (response shapes, what a rollback restores).

use super::facts::{FACTS_VAR, Facts};
use super::move_apply::{commit_may_have_landed, step_name};
use super::*;
use crate::cloudflare::{CloudflareError, Rest};
use crate::migrate::sweep::{Cloudflare as DoApi, SETTLING_MARGIN};
use bynk_driver::emsg;

pub(super) mod forget_split;
mod split;
mod timers;

pub use forget_split::{ForgetSplitOptions, forget_split};

/// One entry of a Worker's deployment list, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Deployment {
    pub(crate) id: String,
    /// RFC 3339.
    pub(crate) created_on: String,
    /// `annotations["workers/triggered_by"]`: `upload`, `secret`, `deployment`…
    /// Cloudflare reports a rollback (`wrangler rollback`, so `bynk revert`) as
    /// `deployment`, not `rollback` (#3112).
    pub(crate) trigger: Option<String>,
    /// `annotations["workers/message"]`: what `wrangler versions deploy --message` recorded. Bynk's
    /// own are [`SPLIT_MESSAGE`] and [`PROMOTE_MESSAGE`], which a revert reads (#5132).
    pub(crate) message: Option<String>,
    /// `(version id, percentage)`.
    pub(crate) versions: Vec<(String, u32)>,
}

/// The message on a deployment that started, adjusted or resumed a gradual deployment.
pub(crate) const SPLIT_MESSAGE: &str = "bynk split";
/// The message on a deployment that promoted a gradual deployment's candidate.
pub(crate) const PROMOTE_MESSAGE: &str = "bynk split promote";

impl Deployment {
    fn is_secret(&self) -> bool {
        self.trigger.as_deref() == Some("secret")
    }
    /// A deployment that re-activates an existing version. Cloudflare records
    /// `wrangler rollback` (and so `bynk revert`) as trigger `deployment`,
    /// not `rollback` (#3112, observed on a real account); `rollback` is kept
    /// in case another path reports it.
    fn is_rollback(&self) -> bool {
        matches!(self.trigger.as_deref(), Some("rollback" | "deployment"))
    }
    /// The one version this deployment serves at 100%, if it is not split.
    pub(crate) fn sole_version(&self) -> Option<&str> {
        match self.versions.as_slice() {
            [(id, 100)] => Some(id),
            _ => None,
        }
    }
}

/// What the revert needs from the account.
pub(crate) trait Account {
    /// The Worker's deployments, newest first, as many as Cloudflare lists.
    fn deployments(&self, script: &str) -> Result<Vec<Deployment>, CloudflareError>;
    /// The text of a version's [`FACTS_VAR`] variable, `None` when it has none.
    fn version_facts(&self, script: &str, version: &str)
    -> Result<Option<String>, CloudflareError>;
    /// The migration files a D1 database has applied, in order.
    fn applied_migrations(&self, database_id: &str) -> Result<Vec<String>, CloudflareError>;
    /// When a version was uploaded (RFC 3339), `None` when Cloudflare does not say.
    fn version_created(
        &self,
        script: &str,
        version: &str,
    ) -> Result<Option<String>, CloudflareError>;
    /// Whether any instance of agent `class` on `script` holds stored data.
    fn has_stored_data(&self, script: &str, class: &str) -> Result<bool, CloudflareError>;
    /// Make `version` the Worker's live deployment.
    fn rollback(&self, script: &str, version: &str) -> Result<(), CloudflareError>;
    /// #5133: make `version` the Worker's only version, at 100%, by `versions deploy`: how a split
    /// goes back to its stable (§8.2), which a rollback would not (the stable is not "the
    /// deployment before").
    fn deploy_version(&self, script: &str, version: &str) -> Result<(), CloudflareError>;
}

/// Where the live and target versions sit in a Worker's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Located {
    /// The newest deployment of any trigger: the version whose facts describe
    /// what is live (a secret change keeps the code and the variables).
    pub(crate) live_version: String,
    /// That deployment's id: re-read before the rollback, so a deploy *or* a
    /// secret change made after the plan stops the revert.
    pub(crate) live_deployment: String,
    pub(crate) live_code_created: String,
    /// The version the revert goes back to.
    pub(crate) target_version: String,
    /// Secret-triggered deployments newer than the target's own.
    pub(crate) secret_changes: usize,
}

const GRADUAL: &str = "a gradual deployment is in progress (traffic is split between versions); finish or cancel it first";

/// Find the live and target versions in `deployments` (newest first).
///
/// The target is the deployment immediately before the *upload of the live
/// code version*: what was live, secrets included, just before the release
/// being left. Going back to an older *upload* instead would restore the
/// secret values from before any rotation in between. Other deployments are
/// read as follows. A rollback deployment re-activates a version and adds no
/// code, so the live code version is found by its own upload, and a second
/// revert goes back past that upload rather than to the release just left.
/// A secret change mints a version with the same code, so it never counts as
/// the live code, but it can be a target (it is what was live).
///
/// Code that Bynk's own promotion made live has no upload (#5132): its
/// activation is the promotion, a `versions deploy`, and the target is the
/// stable of the split it promoted ([`promoted_from`]); `secret_changes` then
/// counts from that split.
///
/// #5704: wrangler publishes most releases of an existing Worker in two steps, a version upload and
/// a deployment of it, and Cloudflare records that deployment as it does a rollback. `created` (when
/// a version was uploaded) tells them apart: see [`release_of`].
pub(crate) fn locate(
    deployments: &[Deployment],
    to: Option<&str>,
    created: &dyn Fn(&str) -> Result<Option<String>, String>,
) -> Result<Located, String> {
    let newest = deployments
        .first()
        .ok_or("Cloudflare lists no deployment for it")?;
    let live_version = newest.sole_version().ok_or(GRADUAL)?.to_string();
    let live_code = deployments
        .iter()
        .find(|d| !d.is_secret())
        .ok_or("every listed deployment is a secret change; the code's history is out of view")?;
    let live_code_version = live_code.sole_version().ok_or(GRADUAL)?.to_string();
    let mut target_version: Option<String> = None;
    let target_index = match to {
        Some(id) => {
            if id == live_code_version || id == live_version {
                return Err(format!("version `{id}` is the one already live"));
            }
            deployments
                .iter()
                .position(|d| d.sole_version() == Some(id))
                .ok_or_else(|| {
                    format!("version `{id}` is not among the Worker's listed deployments")
                })?
        }
        None => {
            let upload = deployments.iter().position(|d| {
                !d.is_secret()
                    && !d.is_rollback()
                    && d.sole_version() == Some(live_code_version.as_str())
            });
            let upload = match upload {
                Some(upload) => Some(upload),
                None => release_of(deployments, &live_code_version, created)?,
            };
            match (upload, promoted_from(deployments, &live_code_version)) {
                (Some(upload), _) => {
                    if upload + 1 >= deployments.len() {
                        return Err("there is no earlier deployment in the Worker's listed history".into());
                    }
                    upload + 1
                }
                // #5132: Bynk's own promotion has no upload; the stable it replaced is in the
                // split it promoted.
                (None, Some((split, stable))) => {
                    target_version = Some(stable);
                    split
                }
                (None, None) => return Err("the live version's own upload is out of the listed history, so what preceded it cannot be told (a version made live by `wrangler versions deploy` or the dashboard has no upload deployment: name the target with `--to`)".into()),
            }
        }
    };
    let target = match &target_version {
        Some(version) => version.as_str(),
        None => deployments[target_index].sole_version().ok_or(GRADUAL)?,
    };
    if target == live_code_version || target == live_version {
        return Err(format!("version `{target}` is the one already live"));
    }
    let secret_changes = deployments[..target_index]
        .iter()
        .filter(|d| d.is_secret())
        .count();
    Ok(Located {
        live_version,
        live_deployment: newest.id.clone(),
        live_code_created: live_code.created_on.clone(),
        target_version: target.to_string(),
        secret_changes,
    })
}

/// #5704: the deployment that first made `version` live, when it is one Cloudflare does not mark as
/// an upload: the oldest listed deployment of it alone, if the version was uploaded after the
/// deployment before that one. Nothing older can then have served the version, so this is its
/// release and not a return to it. `None` when that can't be shown: the version is older than the
/// deployment before, or that one or either time is missing. `Err` when the time could not be read.
fn release_of(
    deployments: &[Deployment],
    version: &str,
    created: &dyn Fn(&str) -> Result<Option<String>, String>,
) -> Result<Option<usize>, String> {
    let first = deployments
        .iter()
        .rposition(|d| !d.is_secret() && d.sole_version() == Some(version));
    let before = first
        .and_then(|first| deployments.get(first + 1))
        .and_then(|d| instant(&d.created_on));
    let Some(before) = before else {
        return Ok(None);
    };
    let uploaded = created(version)?.as_deref().and_then(instant);
    Ok(first.filter(|_| uploaded.is_some_and(|uploaded| uploaded > before)))
}

/// An RFC 3339 time, `None` when it is not one.
fn instant(text: &str) -> Option<time::OffsetDateTime> {
    time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()
}

/// #5132: when `live_code_version` was made live by Bynk's own promotion (a `versions deploy`
/// with [`PROMOTE_MESSAGE`], which has no upload deployment), the split it promoted and the stable
/// that split was serving beside it: the nearest earlier deployment that is not a secret change
/// must be a [`SPLIT_MESSAGE`] deployment of two versions, one of them the promoted candidate.
/// `None` for anything else, which is then no upload and is left to `--to`.
fn promoted_from(deployments: &[Deployment], live_code_version: &str) -> Option<(usize, String)> {
    let promotion = deployments.iter().position(|d| {
        !d.is_secret()
            && d.message.as_deref() == Some(PROMOTE_MESSAGE)
            && d.sole_version() == Some(live_code_version)
    })?;
    let (split, deployment) = deployments
        .iter()
        .enumerate()
        .skip(promotion + 1)
        .find(|(_, d)| !d.is_secret())?;
    if deployment.message.as_deref() != Some(SPLIT_MESSAGE) {
        return None;
    }
    match deployment.versions.as_slice() {
        [(a, _), (b, _)] if a == live_code_version => Some((split, b.clone())),
        [(a, _), (b, _)] if b == live_code_version => Some((split, a.clone())),
        _ => None,
    }
}

/// The registered diagnostic code of each refusal (`bynk explain <code>`).
mod code {
    pub(super) const FACTS_MISSING: &str = "bynk.revert.facts_missing";
    pub(super) const D1_SCHEMA_AHEAD: &str = "bynk.revert.database_schema_ahead";
    pub(super) const AGENT_SCHEMA_OLDER: &str = "bynk.revert.agent_schema_older";
    pub(super) const LAYOUT_OLDER: &str = "bynk.revert.layout_older";
    pub(super) const CLASS_CHANGED: &str = "bynk.revert.class_changed";
    pub(super) const CONTRACT_SKEW: &str = "bynk.revert.contract_skew";
    pub(super) const ID_UNRECORDED: &str = "bynk.revert.id_unrecorded";
    pub(super) const SECRET_CHANGED: &str = "bynk.revert.secret_changed";
    pub(super) const HISTORY_UNPLACEABLE: &str = "bynk.revert.history_unplaceable";
    pub(super) const MEMBERSHIP_CHANGED: &str = "bynk.revert.membership_changed";
    pub(super) const MOVE_OPEN: &str = "bynk.revert.move_open";
    pub(super) const MOVE_VERSION: &str = "bynk.revert.move_version";
    pub(super) const SPLIT_PINNED: &str = "bynk.revert.split_pinned";
}

/// #3565 (track §6): the move under way in `environment` that `worker` is a source or receiver
/// of. Its versions are the move's phases, so it is refused before the account is read.
fn move_open_finding(lock: &DeployLock, environment: &str, worker: &str) -> Option<Finding> {
    let record = lock.open_moves(environment).iter().find(|r| {
        r.moves
            .iter()
            .any(|m| m.from_worker == worker || m.to_worker == worker)
    })?;
    let contexts: Vec<&str> = record.moves.iter().map(|m| m.context.as_str()).collect();
    let cancel = if commit_may_have_landed(record) {
        ""
    } else {
        ", or cancel it with `--cancel-move`"
    };
    Some(Finding::refused(
        "move",
        code::MOVE_OPEN,
        worker,
        format!(
            "agent move `{}` ({}) is under way at step `{}`; Cloudflare cannot roll a class back across a transfer. Finish the move with `bynk deploy`{cancel}",
            record.move_id,
            contexts.join(", "),
            step_name(record.step)
        ),
    ))
}

/// D11(c), #5317: a revert of `worker`, a callee whose candidate a caller is **pinned to**, would
/// leave that caller's calls naming a version outside the callee's deployment: Cloudflare then ignores
/// the override (P14) and they reach the callee's stable, which cannot answer them (`409
/// ContractMismatch`). Two callers are named: a candidate caller still split (its entry records the
/// pin), to **revert** first; and a caller already **promoted** whose live version still carries a pin
/// to this callee's open candidate (a promote does not re-upload), to **redeploy** first. A caller
/// reverted in the same run is not named (the revert order puts callers first).
fn split_pinned_finding(
    lock: &DeployLock,
    environment: &str,
    worker: &str,
    selected: &[String],
) -> Option<Finding> {
    let candidate = lock
        .splits(environment)
        .get(worker)
        .filter(|split| !split.is_pending())
        .map(|split| split.candidate.as_str());
    let split_callers: Vec<&str> = lock
        .splits(environment)
        .iter()
        .filter(|(caller, split)| {
            caller.as_str() != worker
                && !selected.contains(caller)
                && !split.is_pending()
                && split.pins.contains_key(worker)
        })
        .map(|(caller, _)| caller.as_str())
        .collect();
    let promoted_callers: Vec<&str> = lock
        .all_live_pins(environment)
        .filter(|(caller, pins)| {
            *caller != worker
                && !selected.iter().any(|s| s == caller)
                && candidate.is_some_and(|candidate| {
                    pins.get(worker).is_some_and(|version| version == candidate)
                })
        })
        .map(|(caller, _)| caller)
        .collect();
    if split_callers.is_empty() && promoted_callers.is_empty() {
        return None;
    }
    let named = |callers: &[&str]| {
        callers
            .iter()
            .map(|c| format!("`{}`", deployed_worker_name(environment, c)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut why = Vec::new();
    if !split_callers.is_empty() {
        why.push(format!(
            "{} {} split and pinned to this Worker's candidate: revert {} first (`bynk revert --worker {}`), or revert them together",
            named(&split_callers),
            if split_callers.len() == 1 { "is" } else { "are" },
            if split_callers.len() == 1 { "that caller" } else { "those callers" },
            split_callers[0]
        ));
    }
    if !promoted_callers.is_empty() {
        why.push(format!(
            "{} {} promoted and still carries a pin to this Worker's candidate: redeploy {} first (`bynk deploy --worker {}`) to clear it",
            named(&promoted_callers),
            if promoted_callers.len() == 1 { "is" } else { "are" },
            if promoted_callers.len() == 1 { "that caller" } else { "those callers" },
            promoted_callers[0]
        ));
    }
    Some(Finding::refused(
        "split",
        code::SPLIT_PINNED,
        worker,
        format!(
            "reverting it would leave its callers' calls reaching this Worker's stable, which cannot answer them: {}",
            why.join("; and ")
        ),
    ))
}

/// The phases of a move that are not a state to roll back to: a receiver expecting the
/// transfer (1), a source's commit (2) and a cancelled receiver (4). A go-live version (3) is
/// the receiver after the move, judged as any other.
fn mid_move_phase(facts: &Facts) -> Option<(&str, &'static str)> {
    let t = facts.transfer.as_ref()?;
    let name = match t.phase {
        1 => "phase 1 (receive)",
        2 => "phase 2 (commit)",
        4 => "cancel",
        _ => return None,
    };
    Some((t.move_id.as_str(), name))
}

/// #3565 (track §6, D10): a target from the middle of a move, or a live version from the middle
/// of one the ledger has no move under way for. That is the normal state of a source after its
/// move finished (it is not pushed after its commit) and of a receiver after a cancel, as well as
/// of an abandoned move or another checkout's: the refusal says so, and points forward. No `--accept-*`
/// flag reaches this: rolling a source back across its commit would point its old code at the
/// receiver's data and leave an empty namespace behind (S8).
fn move_version_findings(c: &Case<'_>) -> Vec<Finding> {
    let mut out = Vec::new();
    if let Some((id, phase)) = mid_move_phase(c.target) {
        out.push(Finding::refused(
            "move",
            code::MOVE_VERSION,
            c.worker,
            format!(
                "the target is the {phase} version of agent move `{id}`, not a state to roll back to. To undo a finished move, move the context back with `--move-agent`"
            ),
        ));
    }
    if let Some((id, phase)) = mid_move_phase(c.live) {
        let recorded = c
            .lock
            .open_moves(c.environment)
            .iter()
            .any(|r| r.move_id == id);
        // #4681: a finished move's source stays live on its phase 2 version, and a move this
        // ledger closed is not one under way elsewhere; the target is judged as usual (a target
        // from before the move is refused by the membership check: every move changes the
        // source's contexts). A cancelled move's receiver stays refused even then: its callers
        // are still bound to it, and it forwards them to the source, so rolling it back to a
        // version from before the move would cut them off.
        let finished_source = c.live.transfer.as_ref().is_some_and(|t| t.phase == 2)
            && c.lock.move_closed(c.environment, id);
        let cancelled_receiver = c.live.transfer.as_ref().is_some_and(|t| t.phase == 4)
            && c.lock.move_closed(c.environment, id);
        if cancelled_receiver {
            out.push(Finding::refused(
                "move",
                code::MOVE_VERSION,
                c.worker,
                format!(
                    "the live version is the cancel version of agent move `{id}`, which was cancelled: the callers are still bound to this Worker, which forwards them to the move's source, so rolling it back to a version from before the move would cut them off. Deploy forward instead"
                ),
            ));
        } else if !recorded && !finished_source {
            out.push(Finding::refused(
                "move",
                code::MOVE_VERSION,
                c.worker,
                format!(
                    "the live version is the {phase} version of agent move `{id}`, and bynk.deploy.lock has no move under way and does not remember it closing: the move finished or was cancelled long ago, or another checkout's bynk.deploy.lock records it. Rolling back from it could cross the move's transfer, and a source's old code would read the receiver's data; deploy forward instead, or move the context back with `--move-agent` (if the move is under way in another checkout, finish it there with `bynk deploy`)"
                ),
            ));
        }
    }
    out
}

/// A group is one script, so a rollback must go to a version holding the same members.
fn membership_finding(c: &Case<'_>) -> Option<Finding> {
    (c.live.contexts != c.target.contexts).then(|| {
        Finding::refused(
            "members",
            code::MEMBERSHIP_CHANGED,
            c.worker,
            format!(
                "the live version holds [{}] and the target holds [{}]; rolling back would take a context's code out of the Worker, or put one back that has since moved. Deploy forward instead",
                c.live.contexts.join(", "),
                c.target.contexts.join(", ")
            ),
        )
    })
}

/// One check's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Finding {
    pub(crate) check: &'static str,
    /// The registered `bynk.revert.*` diagnostic code of a refusal, for scripts
    /// to match on; absent from a passing check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) code: Option<&'static str>,
    pub(crate) subject: String,
    /// `ok` or `refused`.
    pub(crate) verdict: &'static str,
    pub(crate) detail: String,
}

impl Finding {
    fn ok(check: &'static str, subject: impl Into<String>, detail: impl Into<String>) -> Self {
        Finding {
            check,
            code: None,
            subject: subject.into(),
            verdict: "ok",
            detail: detail.into(),
        }
    }
    fn refused(
        check: &'static str,
        code: &'static str,
        subject: impl Into<String>,
        why: impl Into<String>,
    ) -> Self {
        Finding {
            check,
            code: Some(code),
            subject: subject.into(),
            verdict: "refused",
            detail: why.into(),
        }
    }
    pub(crate) fn is_refusal(&self) -> bool {
        self.verdict == "refused"
    }
}

/// What the account said about stored agent data for one class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stored {
    None,
    Present,
    /// The listing lags a write by minutes (ADR 0566): inside the margin of
    /// the live deploy, or unreadable, an empty listing proves nothing.
    Unknown(String),
}

/// What [`evaluate`] weighs for one Worker.
pub(crate) struct Case<'a> {
    pub(crate) worker: &'a str,
    pub(crate) environment: &'a str,
    pub(crate) live: &'a Facts,
    pub(crate) target: &'a Facts,
    /// Applied migrations by D1 binding.
    pub(crate) applied: &'a BTreeMap<String, Result<Vec<String>, String>>,
    /// Stored-data state by agent class, for the classes that need it.
    pub(crate) stored: &'a BTreeMap<String, Stored>,
    /// Each class's floor in the checkout's `bynk.schema.lock`.
    pub(crate) floors: &'a BTreeMap<String, i64>,
    /// The ledger as it will stand once every selected Worker is reverted.
    pub(crate) after: &'a DeployLock,
    /// The ledger as it stands now, for the recorded ids.
    pub(crate) lock: &'a DeployLock,
    pub(crate) secret_changes: usize,
    pub(crate) accept_schema_ahead: &'a BTreeSet<String>,
    pub(crate) accept_secret_changes: bool,
}

/// The D1 bindings whose applied list a case needs.
pub(crate) fn databases_to_read(live: &Facts, target: &Facts) -> BTreeSet<String> {
    live.migrations
        .keys()
        .chain(target.migrations.keys())
        .cloned()
        .collect()
}

/// The agent classes whose stored data a case needs to know about: those the
/// live version writes at a higher schema version than the target, and, when the
/// live version writes a later storage layout than the target (#3189), every class
/// the two share.
pub(crate) fn classes_to_probe(live: &Facts, target: &Facts) -> BTreeSet<String> {
    let layout_ahead = live.layout() > target.layout();
    live.agents
        .iter()
        .filter(|(class, lv)| {
            target
                .agents
                .get(*class)
                .is_some_and(|tv| tv < lv || layout_ahead)
        })
        .map(|(class, _)| class.clone())
        .collect()
}

/// The binding's id as the ledger records it now.
fn recorded_id(
    lock: &DeployLock,
    worker: &str,
    binding: &str,
    environment: &str,
) -> Option<String> {
    // 1D.1 (#3929): each converted kind's, first.
    recorded_bound_id(LedgerView::of(lock, environment), worker, binding)
}

/// Every check for one Worker. A refusal is any finding with verdict
/// `refused`; nothing here is advisory.
/// #3477: a rollback restores the version's image map, which a *new* start
/// reads; an instance that is already running keeps the image it started with
/// and takes no part in application-wide rollouts. Said for each container the
/// target carries, so a revert is not taken to replace a running one. Read from
/// the Cloudflare docs, not yet seen on a real account.
fn container_rollback_notes(target: &Facts) -> Vec<Finding> {
    target
        .classes
        .iter()
        .filter(|class| class.starts_with(bynk_check::containers::CONTAINER_CLASS_PREFIX))
        .map(|class| {
            Finding::ok(
                "container",
                class,
                "warning: the rollback restores the image for new starts only; instances already running keep the image they started with until they stop",
            )
        })
        .collect()
}

/// D1 migrations are forward-only (ADR 0664).
fn d1_findings(c: &Case<'_>, out: &mut Vec<Finding>) {
    for binding in databases_to_read(c.live, c.target) {
        let target_files = c.target.migrations.get(&binding);
        if target_files.is_none() && !c.target.ids.contains_key(&binding) {
            out.push(Finding::ok("d1", &binding, "not used by the target"));
            continue;
        }
        let applied = match c.applied.get(&binding) {
            Some(Ok(a)) => a,
            Some(Err(e)) => {
                out.push(Finding::refused(
                    "d1",
                    code::D1_SCHEMA_AHEAD,
                    &binding,
                    format!("could not read the applied migrations: {e}"),
                ));
                continue;
            }
            None => {
                out.push(Finding::refused(
                    "d1",
                    code::D1_SCHEMA_AHEAD,
                    &binding,
                    "the applied migrations were not read",
                ));
                continue;
            }
        };
        let known: BTreeSet<&String> = target_files.into_iter().flatten().collect();
        let ahead: Vec<&String> = applied.iter().filter(|f| !known.contains(f)).collect();
        if ahead.is_empty() {
            out.push(Finding::ok(
                "d1",
                &binding,
                "no migration newer than the target",
            ));
        } else {
            let files = ahead
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            if c.accept_schema_ahead.contains(&binding) {
                out.push(Finding::ok(
                    "d1",
                    &binding,
                    format!("applied after the target was built, accepted as additive: {files}"),
                ));
            } else {
                out.push(Finding::refused(
                    "d1",
                    code::D1_SCHEMA_AHEAD,
                    &binding,
                    format!(
                        "the live version applied {files} after the target was built; migrations are forward-only, so the target may not run on this schema (if each is additive, `--accept-schema-ahead {binding}`)"
                    ),
                ));
            }
        }
    }
}

pub(crate) fn evaluate(c: &Case<'_>) -> Vec<Finding> {
    let mut out = Vec::new();

    out.extend(container_rollback_notes(c.target));
    out.extend(timers::stranded_timer_notes(c.live, c.target));

    // #3562: a group is one script, so the version it goes back to must hold the
    // contexts the live one does. Another membership (a context moved into or out of
    // the group since, or a version from before groups) would take a context's code
    // out from under its traffic.
    out.extend(membership_finding(c));

    out.extend(move_version_findings(c));

    d1_findings(c, &mut out);

    // Agent state is stamped with its schema version (ADR 0545) and faults on
    // newer records.
    if c.live.classes != c.target.classes {
        let added: Vec<&String> = c
            .live
            .classes
            .iter()
            .filter(|x| !c.target.classes.contains(x))
            .collect();
        let removed: Vec<&String> = c
            .target
            .classes
            .iter()
            .filter(|x| !c.live.classes.contains(x))
            .collect();
        out.push(Finding::refused(
            "classes",
            code::CLASS_CHANGED,
            c.worker,
            format!(
                "the Durable Object classes differ (added since the target: [{}]; removed since: [{}]); Cloudflare cannot roll back across a class migration",
                added.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                removed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
            ),
        ));
    }
    let classes: BTreeSet<&String> = c.live.agents.keys().chain(c.target.agents.keys()).collect();
    for class in classes {
        match (c.live.agents.get(class), c.target.agents.get(class)) {
            (Some(_), None) | (None, Some(_)) => out.push(Finding::refused(
                "agent",
                code::AGENT_SCHEMA_OLDER,
                class.as_str(),
                "the class is declared by only one of the two versions",
            )),
            (Some(lv), Some(tv)) => {
                let floor = c.floors.get(class).copied().unwrap_or(1);
                if *tv < floor {
                    out.push(Finding::refused(
                        "agent",
                        code::AGENT_SCHEMA_OLDER,
                        class.as_str(),
                        format!("the target writes schema v{tv}, below the class's floor v{floor} (a sweep raised it; instances there have no migration path)"),
                    ));
                } else if tv < lv {
                    match c.stored.get(class) {
                        Some(Stored::None) => out.push(Finding::ok(
                            "agent",
                            class.as_str(),
                            format!("target writes v{tv}, live v{lv}, and no instance holds stored data"),
                        )),
                        Some(Stored::Present) => out.push(Finding::refused(
                            "agent",
                            code::AGENT_SCHEMA_OLDER,
                            class.as_str(),
                            format!("the target writes schema v{tv} but the live version wrote v{lv}, and stored instances exist; the target would fault on them (NewerSchema)"),
                        )),
                        Some(Stored::Unknown(why)) => out.push(Finding::refused(
                            "agent",
                            code::AGENT_SCHEMA_OLDER,
                            class.as_str(),
                            format!("the target writes schema v{tv}, live v{lv}, and whether instances hold data is not known: {why}"),
                        )),
                        None => out.push(Finding::refused(
                            "agent",
                            code::AGENT_SCHEMA_OLDER,
                            class.as_str(),
                            "stored data was not read",
                        )),
                    }
                } else {
                    out.push(Finding::ok(
                        "agent",
                        class.as_str(),
                        format!("target v{tv}, live v{lv}"),
                    ));
                }
            }
            (None, None) => {}
        }
    }

    // Storage layout (#3189): a build that writes an older layout than the live one
    // would read records in a layout it does not know. The build that has the
    // forward-compatibility guard faults `NewerLayout`; one without it zero-merges
    // the missing collections and writes wholesale, orphaning every per-entry key.
    // Either way an instance with stored data is not safe to roll back over, and
    // nothing here can tell the two builds apart, so any rollback to an older layout
    // with stored data is refused. It is a property of the whole build, so every
    // class the two share is looked at.
    if c.live.layout() > c.target.layout() {
        let (ll, tl) = (c.live.layout(), c.target.layout());
        let shared: Vec<&String> = c
            .live
            .agents
            .keys()
            .filter(|class| c.target.agents.contains_key(*class))
            .collect();
        let mut found = false;
        for class in &shared {
            found = true;
            match c.stored.get(*class) {
                Some(Stored::None) => {}
                Some(Stored::Present) => out.push(Finding::refused(
                    "layout",
                    code::LAYOUT_OLDER,
                    class.as_str(),
                    format!("the target writes storage layout {tl} but the live version wrote layout {ll}, and stored instances exist; the target cannot read them (NewerLayout), and a build without that check would orphan their entries"),
                )),
                Some(Stored::Unknown(why)) => out.push(Finding::refused(
                    "layout",
                    code::LAYOUT_OLDER,
                    class.as_str(),
                    format!("the target writes storage layout {tl}, live {ll}, and whether instances hold data is not known: {why}"),
                )),
                None => out.push(Finding::refused(
                    "layout",
                    code::LAYOUT_OLDER,
                    class.as_str(),
                    "stored data was not read",
                )),
            }
        }
        if !found
            || shared
                .iter()
                .all(|class| matches!(c.stored.get(*class), Some(Stored::None)))
        {
            out.push(Finding::ok(
                "layout",
                c.worker,
                format!("target writes layout {tl}, live {ll}, and no instance holds stored data"),
            ));
        }
    }

    // Contracts (#643, #2077): the target's records against the ledger as it
    // will stand with every selected Worker reverted.
    let mut skew = Vec::new();
    for s in contract_skews(
        &c.target.expects,
        c.after,
        |dependency: &str| c.after.worker_of(c.environment, dependency),
        c.environment,
    ) {
        skew.push(format!(
            "calls {}.{} at {} but it provides {}",
            s.dependency, s.service, s.expected, s.live
        ));
    }
    for s in callee_contract_skews(
        c.worker,
        &c.target.provides,
        c.after,
        |dependency: &str| c.after.worker_of(c.environment, dependency),
        c.environment,
    ) {
        skew.push(format!(
            "live caller `{}` stamps {}.{} at {} but the target provides {}",
            s.caller, s.dependency, s.service, s.expected, s.provided
        ));
    }
    if skew.is_empty() {
        out.push(Finding::ok(
            "contracts",
            c.worker,
            "no skew against the other live Workers",
        ));
    } else {
        out.push(Finding::refused(
            "contracts",
            code::CONTRACT_SKEW,
            c.worker,
            skew.join("; "),
        ));
    }

    // Resource ids: the target must bind what the ledger records now.
    let mut id_problems = Vec::new();
    for (binding, id) in &c.target.ids {
        match recorded_id(c.lock, c.worker, binding, c.environment) {
            Some(now) if now == *id => {}
            Some(now) => id_problems.push(format!("{binding} was {id}, the ledger records {now}")),
            None => id_problems.push(format!("{binding} ({id}) is no longer recorded")),
        }
    }
    if id_problems.is_empty() {
        out.push(Finding::ok(
            "ids",
            c.worker,
            "every bound resource is the one the ledger records",
        ));
    } else {
        out.push(Finding::refused(
            "ids",
            code::ID_UNRECORDED,
            c.worker,
            format!(
                "the target would bind a resource that has since been replaced: {}",
                id_problems.join("; ")
            ),
        ));
    }

    // Secrets changed between the target and now.
    if c.secret_changes == 0 {
        out.push(Finding::ok(
            "secrets",
            c.worker,
            "no secret change since the target",
        ));
    } else if c.accept_secret_changes {
        out.push(Finding::ok(
            "secrets",
            c.worker,
            format!(
                "{} secret change(s) since the target, accepted",
                c.secret_changes
            ),
        ));
    } else {
        out.push(Finding::refused(
            "secrets",
            code::SECRET_CHANGED,
            c.worker,
            format!(
                "{} secret change(s) since the target; a rollback may restore a secret (an edge key, say) its peers no longer accept (a `bynk migrate sweep` makes two; if only those, `--accept-secret-changes`)",
                c.secret_changes
            ),
        ));
    }
    out
}

/// The order to revert in: callers before the callees they call, so a
/// reverted callee never answers a caller still on the newer contract
/// (ADR 0648 covers the window for compatible changes). Cycles and
/// ties fall back to name order.
pub(crate) fn revert_order(
    workers: &BTreeMap<String, &Facts>,
    worker_of: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let mut remaining: BTreeSet<String> = workers.keys().cloned().collect();
    let mut order = Vec::new();
    while !remaining.is_empty() {
        let next = remaining
            .iter()
            .find(|w| {
                // Callers first: `w` is next when nothing remaining calls it.
                !remaining.iter().any(|other| {
                    other != *w
                        && workers[other]
                            .expects
                            .keys()
                            .any(|dep| worker_of(dep) == **w)
                })
            })
            .or_else(|| remaining.iter().next())
            .cloned()
            .expect("remaining is not empty");
        remaining.remove(&next);
        order.push(next);
    }
    order
}

/// A copy of the ledger (it is not `Clone`: it round-trips through TOML, as it
/// does on disk).
fn clone_lock(lock: &DeployLock) -> DeployLock {
    toml::to_string(lock)
        .ok()
        .and_then(|text| toml::from_str::<DeployLock>(&text).ok())
        .unwrap_or_default()
}

/// A copy of `lock` with `target`'s contract records standing for `worker`.
fn with_target_contracts(
    lock: &DeployLock,
    environment: &str,
    worker: &str,
    target: &Facts,
) -> DeployLock {
    let mut copy = clone_lock(lock);
    apply_target(&mut copy, environment, worker, target);
    copy
}

/// What a reverted Worker's ledger entry says: the contracts of the version
/// now live. Ids, queues and tombstones are untouched, and so are a group Worker's contexts, its
/// script name and its service owners (#5085).
fn apply_target(lock: &mut DeployLock, environment: &str, worker: &str, target: &Facts) {
    lock.record_reverted(environment, worker, target.provides.clone());
    lock.record_expects(environment, worker, target.expects.clone());
    lock.record_foreign(environment, worker, target.foreign.clone());
    // #5049, #5052: and how that version was built, from its facts: a version with none recorded
    // leaves the Worker's record with none, not the rolled-back version's.
    lock.record_built(environment, worker, &super::facts::Built::of_facts(target));
}

/// `bynk revert`'s options.
#[derive(Debug, Clone, Default)]
pub struct RevertOptions {
    pub environment: String,
    /// One context (dotted name or Worker directory); the whole project when
    /// `None`.
    pub context: Option<String>,
    /// #3562: `context` was given as `--worker NAME`, a Worker directory (a group's
    /// key) and not a context's name.
    pub by_worker: bool,
    /// A Cloudflare version id to go back to instead of the previous upload.
    pub to: Option<String>,
    pub dry_run: bool,
    pub json: bool,
    pub yes: bool,
    /// D1 bindings whose newer migrations the operator asserts are additive.
    pub accept_schema_ahead: Vec<String>,
    /// Accept secret changes between the target and now.
    pub accept_secret_changes: bool,
    /// #5133: revert every Worker, even when a gradual deployment is open. Without it, a revert
    /// with a split open touches only the Workers that have one.
    pub all: bool,
}

/// One Worker's planned revert.
#[derive(Debug, Serialize)]
pub(crate) struct WorkerPlan {
    pub(crate) worker: String,
    pub(crate) script: String,
    pub(crate) live_version: String,
    pub(crate) target_version: String,
    pub(crate) checks: Vec<Finding>,
    pub(crate) ok: bool,
    /// Whether the revert changes this Worker's entry in `bynk.deploy.lock`.
    pub(crate) lock_changes: bool,
}

/// The plan `bynk revert --dry-run --format json` prints.
#[derive(Debug, Serialize)]
pub(crate) struct RevertPlan {
    pub(crate) version: u32,
    pub(crate) environment: String,
    /// In the order they would be reverted.
    pub(crate) workers: Vec<WorkerPlan>,
    pub(crate) ok: bool,
    /// What to know before confirming: today, that a whole-project revert
    /// steps every Worker back, whatever the last release touched.
    pub(crate) notes: Vec<String>,
    /// #5133: the splits it would end, read from the account (`state: "would_revert"`); omitted
    /// when there are none, so a project with no split sees the document it always saw.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) splits: Vec<crate::deploy::plan::PlanSplit>,
}

impl RevertPlan {
    /// The plan as `bynk revert` prints it, plain.
    #[cfg(test)]
    pub(crate) fn render_short(&self) -> String {
        self.render(false)
    }

    /// [`Self::render_short`], coloured when `colour` is on: each Worker's
    /// heading bold, a check's `ok` green and `refused` red, a `warning:` amber
    /// and a `note:` blue, and the verdict green or red.
    pub(crate) fn render(&self, colour: bool) -> String {
        use bynk_driver::colour::{Style, paint};
        let mut out = String::new();
        for w in &self.workers {
            let heading = format!(
                "revert {} (env {}): {} -> {}",
                w.worker, self.environment, w.live_version, w.target_version
            );
            out.push_str(&format!("{}\n", paint(colour, Style::Bold, &heading)));
            for f in &w.checks {
                let mark = if f.is_refusal() {
                    paint(colour, Style::Red, "refused")
                } else {
                    paint(colour, Style::Green, "ok")
                };
                let detail = match f.detail.strip_prefix("warning:") {
                    Some(rest) => format!("{}{rest}", paint(colour, Style::Amber, "warning:")),
                    None => f.detail.clone(),
                };
                // A refusal names its registered code, as the JSON does and as other refusals print
                // theirs (`bynk.split.open: …`), so the docs and a script can match on it (#5393).
                let detail = match f.code {
                    Some(code) if f.is_refusal() => format!("{code}: {detail}"),
                    _ => detail,
                };
                out.push_str(&format!(
                    "  {:<9} {:<14} {mark}: {detail}\n",
                    f.check, f.subject
                ));
            }
            if w.ok {
                out.push_str(if w.lock_changes {
                    "  bynk.deploy.lock: this Worker's contract records change; commit it afterwards\n"
                } else {
                    "  bynk.deploy.lock: unchanged\n"
                });
            }
        }
        for note in &self.notes {
            out.push_str(&format!("{} {note}\n", paint(colour, Style::Blue, "note:")));
        }
        out.push_str(&if self.ok {
            paint(colour, Style::Green, "Every check passed.")
        } else {
            paint(colour, Style::Red, "Refused: nothing was changed.")
        });
        out.push('\n');
        out
    }
}

/// A plan with what executing it needs: each Worker's position in its
/// history and the target's facts.
pub(crate) struct Planned {
    pub(crate) plan: RevertPlan,
    pub(crate) located: BTreeMap<String, Located>,
    pub(crate) targets: BTreeMap<String, Facts>,
    /// #5133: the Workers whose split the account shows, which go back to their stable.
    pub(crate) splits: BTreeMap<String, split::SplitFound>,
    /// #5133: the Workers whose split was already reverted on the account, with only the ledger's
    /// record left to remove.
    pub(crate) settled: BTreeSet<String>,
}

/// What one Worker's account reads found: where it sits in its history, the two versions' facts,
/// the split on the account if there is one, and whether the ledger records one the account
/// does not have.
struct Found {
    located: Located,
    live: Option<Facts>,
    target: Option<Facts>,
    split: Option<split::SplitFound>,
    stale: bool,
    /// The revert of a recorded split already landed (the stable alone, by Bynk's own `versions
    /// deploy`) and only its record is left: nothing to put back.
    settled: bool,
}

/// D11(a): an entry made before any candidate was uploaded (it records the stable and what the
/// split adds to `bynk.contracts.lock`) changed nothing on the account, so there is nothing to put
/// back: only the record goes, and the lock entries with it. It is settled like a revert that
/// already landed, never a rollback of the stable. `None` for any other record.
fn pending_split_found(
    recorded: Option<&crate::deploy::ledger::SplitRecord>,
    newest: Option<&Deployment>,
) -> Option<Found> {
    let (record, newest) = (recorded?, newest?);
    record.is_pending().then(|| Found {
        located: Located {
            live_version: record.stable.clone(),
            live_deployment: newest.id.clone(),
            live_code_created: newest.created_on.clone(),
            target_version: record.stable.clone(),
            secret_changes: 0,
        },
        live: None,
        target: None,
        split: None,
        stale: false,
        settled: true,
    })
}

/// Build the plan: locate, read facts, gather what the checks need, evaluate.
pub(crate) fn plan(
    api: &dyn Account,
    lock: &DeployLock,
    floors: &BTreeMap<String, i64>,
    workers: &[String],
    opts: &RevertOptions,
    now: std::time::SystemTime,
) -> Result<Planned, String> {
    let environment = opts.environment.as_str();
    let mut located = BTreeMap::new();
    let mut live_facts = BTreeMap::new();
    let mut target_facts = BTreeMap::new();
    let mut early: BTreeMap<String, Vec<Finding>> = BTreeMap::new();
    let mut splits: BTreeMap<String, split::SplitFound> = BTreeMap::new();
    let mut stale: BTreeSet<String> = BTreeSet::new();
    let mut settled: BTreeSet<String> = BTreeSet::new();
    for worker in workers {
        // #3565: a Worker of a move under way is refused without reading the account.
        if let Some(finding) = move_open_finding(lock, environment, worker) {
            early.insert(worker.clone(), vec![finding]);
            continue;
        }
        // D11(c): a callee a split caller is pinned to is reverted after that caller.
        if let Some(finding) = split_pinned_finding(lock, environment, worker, workers) {
            early.insert(worker.clone(), vec![finding]);
            continue;
        }
        let script = deployed_worker_name(environment, &lock.script_of(environment, worker));
        // Anything that cannot be read or placed for one Worker is that
        // Worker's refusal, not the run's error.
        let outcome = (|| -> Result<Found, String> {
            let deployments = api
                .deployments(&script)
                .map_err(|e| format!("could not read the deployments: {e}"))?;
            // #5133: a split on the account goes back to its stable.
            let recorded = lock.splits(environment).get(worker);
            if let Some(found) = pending_split_found(recorded, deployments.first()) {
                return Ok(found);
            }
            let split = split::locate_split(&deployments, recorded, worker, environment)?;
            // A secret change after the revert's own `versions deploy` does not hide it: the
            // newest deployment that is not a secret change is the one to match, while the newest
            // of all is what `execute` re-reads before writing.
            if split.is_none()
                && let (Some(record), Some(newest)) = (recorded, deployments.first())
                && let Some(code) = deployments.iter().find(|d| !d.is_secret())
                && code.message.as_deref() == Some(REVERT_MESSAGE)
                && code.sole_version() == Some(record.stable.as_str())
            {
                return Ok(Found {
                    located: Located {
                        live_version: record.candidate.clone(),
                        live_deployment: newest.id.clone(),
                        live_code_created: code.created_on.clone(),
                        target_version: record.stable.clone(),
                        secret_changes: 0,
                    },
                    live: None,
                    target: None,
                    split: None,
                    stale: false,
                    settled: true,
                });
            }
            let loc = match &split {
                Some(found) => {
                    if let Some(to) = opts.to.as_deref().filter(|to| *to != found.stable) {
                        return Err(format!(
                            "this Worker is split: it goes back to its stable `{}`, not `{to}`; revert the split first, or promote it",
                            found.stable
                        ));
                    }
                    found.located.clone()
                }
                None => locate(&deployments, opts.to.as_deref(), &|version| {
                    api.version_created(&script, version)
                        .map_err(|e| format!("could not read version `{version}`: {e}"))
                })?,
            };
            let read = |version: &str| -> Result<Option<Facts>, String> {
                Ok(api
                    .version_facts(&script, version)
                    .map_err(|e| format!("could not read version `{version}`: {e}"))?
                    .and_then(|t| Facts::decode(&t)))
            };
            let live = read(&loc.live_version)?;
            let target = read(&loc.target_version)?;
            let stale = recorded.is_some() && split.is_none();
            Ok(Found {
                located: loc,
                live,
                target,
                split,
                stale,
                settled: false,
            })
        })();
        let (loc, live, target) = match outcome {
            Ok(found) if found.settled => {
                // #5133: the revert of this split landed and its record did not. D11(a): or the split
                // never uploaded anything (its entry only records what it adds to the contracts
                // lock), so nothing on the account changes either way.
                let never_uploaded = lock
                    .splits(environment)
                    .get(worker)
                    .is_some_and(|record| record.is_pending());
                early.insert(
                    worker.clone(),
                    vec![Finding::ok(
                        "split",
                        worker.as_str(),
                        if never_uploaded {
                            "this split uploaded nothing (its entry only records what it adds to bynk.contracts.lock); nothing on the account changes, and its ledger record and the lock entries it added are removed"
                        } else {
                            "the revert of this split already landed (the stable is the only version); only the ledger's record of it is removed"
                        },
                    )],
                );
                settled.insert(worker.clone());
                located.insert(worker.clone(), found.located);
                continue;
            }
            Ok(found) => {
                if let Some(split) = found.split {
                    splits.insert(worker.clone(), split);
                }
                if found.stale {
                    stale.insert(worker.clone());
                }
                (found.located, found.live, found.target)
            }
            Err(why) => {
                early.insert(
                    worker.clone(),
                    vec![Finding::refused(
                        "history",
                        code::HISTORY_UNPLACEABLE,
                        worker.as_str(),
                        why,
                    )],
                );
                continue;
            }
        };
        match (live, target) {
            (Some(l), Some(t)) => {
                live_facts.insert(worker.clone(), l);
                target_facts.insert(worker.clone(), t);
            }
            (l, t) => {
                let mut findings = Vec::new();
                if l.is_none() {
                    findings.push(Finding::refused(
                        "facts",
                        code::FACTS_MISSING,
                        &loc.live_version,
                        "the live version records no deploy facts (it predates `bynk revert`, or its record did not fit); redeploy the previous tag instead",
                    ));
                }
                if t.is_none() {
                    findings.push(Finding::refused(
                        "facts",
                        code::FACTS_MISSING,
                        &loc.target_version,
                        "the target version records no deploy facts (it predates `bynk revert`, or its record did not fit); redeploy its tag instead",
                    ));
                }
                early.insert(worker.clone(), findings);
            }
        }
        located.insert(worker.clone(), loc);
    }

    // The ledger as it will stand once every selected Worker is reverted. A split Worker goes back
    // to the version its record already describes, so only its split entry goes (#5133).
    let mut after = clone_lock(lock);
    for (worker, target) in &target_facts {
        if !splits.contains_key(worker) {
            apply_target(&mut after, environment, worker, target);
        }
    }
    for worker in splits.keys().chain(stale.iter()).chain(settled.iter()) {
        after.remove_split(environment, worker);
    }

    let accepted: BTreeSet<String> = opts.accept_schema_ahead.iter().cloned().collect();
    let mut plans: BTreeMap<String, WorkerPlan> = BTreeMap::new();
    for worker in workers {
        let loc = located.get(worker);
        let script = deployed_worker_name(environment, &lock.script_of(environment, worker));
        let (checks, lock_changes) = match (loc, live_facts.get(worker), target_facts.get(worker)) {
            (Some(loc), Some(live), Some(target)) => {
                let mut applied = BTreeMap::new();
                for binding in databases_to_read(live, target) {
                    let result = match live.ids.get(&binding).or_else(|| target.ids.get(&binding)) {
                        Some(id) => api.applied_migrations(id).map_err(|e| e.to_string()),
                        None => Err("no database id is recorded for it".to_string()),
                    };
                    applied.insert(binding, result);
                }
                // An unreadable time cannot show the live code is old enough
                // for an empty listing to count, so it reads as just deployed.
                let inside_margin = instant(&loc.live_code_created)
                    .map(std::time::SystemTime::from)
                    .and_then(|settled| now.duration_since(settled).ok())
                    .map(|age| age < SETTLING_MARGIN)
                    .unwrap_or(true);
                let mut stored = BTreeMap::new();
                for class in classes_to_probe(live, target) {
                    let agent = class.rsplit_once('.').map_or(class.as_str(), |(_, a)| a);
                    let state = match api.has_stored_data(&script, agent) {
                        Ok(true) => Stored::Present,
                        Ok(false) if inside_margin => Stored::Unknown(
                            "the live code was deployed less than 30 minutes ago, and Cloudflare's objects listing lags a write by minutes".into(),
                        ),
                        Ok(false) => Stored::None,
                        Err(e) => Stored::Unknown(e.to_string()),
                    };
                    stored.insert(class, state);
                }
                let checks = evaluate(&Case {
                    worker,
                    environment,
                    live,
                    target,
                    applied: &applied,
                    stored: &stored,
                    floors,
                    after: &after,
                    lock,
                    secret_changes: loc.secret_changes,
                    accept_schema_ahead: &accepted,
                    accept_secret_changes: opts.accept_secret_changes,
                });
                let scratch = with_target_contracts(lock, environment, worker, target);
                let changed = toml::to_string(&scratch).ok() != toml::to_string(lock).ok();
                // Ending a split changes the ledger whatever the contracts say.
                let changed = changed || splits.contains_key(worker) || stale.contains(worker);
                (checks, changed)
            }
            _ => (early.remove(worker).unwrap_or_default(), false),
        };
        let ok = !checks.is_empty() && checks.iter().all(|f| !f.is_refusal());
        plans.insert(
            worker.clone(),
            WorkerPlan {
                worker: worker.clone(),
                script,
                live_version: loc.map(|l| l.live_version.clone()).unwrap_or_default(),
                target_version: loc.map(|l| l.target_version.clone()).unwrap_or_default(),
                checks,
                ok,
                lock_changes,
            },
        );
    }
    let order = revert_order(
        &target_facts
            .iter()
            .map(|(w, f)| (w.clone(), f))
            .collect::<BTreeMap<_, _>>(),
        &|dependency: &str| lock.worker_of(environment, dependency),
    );
    let mut ordered: Vec<WorkerPlan> = Vec::new();
    for w in order {
        if let Some(p) = plans.remove(&w) {
            ordered.push(p);
        }
    }
    // Workers with no facts have no place in the call graph: list them last.
    ordered.extend(plans.into_values());
    let ok = ordered.iter().all(|w| w.ok);
    let split_entries = split_entries(lock, environment, &splits);
    let notes = plan_notes(lock, opts, (workers.len(), &splits, &stale));
    Ok(Planned {
        plan: RevertPlan {
            version: 1,
            environment: environment.to_string(),
            splits: split_entries,
            notes,
            workers: ordered,
            ok,
        },
        located,
        targets: target_facts,
        splits,
        settled,
    })
}

/// #5133: the `would_revert` entry of each split Worker, read from the account.
fn split_entries(
    lock: &DeployLock,
    environment: &str,
    splits: &BTreeMap<String, split::SplitFound>,
) -> Vec<crate::deploy::plan::PlanSplit> {
    splits
        .iter()
        .map(|(worker, found)| {
            let members = lock.members_of(environment, worker);
            let contexts = if members.is_empty() {
                vec![bynk_project::paths::context_of_worker_dir(worker)]
            } else {
                members.to_vec()
            };
            crate::deploy::plan::PlanSplit::would_revert(
                (
                    deployed_worker_name(environment, &lock.script_of(environment, worker)),
                    contexts,
                ),
                (found.stable.clone(), found.candidate.clone()),
                (found.percentage, found.ledger_agrees),
            )
        })
        .collect()
}

/// What to know before confirming: how a whole-project revert steps the Workers back (and which of
/// them have a split, #5133), and each ledger split the account no longer has.
fn plan_notes(
    lock: &DeployLock,
    opts: &RevertOptions,
    (selected, splits, stale): (
        usize,
        &BTreeMap<String, split::SplitFound>,
        &BTreeSet<String>,
    ),
) -> Vec<String> {
    let mut notes = Vec::new();
    if selected > 1 && opts.context.is_none() {
        notes.push(if splits.is_empty() && lock.splits(&opts.environment).is_empty() {
            "Every Worker goes back to its own previous deployment, whatever the last release touched. If the last release changed one context, revert just that one with `--context`.".to_string()
        } else {
            "Each selected Worker goes back: one with a gradual deployment to its stable, the others to their own previous deployment, whatever the last release touched. To revert just one, use `--context`.".to_string()
        });
    }
    for worker in stale {
        notes.push(format!(
            "`{worker}`: the ledger records a split the account no longer has (it was ended outside `bynk`); it is reverted as an ordinary Worker, which rolls its code back to the previous deployment, and the stale record is removed. To clear only the record, leave the code as it is: `{}`",
            forget_split::command(worker, &opts.environment)
        ));
    }
    notes
}

/// Why an execution stopped.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stopped {
    /// A Worker's live deployment changed after the plan was made.
    Moved(String),
    /// The rollback failed.
    Failed(String),
    /// The ledger could not be written after a rollback landed.
    Unrecorded(String),
}

/// Roll each planned Worker back, in plan order, recording each one in the
/// ledger as it lands. Re-reads every Worker's live deployment first and
/// refuses if it is no longer the one the plan was made against.
pub(crate) fn execute(
    api: &dyn Account,
    planned: &Planned,
    lock: &mut DeployLock,
    lock_path: &Path,
    environment: &str,
    done: &mut Vec<String>,
) -> Result<(), Stopped> {
    let (plan, located, targets) = (&planned.plan, &planned.located, &planned.targets);
    for w in &plan.workers {
        let loc = &located[&w.worker];
        let current = api.deployments(&w.script).map_err(|e| {
            Stopped::Failed(format!(
                "could not re-read `{}`'s deployments: {e}",
                w.script
            ))
        })?;
        // The newest deployment of any trigger, not only the newest code
        // deployment: a secret change made since the plan (a concurrent sweep,
        // say) would otherwise be undone by the rollback without a word.
        if current.first().map(|d| d.id.as_str()) != Some(loc.live_deployment.as_str()) {
            return Err(Stopped::Moved(w.script.clone()));
        }
        let is_split = planned.splits.contains_key(&w.worker);
        let is_settled = planned.settled.contains(&w.worker);
        if is_settled {
            // Already on the account: only the record is left.
        } else if is_split {
            // #5133: the stable alone, by `versions deploy`, not a rollback (§8.2).
            api.deploy_version(&w.script, &w.target_version)
                .map_err(|e| {
                    Stopped::Failed(format!(
                        "putting `{}` back to its stable failed: {e}",
                        w.script
                    ))
                })?;
        } else {
            api.rollback(&w.script, &w.target_version)
                .map_err(|e| Stopped::Failed(format!("rolling `{}` back failed: {e}", w.script)))?;
        }
        done.push(w.worker.clone());
        // A split Worker's record already describes the stable: only the split entry goes.
        if !is_split && !is_settled {
            apply_target(lock, environment, &w.worker, &targets[&w.worker]);
        }
        lock.remove_split(environment, &w.worker);
        write_lock(lock_path, lock)
            .map_err(|e| Stopped::Unrecorded(format!("`{}`: {e}", w.script)))?;
    }
    Ok(())
}

/// Cloudflare as the live revert sees it.
pub(crate) struct LiveAccount<'a> {
    pub(crate) rest: Rest,
    /// `wrangler rollback`.
    pub(crate) api: &'a dyn CloudflareApi,
}

/// A Worker's deployments, newest first, as many as Cloudflare lists (read over REST only, so
/// `bynk deploy --dry-run` can read them too, #4681).
pub(crate) fn rest_deployments(
    rest: &Rest,
    script: &str,
) -> Result<Vec<Deployment>, CloudflareError> {
    let mut out = Vec::new();
    crate::cloudflare::paging::Numbered::capped(20).follow(
        |page| -> Result<_, CloudflareError> {
            let body = rest.get(&format!(
                "/workers/scripts/{script}/deployments?per_page=50&page={page}"
            ))?;
            let items = body["result"]["deployments"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let n = items.len();
            for d in items {
                out.push(Deployment {
                    id: d["id"].as_str().unwrap_or_default().to_string(),
                    created_on: d["created_on"].as_str().unwrap_or_default().to_string(),
                    trigger: d["annotations"]["workers/triggered_by"]
                        .as_str()
                        .map(str::to_string),
                    message: d["annotations"]["workers/message"]
                        .as_str()
                        .map(str::to_string),
                    versions: d["versions"]
                        .as_array()
                        .map(|vs| {
                            vs.iter()
                                .filter_map(|v| {
                                    Some((
                                        v["version_id"].as_str()?.to_string(),
                                        v["percentage"].as_f64()?.round() as u32,
                                    ))
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                });
            }
            Ok(crate::cloudflare::paging::Page::of(&body, n))
        },
    )?;
    Ok(out)
}

/// The text of a version's [`FACTS_VAR`] variable, `None` when it has none (over REST only).
pub(crate) fn rest_version_facts(
    rest: &Rest,
    script: &str,
    version: &str,
) -> Result<Option<String>, CloudflareError> {
    let body = rest.get(&format!("/workers/scripts/{script}/versions/{version}"))?;
    let bindings = body["result"]["resources"]["bindings"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    Ok(bindings
        .iter()
        .find(|b| b["name"].as_str() == Some(FACTS_VAR))
        .and_then(|b| b["text"].as_str())
        .map(str::to_string))
}

/// When a version was uploaded (RFC 3339), `None` when Cloudflare does not say (over REST only).
fn rest_version_created(
    rest: &Rest,
    script: &str,
    version: &str,
) -> Result<Option<String>, CloudflareError> {
    let body = rest.get(&format!("/workers/scripts/{script}/versions/{version}"))?;
    Ok(body["result"]["metadata"]["created_on"]
        .as_str()
        .map(str::to_string))
}

/// The migration files a D1 database has applied, in order (over REST only; `bynk deploy
/// --dry-run` reads them too, for the gradual deployment checks).
pub(crate) fn rest_applied_migrations(
    rest: &Rest,
    database_id: &str,
) -> Result<Vec<String>, CloudflareError> {
    let body = rest
        .post(
            &format!("/d1/database/{database_id}/query"),
            &serde_json::json!({ "sql": "SELECT name FROM d1_migrations ORDER BY id" }),
            // A `SELECT`: sent again, it reads the same.
            crate::cloudflare::Idempotent::Yes,
        )
        .map_err(|e| -> CloudflareError {
            if e.message_mentions("no such table") {
                "the database has no `d1_migrations` table: no migration has been applied to it yet, or it records them under another name; Bynk reads the default table, so this is refused rather than assumed empty".into()
            } else {
                e.into()
            }
        })?;
    Ok(body["result"][0]["results"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

impl Account for LiveAccount<'_> {
    fn deployments(&self, script: &str) -> Result<Vec<Deployment>, CloudflareError> {
        rest_deployments(&self.rest, script)
    }

    fn version_facts(
        &self,
        script: &str,
        version: &str,
    ) -> Result<Option<String>, CloudflareError> {
        rest_version_facts(&self.rest, script, version)
    }

    fn version_created(
        &self,
        script: &str,
        version: &str,
    ) -> Result<Option<String>, CloudflareError> {
        rest_version_created(&self.rest, script, version)
    }

    fn applied_migrations(&self, database_id: &str) -> Result<Vec<String>, CloudflareError> {
        rest_applied_migrations(&self.rest, database_id)
    }

    fn has_stored_data(&self, script: &str, class: &str) -> Result<bool, CloudflareError> {
        let namespaces = self.rest.namespaces()?;
        match namespaces
            .iter()
            .find(|n| n.script == script && n.class == class)
        {
            // No namespace: the class has never stored anything there.
            None => Ok(false),
            Some(ns) => Ok(!self.rest.stored_objects(&ns.id)?.is_empty()),
        }
    }

    fn rollback(&self, script: &str, version: &str) -> Result<(), CloudflareError> {
        // What wrangler wrote to stderr: `rollback` reports there alone.
        self.api
            .rollback(script, version)
            .map_err(|e| CloudflareError::Other(e.stderr_only()))
    }

    fn deploy_version(&self, script: &str, version: &str) -> Result<(), CloudflareError> {
        self.api
            .versions_deploy(script, &[(version, 100)], REVERT_MESSAGE)
            .map_err(|e| CloudflareError::Other(e.stderr_only()))
    }
}

/// The message on the deployment that puts a split Worker back to its stable, as `wrangler
/// rollback` is given the same one.
const REVERT_MESSAGE: &str = "bynk revert";

/// `bynk revert`.
pub fn revert(root: &Path, opts: &RevertOptions) -> ExitCode {
    match revert_run(root, opts) {
        Ok(code) => code,
        Err(message) => {
            emsg!("bynk: error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// The one Worker `--context` or `--worker` names (#3562). A group is one script,
/// so it reverts as a unit and a member cannot be reverted alone: naming one says
/// which Worker holds it.
fn select_worker(
    lock: &DeployLock,
    deployed: &[String],
    name: &str,
    opts: &RevertOptions,
) -> Result<String, String> {
    let environment = opts.environment.as_str();
    let not_recorded =
        || format!("`{name}` is not recorded as deployed in environment `{environment}`");
    if opts.by_worker {
        return deployed
            .iter()
            .find(|worker| *worker == name)
            .cloned()
            .ok_or_else(not_recorded);
    }
    let holder = lock.worker_of(environment, name);
    let dashed = name.replace('.', "-");
    if holder != dashed {
        return Err(format!(
            "context `{name}` is in Worker `{holder}`, which reverts as a unit: use `--worker {holder}`"
        ));
    }
    if deployed.contains(&dashed) {
        Ok(dashed)
    } else {
        Err(not_recorded())
    }
}

/// #5133: which of `workers` a revert with no `--context` and no `--all` touches. With a split open
/// in the environment: only the Workers that have one, the rest skipped. Otherwise all of them.
fn split_selection(
    lock: &DeployLock,
    environment: &str,
    workers: Vec<String>,
) -> (Vec<String>, Vec<String>) {
    let open = lock.splits(environment);
    if open.is_empty() {
        return (workers, Vec::new());
    }
    workers.into_iter().partition(|w| open.contains_key(w))
}

/// The note that says a revert went to the split Workers only, naming what it left alone.
fn split_selection_note(selected: &[String], skipped: &[String]) -> String {
    let list = |names: &[String]| {
        names
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "a gradual deployment is open, so only the Workers that have one go back ({}); skipped {}: `--all` reverts them too",
        list(selected),
        list(skipped)
    )
}

fn revert_run(root: &Path, opts: &RevertOptions) -> Result<ExitCode, String> {
    if opts.to.is_some() && opts.context.is_none() {
        return Err(
            "`--to` names one Worker's version, so it needs `--context` or `--worker`".to_string(),
        );
    }
    let lock_path = root.join(LOCK_FILE);
    let mut lock = read_lock(&lock_path)?;
    let mut workers = lock.deployed_workers(&opts.environment);
    let mut skipped = Vec::new();
    if let Some(name) = &opts.context {
        workers = vec![select_worker(&lock, &workers, name, opts)?];
    } else if !opts.all {
        // #5133 (§8.2, D7): with a split open, a revert touches only the Workers that have one.
        let (split, others) = split_selection(&lock, &opts.environment, workers);
        skipped = others;
        workers = split;
    }
    if workers.is_empty() {
        return Err(format!(
            "bynk.deploy.lock records no deployed Worker in environment `{}`",
            opts.environment
        ));
    }
    let floors = schema_floors(root);
    let rest = match crate::cloudflare::rest::for_purpose(
        "revert",
        crate::migrate::SWEEP_TOKEN_NEEDS,
    ) {
        Ok(rest) => rest,
        Err(CloudflareError::Credentials(missing)) => {
            let message = format!(
                "{missing}; a revert also reads D1 migrations, so the token needs D1 read access"
            );
            // #3797: a client that asked for JSON gets the error as data, beside the stderr line.
            if opts.json
                && let Some(unset) = crate::cloudflare::rest::missing_credentials()
            {
                println!("{}", unset.error_document(&message));
            }
            return Err(message);
        }
        Err(other) => return Err(other.to_string()),
    };
    let probe = probe::detect(
        &probe::SystemToolbox,
        "wrangler",
        probe::DetectOpts {
            project_root: Some(root),
            allow_npx: true,
            manager: Some(bynk_driver::npm_install::system_tool_manager(root)),
        },
    );
    let api = crate::cloudflare::Account::new(Wrangler::new(&probe.provenance, root));
    let account = LiveAccount { rest, api: &api };
    let mut planned = plan(
        &account,
        &lock,
        &floors,
        &workers,
        opts,
        std::time::SystemTime::now(),
    )?;
    if !skipped.is_empty() {
        planned
            .plan
            .notes
            .push(split_selection_note(&workers, &skipped));
    }
    if opts.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&planned.plan).map_err(|e| e.to_string())?
        );
    } else {
        print!("{}", planned.plan.render(bynk_driver::colour::stdout()));
    }
    if !planned.plan.ok {
        return Ok(ExitCode::FAILURE);
    }
    if opts.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    if !confirm_revert(opts.yes) {
        return Ok(ExitCode::FAILURE);
    }
    let before = toml::to_string(&lock).ok();
    // D11(a): what each split Worker's split added to `bynk.contracts.lock`, read before its entry goes.
    let added = crate::deploy::split_accepts::recorded_by_worker(
        &lock,
        &opts.environment,
        planned.plan.workers.iter().map(|w| w.worker.as_str()),
    );
    let mut done = Vec::new();
    let executed = execute(
        &account,
        &planned,
        &mut lock,
        &lock_path,
        &opts.environment,
        &mut done,
    );
    for line in crate::deploy::split_accepts::release(root, &lock, &opts.environment, &added) {
        emsg!("bynk: note: {line}");
    }
    match executed {
        Ok(()) => {
            eprintln!(
                "bynk: reverted {} Worker(s): {}",
                done.len(),
                done.join(", ")
            );
            if toml::to_string(&lock).ok() != before {
                emsg!("bynk: note: bynk.deploy.lock changed; commit it");
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(stop) => {
            if !done.is_empty() {
                emsg!("bynk: already reverted: {}", done.join(", "));
            }
            Err(match stop {
                Stopped::Moved(script) => format!(
                    "`{script}` was deployed after the plan was made; nothing further was changed. Plan again."
                ),
                Stopped::Failed(m) => m,
                Stopped::Unrecorded(m) => unrecorded_message(&m, &planned, &done),
            })
        }
    }
}

/// What a failed ledger write after a landed revert says. For a split Worker the revert was a
/// `versions deploy` and the contracts the ledger records still describe the stable: what is
/// stale is the split record, which a re-run clears.
fn unrecorded_message(m: &str, planned: &Planned, done: &[String]) -> String {
    if done.last().is_some_and(|w| planned.splits.contains_key(w)) {
        format!(
            "the stable is live again (a `versions deploy` landed) but bynk.deploy.lock could not be written ({m}); its record of the split is stale. Run `bynk revert` again: it sees its own deployment and removes the record"
        )
    } else {
        format!(
            "the rollback landed but bynk.deploy.lock could not be written ({m}); the contracts it records for the reverted Workers are now stale"
        )
    }
}

/// Each agent class's floor in the checkout's `bynk.schema.lock`; empty
/// without one.
fn schema_floors(root: &Path) -> BTreeMap<String, i64> {
    let Ok(existing) = bynk_driver::schema_lock::read(root) else {
        return BTreeMap::new();
    };
    let Ok(registry) = bynk_project::schema_registry::parse(existing.as_deref(), root) else {
        return BTreeMap::new();
    };
    registry
        .agents()
        .map(|(class, entry)| (class.clone(), entry.floor))
        .collect()
}

fn confirm_revert(yes: bool) -> bool {
    if yes {
        return true;
    }
    if !io::stdin().is_terminal() {
        emsg!(
            "bynk: error: refusing to change Cloudflare in a non-interactive session without --yes"
        );
        return false;
    }
    eprint!("Revert? [y/N] ");
    let _ = io::stderr().flush();
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// [`super::locate`] where Cloudflare gives no version's upload time.
    fn locate(deployments: &[Deployment], to: Option<&str>) -> Result<Located, String> {
        super::locate(deployments, to, &|_| Ok(None))
    }

    fn dep(id: &str, trigger: &str, version: &str) -> Deployment {
        Deployment {
            id: id.into(),
            created_on: "2026-01-01T00:00:00Z".into(),
            trigger: Some(trigger.into()),
            message: None,
            versions: vec![(version.into(), 100)],
        }
    }

    #[test]
    fn the_target_is_what_was_live_just_before_the_live_upload() {
        let h = [
            dep("d3", "upload", "v3"),
            dep("d2", "upload", "v2"),
            dep("d1", "upload", "v1"),
        ];
        let l = locate(&h, None).unwrap();
        assert_eq!(
            (l.live_version.as_str(), l.target_version.as_str()),
            ("v3", "v2")
        );
        assert_eq!(l.secret_changes, 0);
    }

    #[test]
    fn a_secret_rotation_between_the_uploads_is_kept_not_rolled_back() {
        // Newest first: upload v3, secret v2s, upload v2. What was live before the
        // bad v3 is v2s (v2's code with the rotated secret), not v2.
        let h = [
            dep("d3", "upload", "v3"),
            dep("d2s", "secret", "v2s"),
            dep("d2", "upload", "v2"),
        ];
        let l = locate(&h, None).unwrap();
        assert_eq!(l.target_version, "v2s");
        assert_eq!(l.secret_changes, 0, "no secret changed after the target");
    }

    #[test]
    fn a_second_revert_goes_back_past_the_live_upload_not_to_the_bad_release() {
        // After reverting v3 -> v2 the list reads rollback->v2, upload v3, v2, v1.
        let h = [
            dep("d4", "rollback", "v2"),
            dep("d3", "upload", "v3"),
            dep("d2", "upload", "v2"),
            dep("d1", "upload", "v1"),
        ];
        let l = locate(&h, None).unwrap();
        assert_eq!(l.live_version, "v2");
        assert_eq!(l.target_version, "v1", "never back to the bad v3");
    }

    #[test]
    fn a_rollback_as_cloudflare_reports_it_is_not_taken_for_an_upload() {
        // #3112: a real `wrangler rollback` lists as `workers/triggered_by:
        // "deployment"`. Read as an upload, the second revert went to the bad
        // release (v2) instead of finding the rollback's own upload (v1).
        let h = [
            dep("d3", "deployment", "v1"),
            dep("d2", "upload", "v2"),
            dep("d1", "upload", "v1"),
        ];
        let l = locate(&h, None);
        assert!(
            l.unwrap_err().contains("no earlier deployment"),
            "v1 is the first upload; nothing precedes it"
        );
    }

    #[test]
    fn an_earlier_rollback_before_the_live_upload_is_what_was_live() {
        // upload v1, upload v2 (bad), rollback->v1, upload v3: before v3 was v1.
        let h = [
            dep("d4", "upload", "v3"),
            dep("d3", "rollback", "v1"),
            dep("d2", "upload", "v2"),
            dep("d1", "upload", "v1"),
        ];
        assert_eq!(locate(&h, None).unwrap().target_version, "v1");
    }

    #[test]
    fn secret_changes_after_the_live_upload_are_counted_and_not_the_live_code() {
        let h = [
            dep("d4", "secret", "v3s2"),
            dep("d3", "secret", "v3s1"),
            dep("d2", "upload", "v3"),
            dep("d1", "upload", "v2"),
        ];
        let l = locate(&h, None).unwrap();
        assert_eq!(
            l.live_version, "v3s2",
            "the newest version's facts describe what is live"
        );
        assert_eq!(l.live_deployment, "d4");
        assert_eq!(l.target_version, "v2");
        assert_eq!(l.secret_changes, 2);
    }

    #[test]
    fn a_gradual_deployment_or_missing_history_is_refused() {
        let mut split = dep("d2", "upload", "v2");
        split.versions = vec![("v2".into(), 50), ("v1".into(), 50)];
        assert!(
            locate(&[split, dep("d1", "upload", "v1")], None)
                .unwrap_err()
                .contains("gradual")
        );
        assert!(
            locate(&[dep("d1", "upload", "v1")], None)
                .unwrap_err()
                .contains("no earlier deployment")
        );
        assert!(locate(&[], None).is_err());
    }

    #[test]
    fn a_version_deployed_outside_bynk_is_refused_with_the_to_hint() {
        // #3112: `wrangler versions deploy` and the dashboard record trigger
        // `deployment`, the same as a rollback, so the only deployment carrying
        // the live version reads as a re-activation and has no upload.
        let h = [dep("d2", "deployment", "v2"), dep("d1", "upload", "v1")];
        let err = locate(&h, None).unwrap_err();
        assert!(err.contains("own upload is out of the listed history"));
        assert!(err.contains("--to"), "the refusal names the way out: {err}");
        // And it is the way out: `--to` names the earlier version.
        assert_eq!(locate(&h, Some("v1")).unwrap().target_version, "v1");
    }

    /// #5704: `wrangler deploy` of an existing Worker uploads a version, then deploys it, and
    /// Cloudflare lists that release with the trigger a rollback has. Times as on a live account.
    #[test]
    fn a_release_published_in_two_steps_is_told_from_a_rollback() {
        let at = |d: Deployment, created_on: &str| Deployment {
            created_on: created_on.into(),
            ..d
        };
        let v1 = at(dep("d1", "upload", "v1"), "2026-12-28T15:35:18.829221Z");
        let v2 = at(dep("d2", "deployment", "v2"), "2026-12-28T15:35:28.766358Z");
        let uploaded = |time: &'static str| move |_: &str| Ok(Some(time.to_string()));
        let release = uploaded("2026-12-28T15:35:27.686553Z");

        let h = [v2.clone(), v1.clone()];
        let l = super::locate(&h, None, &release).unwrap();
        assert_eq!(
            (l.live_version.as_str(), l.target_version.as_str()),
            ("v2", "v1")
        );

        // Gone back to since: the release is still its first deployment, not the return to it.
        let h = [
            at(dep("d4", "deployment", "v2"), "2026-12-28T15:50:00Z"),
            at(dep("d3", "deployment", "v1"), "2026-12-28T15:40:00Z"),
            v2.clone(),
            v1.clone(),
        ];
        assert_eq!(
            super::locate(&h, None, &release).unwrap().target_version,
            "v1"
        );

        // Older than the deployment before it, so it may have been live earlier, out of view.
        let h = [v2, v1];
        for older in [uploaded("2026-12-28T15:00:00Z"), uploaded("not a time")] {
            let err = super::locate(&h, None, &older).unwrap_err();
            assert!(
                err.contains("own upload is out of the listed history"),
                "{err}"
            );
        }
    }

    /// #5704: a promoted candidate was uploaded before its split, which is the deployment before the
    /// promotion, so it is not taken for a release and still goes back to the split's stable. A time
    /// that could not be read is reported as that, not as a history that cannot be placed.
    #[test]
    fn a_promoted_candidate_is_not_taken_for_a_release() {
        let at = |created_on: &str, d: Deployment| Deployment {
            created_on: created_on.into(),
            ..d
        };
        let h = [
            at(
                "2026-12-28T15:40:00Z",
                deployed("d3", Some(PROMOTE_MESSAGE), &[("c", 100)]),
            ),
            at(
                "2026-12-28T15:35:56Z",
                deployed("d2", Some(SPLIT_MESSAGE), &[("s", 90), ("c", 10)]),
            ),
            at("2026-12-28T15:30:00Z", dep("d1", "upload", "s")),
        ];
        let uploaded = |_: &str| Ok(Some("2026-12-28T15:35:52Z".to_string()));
        let l = super::locate(&h, None, &uploaded).unwrap();
        assert_eq!(l.target_version, "s");

        let failed = |_: &str| Err("could not read version `c`: 403".to_string());
        let err = super::locate(&h, None, &failed).unwrap_err();
        assert_eq!(err, "could not read version `c`: 403");
    }

    /// A deployment made by `wrangler versions deploy` with `message`, of `versions`.
    fn deployed(id: &str, message: Option<&str>, versions: &[(&str, u32)]) -> Deployment {
        Deployment {
            id: id.into(),
            created_on: "2026-01-01T00:00:00Z".into(),
            trigger: Some("deployment".into()),
            message: message.map(str::to_string),
            versions: versions.iter().map(|(v, p)| (v.to_string(), *p)).collect(),
        }
    }

    /// #5132: a promotion is a `versions deploy` with no upload deployment, and the deployment
    /// before it is the split. The first revert goes back to the stable the promotion left,
    /// the one in that split that is not the promoted candidate.
    #[test]
    fn the_first_revert_after_a_promotion_goes_back_to_the_stable() {
        let h = [
            deployed("d4", Some(PROMOTE_MESSAGE), &[("c", 100)]),
            deployed("d3", Some(SPLIT_MESSAGE), &[("s", 90), ("c", 10)]),
            dep("d2", "upload", "s"),
            dep("d1", "upload", "old"),
        ];
        let l = locate(&h, None).unwrap();
        assert_eq!(
            (l.live_version.as_str(), l.target_version.as_str()),
            ("c", "s")
        );
        assert_eq!(l.live_deployment, "d4");
        assert_eq!(l.secret_changes, 0);
    }

    /// Secret changes between the split and the promotion, or after it, do not hide the split,
    /// and the ones newer than the target are counted as ever.
    #[test]
    fn a_secret_change_around_a_promotion_does_not_hide_the_split() {
        let h = [
            dep("d6", "secret", "c"),
            deployed("d5", Some(PROMOTE_MESSAGE), &[("c", 100)]),
            dep("d4", "secret", "s"),
            deployed("d3", Some(SPLIT_MESSAGE), &[("s", 90), ("c", 10)]),
            dep("d2", "upload", "s"),
        ];
        let l = locate(&h, None).unwrap();
        assert_eq!(l.target_version, "s");
        assert_eq!(l.live_deployment, "d6");
        assert_eq!(l.secret_changes, 2);
    }

    /// A `versions deploy` that is not Bynk's promotion (the dashboard, another message, none) is
    /// still no upload: the refusal names `--to`.
    #[test]
    fn a_version_deployed_with_another_message_is_still_refused_with_the_to_hint() {
        for message in [None, Some("release 7"), Some(SPLIT_MESSAGE)] {
            let h = [
                deployed("d3", message, &[("c", 100)]),
                deployed("d2", Some(SPLIT_MESSAGE), &[("s", 90), ("c", 10)]),
                dep("d1", "upload", "s"),
            ];
            let err = locate(&h, None).unwrap_err();
            assert!(err.contains("--to"), "{message:?}: {err}");
        }
    }

    /// A promotion whose split has left the listed history cannot say what it replaced: refused,
    /// naming `--to`, never guessed.
    #[test]
    fn a_promotion_with_no_split_before_it_is_refused() {
        for before in [
            vec![],
            vec![dep("d1", "upload", "s")],
            vec![deployed("d1", Some(SPLIT_MESSAGE), &[("s", 90), ("x", 10)])],
            vec![deployed("d1", Some(SPLIT_MESSAGE), &[("c", 100)])],
        ] {
            let mut h = vec![deployed("d9", Some(PROMOTE_MESSAGE), &[("c", 100)])];
            h.extend(before);
            let err = locate(&h, None).unwrap_err();
            assert!(err.contains("--to") || err.contains("no earlier"), "{err}");
        }
    }

    /// Reverting the promotion is itself a re-activation: a second revert goes back past the
    /// stable's own upload, as for any revert.
    #[test]
    fn a_second_revert_after_a_promotion_goes_back_past_the_stable() {
        let h = [
            deployed("d5", Some("bynk revert"), &[("s", 100)]),
            deployed("d4", Some(PROMOTE_MESSAGE), &[("c", 100)]),
            deployed("d3", Some(SPLIT_MESSAGE), &[("s", 90), ("c", 10)]),
            dep("d2", "upload", "s"),
            dep("d1", "upload", "old"),
        ];
        let l = locate(&h, None).unwrap();
        assert_eq!(
            (l.live_version.as_str(), l.target_version.as_str()),
            ("s", "old")
        );
    }

    #[test]
    fn to_names_a_listed_version_and_not_the_live_one() {
        let h = [
            dep("d3", "upload", "v3"),
            dep("d2", "upload", "v2"),
            dep("d1", "upload", "v1"),
        ];
        assert_eq!(locate(&h, Some("v1")).unwrap().target_version, "v1");
        assert!(locate(&h, Some("v3")).unwrap_err().contains("already live"));
        assert!(locate(&h, Some("nope")).unwrap_err().contains("not among"));
    }

    // ---- the checks ----

    fn facts(mut f: impl FnMut(&mut Facts)) -> Facts {
        let mut x = Facts {
            v: 1,
            ..Default::default()
        };
        f(&mut x);
        x
    }

    struct Fx {
        live: Facts,
        target: Facts,
        applied: BTreeMap<String, Result<Vec<String>, String>>,
        stored: BTreeMap<String, Stored>,
        floors: BTreeMap<String, i64>,
        lock: DeployLock,
        after: DeployLock,
        secrets: usize,
        schema_ok: BTreeSet<String>,
        secrets_ok: bool,
    }

    impl Fx {
        fn new(live: Facts, target: Facts) -> Self {
            Fx {
                live,
                target,
                applied: BTreeMap::new(),
                stored: BTreeMap::new(),
                floors: BTreeMap::new(),
                lock: DeployLock::default(),
                after: DeployLock::default(),
                secrets: 0,
                schema_ok: BTreeSet::new(),
                secrets_ok: false,
            }
        }
        fn run(&self) -> Vec<Finding> {
            evaluate(&Case {
                worker: "shop",
                environment: "default",
                live: &self.live,
                target: &self.target,
                applied: &self.applied,
                stored: &self.stored,
                floors: &self.floors,
                after: &self.after,
                lock: &self.lock,
                secret_changes: self.secrets,
                accept_schema_ahead: &self.schema_ok,
                accept_secret_changes: self.secrets_ok,
            })
        }
    }

    #[test]
    fn every_refusal_code_is_registered_and_serialised_on_the_finding() {
        for c in [
            code::FACTS_MISSING,
            code::D1_SCHEMA_AHEAD,
            code::AGENT_SCHEMA_OLDER,
            code::LAYOUT_OLDER,
            code::CLASS_CHANGED,
            code::CONTRACT_SKEW,
            code::ID_UNRECORDED,
            code::SECRET_CHANGED,
            code::HISTORY_UNPLACEABLE,
            code::MEMBERSHIP_CHANGED,
            code::MOVE_OPEN,
            code::MOVE_VERSION,
        ] {
            assert!(
                bynk_syntax::diagnostics::REGISTRY
                    .iter()
                    .any(|d| d.code == c),
                "`{c}` is not in the diagnostics registry"
            );
            assert!(
                bynk_syntax::diagnostics::explain(c).is_some(),
                "`{c}` has no explanation"
            );
        }
        let refused = Finding::refused("secrets", code::SECRET_CHANGED, "shop", "why");
        assert_eq!(
            serde_json::to_value(&refused).unwrap()["code"],
            "bynk.revert.secret_changed"
        );
        let ok = serde_json::to_value(Finding::ok("secrets", "shop", "fine")).unwrap();
        assert!(ok.get("code").is_none(), "a passing check carries no code");
    }

    fn refusals(findings: &[Finding]) -> Vec<&Finding> {
        findings.iter().filter(|f| f.is_refusal()).collect()
    }

    /// #5733: a revert past an agent's first timer warns that what is pending waits; one between two
    /// builds that both have timers says nothing.
    #[test]
    fn a_target_without_the_agents_timers_is_warned_about_and_not_refused() {
        let with = |timers: &[&str]| {
            facts(|f| {
                f.agents.insert("shop.Cart".into(), 1);
                f.agent_timers = timers.iter().map(|c| c.to_string()).collect();
            })
        };
        let timed = with(&["shop.Cart"]);
        let findings = Fx::new(timed.clone(), with(&[])).run();
        let notes: Vec<&Finding> = findings.iter().filter(|f| f.check == "timers").collect();
        assert_eq!(notes.len(), 1, "{findings:?}");
        assert_eq!(notes[0].subject, "shop.Cart");
        assert!(
            notes[0].detail.starts_with("warning: "),
            "{}",
            notes[0].detail
        );
        assert!(refusals(&findings).is_empty(), "{findings:?}");
        for (live, target) in [(timed.clone(), timed.clone()), (with(&[]), timed)] {
            assert!(
                Fx::new(live, target)
                    .run()
                    .iter()
                    .all(|f| f.check != "timers")
            );
        }
    }

    /// #3477: reverting a Worker whose target carries a container warns that the
    /// rollback restores the image for new starts only. It is not a refusal, and
    /// a Worker with no container gets no such line.
    #[test]
    fn a_container_in_the_target_is_warned_about_and_not_refused() {
        let with = |classes: &[&str]| {
            facts(|f| f.classes = classes.iter().map(|c| c.to_string()).collect())
        };
        let both = with(&["__Container_Renderer", "Cart"]);
        let findings = Fx::new(both.clone(), both).run();
        let containers: Vec<&Finding> =
            findings.iter().filter(|f| f.check == "container").collect();
        assert_eq!(containers.len(), 1, "{findings:?}");
        assert_eq!(containers[0].subject, "__Container_Renderer");
        assert!(!containers[0].is_refusal());
        assert!(
            containers[0].detail.contains("new starts only")
                || containers[0].detail.contains("for new starts only"),
            "{}",
            containers[0].detail
        );
        assert!(
            containers[0]
                .detail
                .contains("keep the image they started with")
        );
        assert!(refusals(&findings).is_empty());
        let plain = with(&["Cart"]);
        assert!(
            Fx::new(plain.clone(), plain)
                .run()
                .iter()
                .all(|f| f.check != "container")
        );
    }

    #[test]
    fn identical_versions_revert_cleanly() {
        let f = Fx::new(facts(|_| {}), facts(|_| {}));
        assert!(refusals(&f.run()).is_empty(), "{:?}", f.run());
    }

    fn with_migrations(files: &[&str]) -> Facts {
        facts(|f| {
            f.migrations.insert(
                "D1_ORDERS".into(),
                files.iter().map(|s| s.to_string()).collect(),
            );
            f.ids.insert("D1_ORDERS".into(), "db-1".into());
        })
    }

    #[test]
    fn an_applied_migration_the_target_does_not_know_is_refused_and_overridable_per_database() {
        let mut f = Fx::new(
            with_migrations(&["0001_a.sql", "0002_b.sql"]),
            with_migrations(&["0001_a.sql"]),
        );
        f.applied.insert(
            "D1_ORDERS".into(),
            Ok(vec!["0001_a.sql".into(), "0002_b.sql".into()]),
        );
        f.lock.record::<D1>(
            "default",
            "shop",
            "D1_ORDERS",
            D1Record::of("shop-orders", "db-1", None),
        );
        let r = f.run();
        let d1 = refusals(&r)
            .into_iter()
            .find(|x| x.check == "d1")
            .expect("a d1 refusal");
        assert_eq!(d1.code, Some("bynk.revert.database_schema_ahead"));
        assert!(
            d1.detail.contains("0002_b.sql")
                && d1.detail.contains("--accept-schema-ahead D1_ORDERS"),
            "{}",
            d1.detail
        );
        f.schema_ok.insert("D1_ORDERS".into());
        assert!(refusals(&f.run()).is_empty(), "{:?}", f.run());
        // An unread list is a refusal, never a pass.
        f.schema_ok.clear();
        f.applied.insert("D1_ORDERS".into(), Err("403".into()));
        assert!(f.run().iter().any(|x| x.check == "d1"
            && x.code == Some("bynk.revert.database_schema_ahead")
            && x.is_refusal()
            && x.detail.contains("403")));
    }

    fn with_agent(v: i64) -> Facts {
        facts(|f| {
            f.agents.insert("shop.Cart".into(), v);
            f.classes = vec!["Cart".into()];
        })
    }

    #[test]
    fn an_older_target_schema_is_refused_with_stored_data_or_unknown_and_passes_without() {
        let mut f = Fx::new(with_agent(3), with_agent(2));
        f.stored.insert("shop.Cart".into(), Stored::Present);
        assert!(f.run().iter().any(|x| x.check == "agent"
            && x.code == Some("bynk.revert.agent_schema_older")
            && x.is_refusal()
            && x.detail.contains("NewerSchema")));
        f.stored
            .insert("shop.Cart".into(), Stored::Unknown("lag".into()));
        assert!(f.run().iter().any(|x| x.check == "agent"
            && x.code == Some("bynk.revert.agent_schema_older")
            && x.is_refusal()
            && x.detail.contains("not known")));
        f.stored.insert("shop.Cart".into(), Stored::None);
        assert!(refusals(&f.run()).is_empty());
        // The same version, or a newer target, needs no look at the data.
        assert!(refusals(&Fx::new(with_agent(2), with_agent(2)).run()).is_empty());
    }

    fn with_layout(v: i64, layout: i64) -> Facts {
        let mut f = with_agent(v);
        f.layout = Some(layout);
        f
    }

    #[test]
    fn a_target_on_an_older_layout_is_refused_with_stored_data_or_unknown_and_passes_without() {
        // Same schema version either side: only the layout differs.
        let mut f = Fx::new(with_layout(2, 2), with_agent(2));
        f.stored.insert("shop.Cart".into(), Stored::Present);
        let found = f.run();
        assert!(
            found.iter().any(|x| x.check == "layout"
                && x.code == Some("bynk.revert.layout_older")
                && x.is_refusal()
                && x.detail.contains("NewerLayout")),
            "{found:?}"
        );
        f.stored
            .insert("shop.Cart".into(), Stored::Unknown("lag".into()));
        assert!(f.run().iter().any(|x| x.check == "layout"
            && x.code == Some("bynk.revert.layout_older")
            && x.is_refusal()
            && x.detail.contains("not known")));
        f.stored.remove("shop.Cart");
        assert!(
            f.run()
                .iter()
                .any(|x| x.check == "layout" && x.is_refusal() && x.detail.contains("not read"))
        );
        f.stored.insert("shop.Cart".into(), Stored::None);
        assert!(refusals(&f.run()).is_empty());
    }

    #[test]
    fn the_layout_checks_are_silent_when_the_target_is_not_older() {
        // The same layout, or a newer target (the upgrade direction), needs no look at the data.
        for (live, target) in [
            (with_agent(2), with_agent(2)),
            (with_layout(2, 2), with_layout(2, 2)),
            (with_agent(2), with_layout(2, 2)),
        ] {
            let found = Fx::new(live, target).run();
            assert!(refusals(&found).is_empty(), "{found:?}");
            assert!(found.iter().all(|x| x.check != "layout"));
        }
    }

    #[test]
    fn a_layout_difference_makes_every_shared_class_probed_for_stored_data() {
        let live = with_layout(2, 2);
        let target = with_agent(2);
        assert_eq!(
            classes_to_probe(&live, &target),
            BTreeSet::from(["shop.Cart".to_string()])
        );
        // Without the layout difference the same schema version needs no probe.
        assert!(classes_to_probe(&with_agent(2), &with_agent(2)).is_empty());
    }

    #[test]
    fn a_target_below_the_floor_or_a_changed_class_set_is_refused() {
        let mut f = Fx::new(with_agent(4), with_agent(2));
        f.stored.insert("shop.Cart".into(), Stored::None);
        f.floors.insert("shop.Cart".into(), 3);
        assert!(f.run().iter().any(|x| x.check == "agent"
            && x.code == Some("bynk.revert.agent_schema_older")
            && x.detail.contains("floor v3")));
        let added = Fx::new(
            facts(|f| f.classes = vec!["Cart".into(), "Wishlist".into()]),
            facts(|f| f.classes = vec!["Cart".into()]),
        );
        assert!(added.run().iter().any(|x| x.check == "classes"
            && x.code == Some("bynk.revert.class_changed")
            && x.detail.contains("Wishlist")));
    }

    #[test]
    fn contract_skew_against_another_live_worker_is_refused_using_the_post_revert_ledger() {
        // The target of `shop` expects `pay.charge` at `old`; `pay` is live at `new`.
        let target = facts(|f| {
            f.expects.insert(
                "pay".into(),
                BTreeMap::from([("charge".into(), "old".into())]),
            );
        });
        let mut after = DeployLock::default();
        after.record_deployed(
            "default",
            "pay",
            Some(BTreeMap::from([("charge".into(), "new".into())])),
        );
        let mut f = Fx::new(facts(|_| {}), target);
        f.after = after;
        let r = f.run();
        let c = refusals(&r)
            .into_iter()
            .find(|x| x.check == "contracts")
            .expect("a contract refusal");
        assert_eq!(c.code, Some("bynk.revert.contract_skew"));
        assert!(
            c.detail.contains("pay.charge") && c.detail.contains("old") && c.detail.contains("new"),
            "{}",
            c.detail
        );
        // When `pay` is reverted too, the post-revert ledger agrees and the skew is gone.
        let mut both = DeployLock::default();
        both.record_deployed(
            "default",
            "pay",
            Some(BTreeMap::from([("charge".into(), "old".into())])),
        );
        f.after = both;
        assert!(refusals(&f.run()).is_empty());
    }

    /// #3970: a version bound to a Hyperdrive config the ledger has since replaced is refused,
    /// as a replaced KV namespace is.
    #[test]
    fn a_replaced_hyperdrive_config_id_is_refused() {
        // The target version bound `id-1`, which `build_facts` recorded.
        let target = facts(|f| {
            f.ids.insert("HYPERDRIVE_MAIN".into(), "id-1".into());
        });
        let mut f = Fx::new(facts(|_| {}), target);
        f.lock.record::<Hyperdrive>(
            "default",
            "shop",
            "HYPERDRIVE_MAIN",
            HyperdriveRecord {
                name: "shop-main".into(),
                id: "id-2".into(),
                adopted: false,
                superseded: Vec::new(),
            },
        );
        assert!(f.run().iter().any(|x| x.check == "ids"
            && x.code == Some("bynk.revert.id_unrecorded")
            && x.is_refusal()
            && x.detail.contains("id-1")
            && x.detail.contains("id-2")));
        // The config the ledger records now is the one the target bound: nothing to refuse.
        let mut same = Fx::new(
            facts(|_| {}),
            facts(|f| {
                f.ids.insert("HYPERDRIVE_MAIN".into(), "id-2".into());
            }),
        );
        same.lock.record::<Hyperdrive>(
            "default",
            "shop",
            "HYPERDRIVE_MAIN",
            HyperdriveRecord {
                name: "shop-main".into(),
                id: "id-2".into(),
                adopted: false,
                superseded: Vec::new(),
            },
        );
        assert!(
            !same
                .run()
                .iter()
                .any(|x| x.check == "ids" && x.is_refusal())
        );
    }

    #[test]
    fn a_replaced_resource_id_is_refused() {
        let target = facts(|f| {
            f.ids.insert("KV".into(), "kv-old".into());
        });
        let mut f = Fx::new(facts(|_| {}), target);
        f.lock
            .record::<Kv>("default", "shop", "KV", KvNamespace::of("kv-new"));
        assert!(f.run().iter().any(|x| x.check == "ids"
            && x.code == Some("bynk.revert.id_unrecorded")
            && x.is_refusal()
            && x.detail.contains("kv-old")
            && x.detail.contains("kv-new")));
        let mut g = Fx::new(
            facts(|_| {}),
            facts(|f| {
                f.ids.insert("KV".into(), "kv-1".into());
            }),
        );
        g.lock
            .record::<Kv>("default", "shop", "KV", KvNamespace::of("kv-1"));
        assert!(refusals(&g.run()).is_empty());
    }

    #[test]
    fn secret_changes_since_the_target_are_refused_unless_accepted() {
        let mut f = Fx::new(facts(|_| {}), facts(|_| {}));
        f.secrets = 2;
        assert!(f.run().iter().any(|x| x.check == "secrets"
            && x.code == Some("bynk.revert.secret_changed")
            && x.is_refusal()));
        f.secrets_ok = true;
        assert!(refusals(&f.run()).is_empty());
    }

    #[test]
    fn callers_are_reverted_before_the_callees_they_call() {
        let shop = facts(|f| {
            f.expects.insert("pay".into(), BTreeMap::new());
        });
        let pay = facts(|_| {});
        let map = BTreeMap::from([("pay".to_string(), &pay), ("shop".to_string(), &shop)]);
        assert_eq!(
            revert_order(&map, &|c: &str| c.replace('.', "-")),
            ["shop", "pay"]
        );
    }

    // ---- plan and execution against a fake account ----

    #[derive(Default)]
    struct Fake {
        deployments: RefCell<BTreeMap<String, Vec<Deployment>>>,
        facts: BTreeMap<(String, String), String>,
        /// When each version was uploaded; one not named has no time.
        created: BTreeMap<String, String>,
        rolled: RefCell<Vec<(String, String)>>,
        /// `versions deploy` of one version at 100% (a split going back to its stable).
        deployed: RefCell<Vec<(String, String)>>,
        /// `versions deploy` fails, for a kill at that step.
        fail_deploy: bool,
        /// Push a newer deployment when `deployments` is read this many times.
        move_after_reads: Option<usize>,
        reads: RefCell<usize>,
    }

    impl Account for Fake {
        fn deployments(
            &self,
            script: &str,
        ) -> Result<Vec<Deployment>, crate::cloudflare::CloudflareError> {
            *self.reads.borrow_mut() += 1;
            if self
                .move_after_reads
                .is_some_and(|n| *self.reads.borrow() > n)
            {
                self.deployments
                    .borrow_mut()
                    .get_mut(script)
                    .unwrap()
                    .insert(0, dep("dX", "upload", "vX"));
            }
            self.deployments
                .borrow()
                .get(script)
                .cloned()
                .ok_or_else(|| "no such Worker".into())
        }
        fn version_facts(
            &self,
            script: &str,
            version: &str,
        ) -> Result<Option<String>, crate::cloudflare::CloudflareError> {
            Ok(self
                .facts
                .get(&(script.to_string(), version.to_string()))
                .cloned())
        }
        fn version_created(
            &self,
            _: &str,
            version: &str,
        ) -> Result<Option<String>, crate::cloudflare::CloudflareError> {
            Ok(self.created.get(version).cloned())
        }
        fn applied_migrations(
            &self,
            _: &str,
        ) -> Result<Vec<String>, crate::cloudflare::CloudflareError> {
            Ok(vec![])
        }
        fn has_stored_data(
            &self,
            _: &str,
            _: &str,
        ) -> Result<bool, crate::cloudflare::CloudflareError> {
            Ok(false)
        }
        fn rollback(
            &self,
            script: &str,
            version: &str,
        ) -> Result<(), crate::cloudflare::CloudflareError> {
            self.rolled
                .borrow_mut()
                .push((script.into(), version.into()));
            self.activate(script, version);
            Ok(())
        }
        fn deploy_version(
            &self,
            script: &str,
            version: &str,
        ) -> Result<(), crate::cloudflare::CloudflareError> {
            if self.fail_deploy {
                return Err("the routing was refused".into());
            }
            self.deployed
                .borrow_mut()
                .push((script.into(), version.into()));
            self.activate(script, version);
            Ok(())
        }
    }

    impl Fake {
        /// The deployment a rollback or a `versions deploy` of `version` alone makes, newest.
        fn activate(&self, script: &str, version: &str) {
            let mut all = self.deployments.borrow_mut();
            let list = all.get_mut(script).unwrap();
            let id = format!("d{}", list.len() + 1);
            list.insert(
                0,
                Deployment {
                    message: Some(REVERT_MESSAGE.into()),
                    ..dep(&id, "deployment", version)
                },
            );
        }
    }

    fn account(live: &Facts, target: Option<&Facts>) -> Fake {
        let mut fake = Fake::default();
        fake.deployments.borrow_mut().insert(
            "shop".into(),
            vec![dep("d2", "upload", "v2"), dep("d1", "upload", "v1")],
        );
        fake.facts
            .insert(("shop".into(), "v2".into()), live.encode().unwrap());
        if let Some(t) = target {
            fake.facts
                .insert(("shop".into(), "v1".into()), t.encode().unwrap());
        }
        fake
    }

    fn opts() -> RevertOptions {
        RevertOptions {
            environment: "default".into(),
            ..Default::default()
        }
    }

    fn long_ago() -> std::time::SystemTime {
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000)
    }

    /// #5704: the plan reads when the live version was uploaded, so a release Cloudflare lists as it
    /// lists a rollback is reverted; without the time it is refused.
    #[test]
    fn a_release_published_in_two_steps_is_planned() {
        let mut api = account(&facts(|_| {}), Some(&facts(|_| {})));
        api.deployments.borrow_mut().get_mut("shop").unwrap()[0].trigger =
            Some("deployment".into());
        let lock = lock_with_shop();
        let unplaced = plan_at(&api, &lock, long_ago()).plan;
        assert!(
            unplaced.render_short().contains("history_unplaceable"),
            "{}",
            unplaced.render_short()
        );
        // The deployments are dated 1 January 2026.
        api.created
            .insert("v2".into(), "2026-01-01T00:00:01Z".into());
        let placed = plan_at(&api, &lock, long_ago()).plan;
        assert!(placed.ok, "{}", placed.render_short());
    }

    fn lock_with_shop() -> DeployLock {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_deployed("default", "shop", Some(BTreeMap::new()));
        lock
    }

    #[test]
    fn a_clean_revert_plans_ok_and_rolls_back_with_the_lock_recorded() {
        let live = facts(|f| {
            f.provides.insert("quote".into(), "new".into());
        });
        let target = facts(|f| {
            f.provides.insert("quote".into(), "old".into());
        });
        let api = account(&live, Some(&target));
        let mut lock = lock_with_shop();
        let planned = plan(
            &api,
            &lock,
            &BTreeMap::new(),
            &["shop".to_string()],
            &opts(),
            long_ago(),
        )
        .unwrap();
        let plan = &planned.plan;
        assert!(plan.ok, "{}", plan.render_short());
        assert!(plan.workers[0].lock_changes, "the contract record differs");
        // Coloured, the same plan: the heading bold, each check green, the
        // verdict green; plain, no escapes.
        let coloured = plan.render(true);
        assert!(coloured.starts_with("\x1b[1mrevert shop "), "{coloured}");
        assert!(coloured.contains(" \x1b[32mok\x1b[39m: "), "{coloured}");
        assert!(
            coloured.ends_with("\x1b[32mEvery check passed.\x1b[39m\n"),
            "{coloured}"
        );
        assert!(!plan.render(false).contains('\x1b'));
        let dir = std::env::temp_dir().join(format!("bynk-revert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bynk.deploy.lock");
        let mut done = Vec::new();
        execute(&api, &planned, &mut lock, &path, "default", &mut done).unwrap();
        assert_eq!(
            *api.rolled.borrow(),
            [("shop".to_string(), "v1".to_string())]
        );
        assert_eq!(done, ["shop"]);
        let written = read_lock(&path).unwrap();
        assert_eq!(
            written.live_contracts("default", "shop").unwrap()["quote"],
            "old"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    // ---- a split Worker (#5133, §8.2) ----

    /// A Worker `shop` split 10% to `v2`, `v1` having served alone before: `d3` is the split.
    fn split_account() -> Fake {
        let api = account(&facts(|_| {}), Some(&facts(|_| {})));
        api.deployments.borrow_mut().insert(
            "shop".into(),
            vec![
                Deployment {
                    message: Some(SPLIT_MESSAGE.into()),
                    versions: vec![("v1".into(), 90), ("v2".into(), 10)],
                    ..dep("d3", "deployment", "v1")
                },
                dep("d2", "upload", "v1"),
                dep("d1", "upload", "v0"),
            ],
        );
        api
    }

    fn split_lock(recorded: bool) -> DeployLock {
        let mut lock = lock_with_shop();
        if recorded {
            lock.record_split(
                "default",
                "shop",
                SplitRecord {
                    stable: "v1".into(),
                    candidate: "v2".into(),
                    percentage: 10,
                    ..SplitRecord::default()
                },
            );
        }
        lock
    }

    /// #5393: a refusal prints its registered code in the short form, as it does in the JSON (the
    /// docs and the live-check script cite it); an `ok` check prints no code, and colouring does not
    /// change where the code is.
    #[test]
    fn a_refusal_prints_its_code_in_the_short_output() {
        let plan = RevertPlan {
            version: 1,
            environment: "split".to_string(),
            workers: vec![WorkerPlan {
                worker: "shop-orders".to_string(),
                script: "shop-orders".to_string(),
                live_version: "v2".to_string(),
                target_version: "v1".to_string(),
                checks: vec![
                    Finding::ok("facts", "shop-orders", "recorded"),
                    Finding::refused(
                        "split",
                        code::SPLIT_PINNED,
                        "shop-orders",
                        "`shop-web` is split and pinned",
                    ),
                ],
                ok: false,
                lock_changes: false,
            }],
            ok: false,
            notes: Vec::new(),
            splits: Vec::new(),
        };
        let short = plan.render_short();
        assert!(
            short.contains("refused: bynk.revert.split_pinned: `shop-web` is split and pinned"),
            "{short}"
        );
        assert!(
            short.contains("ok: recorded"),
            "an ok check has no code: {short}"
        );
        assert!(
            plan.render(true)
                .contains("bynk.revert.split_pinned: `shop-web`")
        );
    }

    /// D11(c): a callee a caller is pinned to is refused for revert, naming the caller: a split
    /// candidate caller (revert it first) and a caller already promoted that still carries the pin
    /// to the callee's open candidate (redeploy it first). A caller reverted in the same run, a pin to
    /// another version, and a callee with no pinning caller are not.
    #[test]
    fn split_pinned_names_a_split_caller_and_a_promoted_one_that_still_pins_the_candidate() {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        for worker in ["shop-orders", "shop-web", "shop-mail"] {
            lock.record_deployed("default", worker, Some(BTreeMap::new()));
        }
        lock.record_split(
            "default",
            "shop-orders",
            SplitRecord {
                stable: "v1".into(),
                candidate: "v2".into(),
                percentage: 10,
                ..SplitRecord::default()
            },
        );
        let nothing: Vec<String> = Vec::new();
        assert!(split_pinned_finding(&lock, "default", "shop-orders", &nothing).is_none());
        // `shop-web` is split and pinned to the candidate.
        lock.record_split(
            "default",
            "shop-web",
            SplitRecord {
                stable: "w1".into(),
                candidate: "w2".into(),
                percentage: 10,
                pins: BTreeMap::from([("shop-orders".into(), "v2".into())]),
                ..SplitRecord::default()
            },
        );
        let found = split_pinned_finding(&lock, "default", "shop-orders", &nothing).unwrap();
        let text = format!("{found:?}");
        assert!(text.contains("`shop-web` is split and pinned"), "{text}");
        assert!(text.contains("revert that caller first"), "{text}");
        // Reverted in the same run: not named.
        let both = ["shop-orders".to_string(), "shop-web".to_string()];
        assert!(split_pinned_finding(&lock, "default", "shop-orders", &both).is_none());
        // Promoted, its live version still pins the candidate `v2`: named, to redeploy.
        assert!(lock.promote_split("default", "shop-web"));
        let found = split_pinned_finding(&lock, "default", "shop-orders", &nothing).unwrap();
        let text = format!("{found:?}");
        assert!(
            text.contains("`shop-web` is promoted and still carries a pin"),
            "{text}"
        );
        assert!(text.contains("redeploy that caller first"), "{text}");
        assert!(split_pinned_finding(&lock, "default", "shop-orders", &both).is_none());
        // A promoted caller that pins another version (the callee was redeployed since) is not named.
        lock.record_split(
            "default",
            "shop-mail",
            SplitRecord {
                stable: "m1".into(),
                candidate: "m2".into(),
                percentage: 10,
                pins: BTreeMap::from([("shop-orders".into(), "older".into())]),
                ..SplitRecord::default()
            },
        );
        assert!(lock.promote_split("default", "shop-mail"));
        let found = split_pinned_finding(&lock, "default", "shop-orders", &nothing).unwrap();
        assert!(!format!("{found:?}").contains("shop-mail"), "{found:?}");
        // The caller's own revert, and a callee nothing pins, are not refused.
        assert!(split_pinned_finding(&lock, "default", "shop-web", &nothing).is_none());
        assert!(split_pinned_finding(&lock, "default", "shop-mail", &nothing).is_none());
    }

    fn plan_shop(api: &Fake, lock: &DeployLock) -> Planned {
        plan(
            api,
            lock,
            &BTreeMap::new(),
            &["shop".to_string()],
            &opts(),
            long_ago(),
        )
        .unwrap()
    }

    fn lock_path(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bynk-revert-split-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("bynk.deploy.lock")
    }

    /// §8.2: a split Worker goes back to its stable by `versions deploy` (never a rollback), the
    /// plan reports it as a `would_revert` split read from the account, and the write removes the
    /// split entry while the Worker's own record is untouched.
    #[test]
    fn a_split_worker_goes_back_to_its_stable_and_only_the_split_entry_goes() {
        let api = split_account();
        let mut lock = split_lock(true);
        let before = lock.live_contracts("default", "shop").cloned();
        let planned = plan_shop(&api, &lock);
        assert!(planned.plan.ok, "{}", planned.plan.render_short());
        assert_eq!(
            (
                planned.plan.workers[0].live_version.as_str(),
                planned.plan.workers[0].target_version.as_str()
            ),
            ("v2", "v1"),
            "the candidate is live and the stable is the target"
        );
        assert!(planned.plan.workers[0].lock_changes);
        let json = serde_json::to_value(&planned.plan).unwrap();
        let split = &json["splits"][0];
        assert_eq!(split["state"], "would_revert");
        assert_eq!(split["source"], "account");
        assert_eq!(split["ledger_agrees"], true);
        assert_eq!(
            (split["stable"].as_str(), split["candidate"].as_str()),
            (Some("v1"), Some("v2"))
        );
        let path = lock_path("goes");
        let mut done = Vec::new();
        execute(&api, &planned, &mut lock, &path, "default", &mut done).unwrap();
        assert_eq!(
            *api.deployed.borrow(),
            [("shop".to_string(), "v1".to_string())]
        );
        assert!(api.rolled.borrow().is_empty(), "never a rollback");
        let written = read_lock(&path).unwrap();
        assert!(written.splits("default").is_empty());
        assert_eq!(written.live_contracts("default", "shop").cloned(), before);
    }

    /// A plan with no split on the account is the document it always was.
    #[test]
    fn a_plan_with_no_split_has_no_splits_key() {
        let api = account(&facts(|_| {}), Some(&facts(|_| {})));
        let planned = plan_shop(&api, &lock_with_shop());
        let json = serde_json::to_value(&planned.plan).unwrap();
        assert!(json.get("splits").is_none(), "{json}");
    }

    /// §7.3: a split the ledger lost is reverted from the account alone, and says the ledger
    /// disagrees.
    #[test]
    fn an_unrecorded_split_is_reverted_from_the_account() {
        let api = split_account();
        let mut lock = split_lock(false);
        let planned = plan_shop(&api, &lock);
        assert!(planned.plan.ok, "{}", planned.plan.render_short());
        let json = serde_json::to_value(&planned.plan).unwrap();
        assert_eq!(json["splits"][0]["ledger_agrees"], false);
        let path = lock_path("unrecorded");
        execute(&api, &planned, &mut lock, &path, "default", &mut Vec::new()).unwrap();
        assert_eq!(
            *api.deployed.borrow(),
            [("shop".to_string(), "v1".to_string())]
        );
    }

    /// A ledger that names the other version as the stable is refused naming both.
    #[test]
    fn a_ledger_that_disagrees_about_the_stable_is_refused_by_the_plan() {
        let api = split_account();
        let mut lock = split_lock(false);
        lock.record_split(
            "default",
            "shop",
            SplitRecord {
                stable: "v2".into(),
                candidate: "v1".into(),
                percentage: 10,
                ..SplitRecord::default()
            },
        );
        let planned = plan_shop(&api, &lock);
        assert!(!planned.plan.ok);
        let why = &planned.plan.workers[0].checks[0].detail;
        assert!(
            why.contains("`v2` as the stable") && why.contains("`v1`"),
            "{why}"
        );
        assert!(api.deployed.borrow().is_empty());
    }

    /// `--to` on a split Worker may only name its stable.
    #[test]
    fn to_on_a_split_worker_must_name_its_stable() {
        let api = split_account();
        let lock = split_lock(true);
        let opts = RevertOptions {
            to: Some("v0".into()),
            context: Some("shop".into()),
            ..opts()
        };
        let planned = plan(
            &api,
            &lock,
            &BTreeMap::new(),
            &["shop".to_string()],
            &opts,
            long_ago(),
        )
        .unwrap();
        assert!(!planned.plan.ok);
        assert!(
            planned.plan.workers[0].checks[0]
                .detail
                .contains("stable `v1`")
        );
        let named = RevertOptions {
            to: Some("v1".into()),
            ..opts
        };
        let planned = plan(
            &api,
            &lock,
            &BTreeMap::new(),
            &["shop".to_string()],
            &named,
            long_ago(),
        )
        .unwrap();
        assert!(planned.plan.ok);
    }

    /// The ordinary checks apply with that pairing, every unknown a refusal: a stable whose deploy
    /// facts cannot be read is refused, and nothing is deployed.
    #[test]
    fn a_stable_without_facts_is_refused_and_nothing_is_deployed() {
        let mut api = split_account();
        api.facts.remove(&("shop".to_string(), "v1".to_string()));
        let planned = plan_shop(&api, &split_lock(true));
        assert!(!planned.plan.ok);
        assert!(
            planned.plan.workers[0]
                .checks
                .iter()
                .any(|f| f.code == Some("bynk.revert.facts_missing"))
        );
        assert!(api.deployed.borrow().is_empty());
    }

    /// A kill at the `versions deploy`: nothing changed, the split entry stays, a re-run puts it
    /// back.
    #[test]
    fn a_refused_versions_deploy_changes_nothing_and_the_rerun_settles_it() {
        let mut api = split_account();
        api.fail_deploy = true;
        let mut lock = split_lock(true);
        let planned = plan_shop(&api, &lock);
        let path = lock_path("refused");
        let err =
            execute(&api, &planned, &mut lock, &path, "default", &mut Vec::new()).unwrap_err();
        assert!(matches!(err, Stopped::Failed(_)), "{err:?}");
        assert_eq!(lock.splits("default").len(), 1);
        api.fail_deploy = false;
        let planned = plan_shop(&api, &lock);
        execute(&api, &planned, &mut lock, &path, "default", &mut Vec::new()).unwrap();
        assert!(lock.splits("default").is_empty());
    }

    /// A kill after the `versions deploy` and before the ledger write: the account has the stable
    /// alone, the ledger still has the split. The re-run sees its own revert on the account and
    /// only removes the record: it does not roll the stable back.
    #[test]
    fn a_revert_that_landed_but_was_not_recorded_is_settled_without_a_second_revert() {
        let api = split_account();
        let mut lock = split_lock(true);
        let planned = plan_shop(&api, &lock);
        // The ledger cannot be written: the path is a directory.
        let dir = lock_path("unrecorded-write")
            .parent()
            .unwrap()
            .to_path_buf();
        let err = execute(&api, &planned, &mut lock, &dir, "default", &mut Vec::new()).unwrap_err();
        assert!(matches!(err, Stopped::Unrecorded(_)), "{err:?}");
        assert_eq!(api.deployed.borrow().len(), 1);
        let mut lock = split_lock(true);
        let planned = plan_shop(&api, &lock);
        assert!(planned.plan.ok, "{}", planned.plan.render_short());
        assert!(
            planned.plan.workers[0].checks[0]
                .detail
                .contains("already landed")
        );
        let path = lock_path("settled");
        execute(&api, &planned, &mut lock, &path, "default", &mut Vec::new()).unwrap();
        assert_eq!(api.deployed.borrow().len(), 1, "nothing is deployed again");
        assert!(api.rolled.borrow().is_empty());
        assert!(read_lock(&path).unwrap().splits("default").is_empty());
    }

    /// A secret change after the revert's own `versions deploy` does not hide it: the re-run still
    /// finds its own deployment, removes only the record, and does not roll the stable back past
    /// itself.
    #[test]
    fn a_secret_change_after_a_landed_revert_does_not_hide_it_from_the_rerun() {
        let api = split_account();
        let planned = plan_shop(&api, &split_lock(true));
        let path = lock_path("secret-after");
        let dir = path.parent().unwrap().to_path_buf();
        let mut first = split_lock(true);
        let err =
            execute(&api, &planned, &mut first, &dir, "default", &mut Vec::new()).unwrap_err();
        assert!(matches!(err, Stopped::Unrecorded(_)), "{err:?}");
        // A secret change lands before the re-run.
        api.deployments
            .borrow_mut()
            .get_mut("shop")
            .unwrap()
            .insert(0, dep("dS", "secret", "v1"));
        let mut lock = split_lock(true);
        let planned = plan_shop(&api, &lock);
        assert!(planned.plan.ok, "{}", planned.plan.render_short());
        assert!(
            planned.plan.workers[0].checks[0]
                .detail
                .contains("already landed")
        );
        assert_eq!(
            planned.located["shop"].live_deployment, "dS",
            "the newest, re-read by execute"
        );
        execute(&api, &planned, &mut lock, &path, "default", &mut Vec::new()).unwrap();
        assert_eq!(api.deployed.borrow().len(), 1, "nothing is deployed again");
        assert!(
            api.rolled.borrow().is_empty(),
            "the stable is not rolled back past itself"
        );
        assert!(read_lock(&path).unwrap().splits("default").is_empty());
    }

    /// The failed write after a landed split revert says the split record is stale and a re-run
    /// clears it: not rollback, and not stale contracts.
    #[test]
    fn a_failed_write_after_a_split_revert_names_the_stale_split_record() {
        let api = split_account();
        let planned = plan_shop(&api, &split_lock(true));
        let done = vec!["shop".to_string()];
        let said = unrecorded_message("disk full", &planned, &done);
        assert!(said.contains("record of the split is stale"), "{said}");
        assert!(said.contains("`bynk revert` again"), "{said}");
        assert!(
            !said.contains("rollback") && !said.contains("contracts"),
            "{said}"
        );
        let ordinary = plan_shop(
            &account(&facts(|_| {}), Some(&facts(|_| {}))),
            &lock_with_shop(),
        );
        let said = unrecorded_message("disk full", &ordinary, &done);
        assert!(said.contains("the rollback landed"), "{said}");
    }

    /// With a split Worker among those selected, the note does not say every Worker goes back to
    /// its previous deployment; with none it is the note as it was.
    #[test]
    fn the_whole_project_note_is_true_when_a_worker_is_split() {
        let mut api = split_account();
        api.deployments.borrow_mut().insert(
            "pay".into(),
            vec![dep("d2", "upload", "p2"), dep("d1", "upload", "p1")],
        );
        for v in ["p1", "p2"] {
            api.facts
                .insert(("pay".into(), v.into()), facts(|_| {}).encode().unwrap());
        }
        let workers = ["shop".to_string(), "pay".to_string()];
        let notes = |lock: &DeployLock| {
            plan(&api, lock, &BTreeMap::new(), &workers, &opts(), long_ago())
                .unwrap()
                .plan
                .notes
                .join("\n")
        };
        let mut split = split_lock(true);
        split.record_deployed("default", "pay", Some(BTreeMap::new()));
        let with_split = notes(&split);
        assert!(
            with_split.contains("Each selected Worker goes back"),
            "{with_split}"
        );
        assert!(!with_split.contains("Every Worker"), "{with_split}");
        // Nothing split on either side: the note as it was.
        let api_plain = account(&facts(|_| {}), Some(&facts(|_| {})));
        api_plain.deployments.borrow_mut().insert(
            "pay".into(),
            vec![dep("d2", "upload", "p2"), dep("d1", "upload", "p1")],
        );
        let mut plain = lock_with_shop();
        plain.record_deployed("default", "pay", Some(BTreeMap::new()));
        let plain_notes = plan(
            &api_plain,
            &plain,
            &BTreeMap::new(),
            &workers,
            &opts(),
            long_ago(),
        )
        .unwrap()
        .plan
        .notes
        .join("\n");
        assert!(
            plain_notes.contains("Every Worker goes back"),
            "{plain_notes}"
        );
    }

    /// A ledger split the account no longer has (it was ended outside bynk) is reverted as an
    /// ordinary Worker, the stale record goes with the write, and a second revert is an ordinary
    /// revert with no split entry left.
    #[test]
    fn a_stale_split_record_is_removed_by_an_ordinary_revert_and_a_second_is_ordinary() {
        let api = account(&facts(|_| {}), Some(&facts(|_| {})));
        let mut lock = split_lock(true);
        let planned = plan_shop(&api, &lock);
        assert!(planned.plan.ok, "{}", planned.plan.render_short());
        assert!(
            planned
                .plan
                .notes
                .iter()
                .any(|n| n.contains("no longer has"))
        );
        assert!(planned.plan.splits.is_empty(), "no split on the account");
        let path = lock_path("stale");
        execute(&api, &planned, &mut lock, &path, "default", &mut Vec::new()).unwrap();
        assert_eq!(
            *api.rolled.borrow(),
            [("shop".to_string(), "v1".to_string())]
        );
        assert!(api.deployed.borrow().is_empty());
        assert!(read_lock(&path).unwrap().splits("default").is_empty());
        // The second revert: no split entry, an ordinary plan.
        let again = plan_shop(&api, &lock);
        assert!(lock.splits("default").is_empty());
        assert!(
            again
                .plan
                .notes
                .iter()
                .all(|n| !n.contains("no longer has"))
        );
        assert!(again.plan.splits.is_empty());
    }

    // ---- which Workers a revert touches (#5133, §8.2) ----

    #[test]
    fn with_a_split_open_a_plain_revert_selects_only_the_split_workers() {
        let mut lock = lock_with_shop();
        lock.record_deployed("default", "pay", Some(BTreeMap::new()));
        lock.record_deployed("default", "mail", Some(BTreeMap::new()));
        lock.record_split(
            "default",
            "pay",
            SplitRecord {
                stable: "a".into(),
                candidate: "b".into(),
                percentage: 10,
                ..SplitRecord::default()
            },
        );
        let all = lock.deployed_workers("default");
        let (selected, skipped) = split_selection(&lock, "default", all.clone());
        assert_eq!(selected, ["pay"]);
        assert_eq!(skipped, ["mail", "shop"]);
        let note = split_selection_note(&selected, &skipped);
        assert!(
            note.contains("`pay`") && note.contains("`mail`, `shop`") && note.contains("--all"),
            "{note}"
        );
        // No split open: everything, and nothing skipped.
        let none = lock_with_shop();
        assert_eq!(
            split_selection(&none, "default", vec!["shop".to_string()]),
            (vec!["shop".to_string()], Vec::new())
        );
    }

    #[test]
    fn a_version_without_facts_is_refused_and_nothing_is_rolled_back() {
        let live = facts(|_| {});
        let api = account(&live, None);
        let lock = lock_with_shop();
        let Planned { plan, .. } = plan(
            &api,
            &lock,
            &BTreeMap::new(),
            &["shop".to_string()],
            &opts(),
            long_ago(),
        )
        .unwrap();
        assert!(!plan.ok);
        assert!(plan.workers[0].checks.iter().any(|f| f.check == "facts"
            && f.code == Some("bynk.revert.facts_missing")
            && f.detail.contains("redeploy")));
        assert!(api.rolled.borrow().is_empty());
        // And a live version without facts is refused alike.
        let mut none = account(&live, Some(&live));
        none.facts.remove(&("shop".to_string(), "v2".to_string()));
        let Planned { plan, .. } = self::plan(
            &none,
            &lock,
            &BTreeMap::new(),
            &["shop".to_string()],
            &opts(),
            long_ago(),
        )
        .unwrap();
        assert!(!plan.ok);
    }

    #[test]
    fn live_code_deployed_inside_the_settling_margin_makes_stored_data_unknown() {
        let live = with_agent(3);
        let target = with_agent(2);
        let api = account(&live, Some(&target));
        let lock = lock_with_shop();
        let just_after =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_767_225_600 + 60); // 2026-01-01T00:01:00Z
        let Planned { plan, .. } = plan(
            &api,
            &lock,
            &BTreeMap::new(),
            &["shop".to_string()],
            &opts(),
            just_after,
        )
        .unwrap();
        assert!(!plan.ok);
        assert!(
            plan.workers[0]
                .checks
                .iter()
                .any(|f| f.check == "agent" && f.detail.contains("not known"))
        );
        let Planned { plan, .. } = plan_at(&api, &lock, long_ago());
        assert!(plan.ok, "settled and empty: {}", plan.render_short());
    }

    fn plan_at(api: &Fake, lock: &DeployLock, now: std::time::SystemTime) -> Planned {
        plan(
            api,
            lock,
            &BTreeMap::new(),
            &["shop".to_string()],
            &opts(),
            now,
        )
        .unwrap()
    }

    #[test]
    fn a_deploy_that_lands_mid_revert_stops_it_before_the_rollback() {
        let live = facts(|_| {});
        let mut api = account(&live, Some(&live));
        let mut lock = lock_with_shop();
        let planned = plan_at(&api, &lock, long_ago());
        assert!(planned.plan.ok);
        api.move_after_reads = Some(*api.reads.borrow());
        let dir = std::env::temp_dir().join(format!("bynk-revert-moved-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut done = Vec::new();
        let stopped = execute(
            &api,
            &planned,
            &mut lock,
            &dir.join("bynk.deploy.lock"),
            "default",
            &mut done,
        )
        .unwrap_err();
        assert_eq!(stopped, Stopped::Moved("shop".into()));
        assert!(api.rolled.borrow().is_empty() && done.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_json_plan_is_pinned() {
        let live = facts(|_| {});
        let api = account(&live, Some(&live));
        let lock = lock_with_shop();
        let Planned { plan, .. } = plan_at(&api, &lock, long_ago());
        let json = serde_json::to_string_pretty(&plan).unwrap();
        assert_eq!(
            json,
            r#"{
  "version": 1,
  "environment": "default",
  "workers": [
    {
      "worker": "shop",
      "script": "shop",
      "live_version": "v2",
      "target_version": "v1",
      "checks": [
        {
          "check": "contracts",
          "subject": "shop",
          "verdict": "ok",
          "detail": "no skew against the other live Workers"
        },
        {
          "check": "ids",
          "subject": "shop",
          "verdict": "ok",
          "detail": "every bound resource is the one the ledger records"
        },
        {
          "check": "secrets",
          "subject": "shop",
          "verdict": "ok",
          "detail": "no secret change since the target"
        }
      ],
      "ok": true,
      "lock_changes": true
    }
  ],
  "ok": true,
  "notes": []
}"#
        );
    }

    #[test]
    fn a_secret_change_made_after_the_plan_stops_the_revert_too() {
        let live = facts(|_| {});
        let api = account(&live, Some(&live));
        let mut lock = lock_with_shop();
        let planned = plan_at(&api, &lock, long_ago());
        assert!(planned.plan.ok);
        // A concurrent `bynk migrate sweep` (or any secret put) lands.
        api.deployments
            .borrow_mut()
            .get_mut("shop")
            .unwrap()
            .insert(0, dep("dS", "secret", "v2s"));
        let dir = std::env::temp_dir().join(format!("bynk-revert-secret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut done = Vec::new();
        let stopped = execute(
            &api,
            &planned,
            &mut lock,
            &dir.join("bynk.deploy.lock"),
            "default",
            &mut done,
        )
        .unwrap_err();
        assert_eq!(stopped, Stopped::Moved("shop".into()));
        assert!(api.rolled.borrow().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_worker_that_cannot_be_placed_is_a_refusal_not_an_error_for_the_run() {
        // `pay` was first added in the bad release: nothing precedes it.
        let live = facts(|_| {});
        let api = account(&live, Some(&live));
        api.deployments
            .borrow_mut()
            .insert("pay".into(), vec![dep("p1", "upload", "pv1")]);
        let mut lock = lock_with_shop();
        lock.record_deployed("default", "pay", Some(BTreeMap::new()));
        let planned = plan(
            &api,
            &lock,
            &BTreeMap::new(),
            &["pay".to_string(), "shop".to_string()],
            &opts(),
            long_ago(),
        )
        .unwrap();
        assert!(!planned.plan.ok);
        let pay = planned
            .plan
            .workers
            .iter()
            .find(|w| w.worker == "pay")
            .unwrap();
        assert!(pay.checks.iter().any(|f| f.check == "history"
            && f.code == Some("bynk.revert.history_unplaceable")
            && f.detail.contains("no earlier deployment")));
        let shop = planned
            .plan
            .workers
            .iter()
            .find(|w| w.worker == "shop")
            .unwrap();
        assert!(shop.ok, "the other Worker is still judged on its own");
        assert!(planned.plan.notes[0].contains("--context"));
    }

    #[test]
    fn to_needs_a_context() {
        let dir = std::env::temp_dir().join(format!("bynk-revert-to-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let err = revert_run(
            &dir,
            &RevertOptions {
                environment: "default".into(),
                to: Some("v1".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.contains("--context"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #3562: a group is one script, so it reverts as a unit: selected by its key,
    /// and a member named alone is refused with the Worker that holds it.
    #[test]
    fn a_group_reverts_as_a_unit_and_a_member_alone_is_refused() {
        let mut lock = lock_with_shop();
        lock.record_deployed("default", "core", Some(BTreeMap::new()));
        lock.record_members(
            "default",
            "core",
            &["shop.a".to_string(), "shop.b".to_string()],
        );
        let deployed = lock.deployed_workers("default");
        let by = |name: &str, by_worker: bool| {
            let opts = RevertOptions {
                context: Some(name.into()),
                by_worker,
                ..opts()
            };
            select_worker(&lock, &deployed, name, &opts)
        };
        assert_eq!(by("core", true).unwrap(), "core");
        assert_eq!(by("shop", false).unwrap(), "shop", "a context's own Worker");
        for member in ["shop.a", "shop-a"] {
            let err = by(member, false).unwrap_err();
            assert!(
                err.contains("is in Worker `core`, which reverts as a unit")
                    && err.contains("--worker core"),
                "{err}"
            );
        }
        assert!(
            by("nope", true)
                .unwrap_err()
                .contains("not recorded as deployed")
        );
    }

    /// #3562: a dependency is found under the group's Worker, so callers revert
    /// before the group they call and an intra-group call is not a dependency.
    #[test]
    fn a_dependency_in_a_group_orders_by_its_worker() {
        let mut lock = DeployLock::default();
        lock.record_deployed("default", "core", Some(BTreeMap::new()));
        lock.record_members("default", "core", &["shop.a".to_string()]);
        let shop = facts(|f| {
            f.expects.insert("shop.a".into(), BTreeMap::new());
        });
        let core = facts(|_| {});
        let map = BTreeMap::from([("core".to_string(), &core), ("shop".to_string(), &shop)]);
        assert_eq!(
            revert_order(&map, &|c: &str| lock.worker_of("default", c)),
            ["shop", "core"]
        );
    }

    fn group_account(live: &Facts, target: &Facts, script: &str) -> Fake {
        let mut fake = Fake::default();
        fake.deployments.borrow_mut().insert(
            script.into(),
            vec![dep("d2", "upload", "v2"), dep("d1", "upload", "v1")],
        );
        fake.facts
            .insert((script.into(), "v2".into()), live.encode().unwrap());
        fake.facts
            .insert((script.into(), "v1".into()), target.encode().unwrap());
        fake
    }

    fn group_lock(script: &str) -> DeployLock {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_deployed("default", "core", Some(BTreeMap::new()));
        lock.record_members(
            "default",
            "core",
            &["shop.a".to_string(), "shop.b".to_string()],
        );
        lock.record_script("default", "core", script);
        lock
    }

    /// #3562: a renamed group is read and rolled back under its script name, not
    /// its key. The fake account knows only the script.
    #[test]
    fn a_renamed_group_is_rolled_back_under_its_script_name() {
        let members = || {
            facts(|f| {
                f.contexts = vec!["shop.a".into(), "shop.b".into()];
            })
        };
        let (live, target) = (members(), members());
        let api = group_account(&live, &target, "core-script");
        let lock = group_lock("core-script");
        let planned = plan(
            &api,
            &lock,
            &BTreeMap::new(),
            &["core".to_string()],
            &opts(),
            long_ago(),
        )
        .unwrap();
        assert!(planned.plan.ok, "{:?}", planned.plan.workers[0].checks);
        assert_eq!(planned.plan.workers[0].script, "core-script");
        // Keyed by the key, the account has no such script: that is the regression.
        let wrong = group_lock("core");
        let refused = plan(
            &api,
            &wrong,
            &BTreeMap::new(),
            &["core".to_string()],
            &opts(),
            long_ago(),
        )
        .unwrap();
        assert!(!refused.plan.ok);
        let coloured = refused.plan.render(true);
        assert!(
            coloured.contains(" \x1b[31mrefused\x1b[39m: "),
            "{coloured}"
        );
        assert!(
            coloured.ends_with("\x1b[31mRefused: nothing was changed.\x1b[39m\n"),
            "{coloured}"
        );
    }

    /// #3562: a group goes back only to a version that held the same contexts.
    #[test]
    fn a_group_is_not_reverted_across_a_membership_change() {
        let live = facts(|f| {
            f.contexts = vec!["shop.a".into(), "shop.b".into()];
        });
        let moved_in = facts(|f| {
            f.contexts = vec!["shop.a".into()];
        });
        let before_groups = facts(|_| {});
        for target in [&moved_in, &before_groups] {
            let api = group_account(&live, target, "core");
            let lock = group_lock("core");
            let Planned { plan, .. } = plan(
                &api,
                &lock,
                &BTreeMap::new(),
                &["core".to_string()],
                &opts(),
                long_ago(),
            )
            .unwrap();
            assert!(!plan.ok);
            let finding = plan.workers[0]
                .checks
                .iter()
                .find(|f| f.check == "members")
                .expect("a membership finding");
            assert_eq!(finding.code, Some("bynk.revert.membership_changed"));
            assert!(finding.detail.contains("shop.b"), "{}", finding.detail);
            assert!(api.rolled.borrow().is_empty());
        }
    }

    /// #5085: a revert re-records the Worker's contracts and nothing else about what it holds. A
    /// group keeps its members, its script name, and which member provides each service (narrowed
    /// to the services the target still provides), so `bynk tail`, the deploy gate and the
    /// contract diff read the same after a rollback as before it. No real deploy: the account is
    /// the fake.
    #[test]
    fn a_reverted_group_keeps_its_members_script_and_service_owners() {
        let members = || vec!["shop.a".to_string(), "shop.b".to_string()];
        let live = facts(|f| {
            f.contexts = members();
            f.provides.insert("charge".into(), "new".into());
            f.provides.insert("price".into(), "new".into());
        });
        let target = facts(|f| {
            f.contexts = members();
            f.provides.insert("charge".into(), "old".into());
        });
        let api = group_account(&live, &target, "core-script");
        let mut lock = group_lock("core-script");
        lock.record_contract_owners(
            "default",
            "core",
            BTreeMap::from([
                ("charge".to_string(), "shop.a".to_string()),
                ("price".to_string(), "shop.b".to_string()),
            ]),
        );
        let planned = plan(
            &api,
            &lock,
            &BTreeMap::new(),
            &["core".to_string()],
            &opts(),
            long_ago(),
        )
        .unwrap();
        assert!(planned.plan.ok, "{:?}", planned.plan.workers[0].checks);
        let dir = std::env::temp_dir().join(format!("bynk-revert-group-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bynk.deploy.lock");
        let mut done = Vec::new();
        execute(&api, &planned, &mut lock, &path, "default", &mut done).unwrap();
        assert_eq!(done, ["core"]);
        // What the written ledger says, read back as the next command would.
        let written = read_lock(&path).unwrap();
        assert_eq!(
            written.live_contracts("default", "core").unwrap()["charge"],
            "old"
        );
        assert_eq!(
            written.contract_owners_of("default", "core"),
            BTreeMap::from([("charge".to_string(), "shop.a".to_string())]),
            "`price` is no longer provided; `charge` keeps its owner"
        );
        assert_eq!(written.script_of("default", "core"), "core-script");
        assert_eq!(written.worker_of("default", "shop.b"), "core");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #5049, #5052: a revert restores how the Worker was built, from the restored version's
    /// facts, so the ledger does not keep saying what the rolled-back version was built as; a
    /// version whose facts record none leaves the Worker with none. No real deploy: the fake account.
    #[test]
    fn a_revert_restores_how_the_restored_version_was_built() {
        for (target_built, expected) in [
            (
                (Some("0123456789abcdef".to_string()), Some(10_000)),
                (Some("0123456789abcdef".to_string()), Some(10_000)),
            ),
            ((None, None), (None, None)),
        ] {
            let members = || vec!["shop.a".to_string(), "shop.b".to_string()];
            let live = facts(|f| {
                f.contexts = members();
                f.provides.insert("charge".into(), "new".into());
                f.build = Some("ffffffffffffffff".into());
                f.trace_sample = Some(500_000);
            });
            let target = facts(|f| {
                f.contexts = members();
                f.provides.insert("charge".into(), "old".into());
                f.build.clone_from(&target_built.0);
                f.trace_sample = target_built.1;
            });
            let api = group_account(&live, &target, "core-script");
            let mut lock = group_lock("core-script");
            // The ledger says what the live version was built as.
            lock.record_built(
                "default",
                "core",
                &crate::deploy::facts::Built::of_facts(&live),
            );
            let planned = plan(
                &api,
                &lock,
                &BTreeMap::new(),
                &["core".to_string()],
                &opts(),
                long_ago(),
            )
            .unwrap();
            assert!(planned.plan.ok, "{:?}", planned.plan.workers[0].checks);
            let dir = std::env::temp_dir().join(format!(
                "bynk-revert-built-{}-{}",
                std::process::id(),
                expected.0.is_some()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("bynk.deploy.lock");
            let mut done = Vec::new();
            execute(&api, &planned, &mut lock, &path, "default", &mut done).unwrap();
            let written = read_lock(&path).unwrap();
            let built = written.recorded_built("default", "core").unwrap();
            assert_eq!((built.build, built.trace_sample), expected);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    // #3565 (track §6): revert across an agent move.

    fn transfer(phase: u8) -> crate::deploy::facts::Transfer {
        crate::deploy::facts::Transfer {
            move_id: "3f9c2a71".into(),
            phase,
            ..Default::default()
        }
    }

    fn counter(phase: Option<u8>) -> Facts {
        facts(|f| {
            f.classes = vec!["Counter".into()];
            f.transfer = phase.map(transfer);
        })
    }

    fn open_move(step: crate::deploy::ledger::MoveStep) -> crate::deploy::ledger::AgentMoveRecord {
        crate::deploy::ledger::AgentMoveRecord {
            move_id: "3f9c2a71".into(),
            step,
            started: "2026-11-27T10:15:02Z".into(),
            bynk: "0.0.0".into(),
            done: Vec::new(),
            moves: vec![crate::deploy::ledger::AgentMoveEntry {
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
        }
    }

    fn move_codes(findings: &[Finding]) -> Vec<&'static str> {
        findings
            .iter()
            .filter(|f| f.check == "move")
            .filter_map(|f| f.code)
            .collect()
    }

    /// Row 1: a move under way (any step) refuses its source and its receiver before the account
    /// is read; a Worker outside the move is judged as usual.
    #[test]
    fn a_move_under_way_refuses_its_workers_unread_and_judges_the_others() {
        use crate::deploy::ledger::MoveStep;
        for step in [
            MoveStep::Receiving,
            MoveStep::Received,
            MoveStep::Committing,
            MoveStep::Committed,
            MoveStep::GoingLive,
        ] {
            let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
            for w in ["shop", "core", "web"] {
                lock.record_deployed("default", w, Some(BTreeMap::new()));
            }
            lock.open_move("default", open_move(step));
            // The account knows `web` alone: a read of `shop` or `core` would be a history
            // refusal, not the move's.
            let live = facts(|_| {});
            let api = group_account(&live, &live, "web");
            let workers = ["shop", "core", "web"].map(String::from);
            let Planned { plan, .. } =
                plan(&api, &lock, &BTreeMap::new(), &workers, &opts(), long_ago()).unwrap();
            assert!(!plan.ok);
            for w in &plan.workers {
                if w.worker == "web" {
                    assert!(w.ok, "{:?}", w.checks);
                } else {
                    assert_eq!(w.checks.len(), 1, "{:?}", w.checks);
                    let f = &w.checks[0];
                    assert_eq!((f.check, f.code), ("move", Some("bynk.revert.move_open")));
                    assert!(
                        f.detail.contains("`3f9c2a71` (shop.orders)")
                            && f.detail.contains("bynk deploy"),
                        "{}",
                        f.detail
                    );
                }
            }
            assert_eq!(*api.reads.borrow(), 1, "only `web`'s deployments are read");
            assert!(api.rolled.borrow().is_empty());
        }
    }

    /// Row 2: a target from before the move is refused by the class set (and, for a group, the
    /// membership) as before; it is not a mid-move version.
    #[test]
    fn a_target_from_before_the_move_is_refused_by_its_classes() {
        let fx = Fx::new(counter(Some(3)), facts(|_| {}));
        let findings = fx.run();
        let codes: Vec<_> = refusals(&findings).iter().filter_map(|f| f.code).collect();
        assert_eq!(codes, ["bynk.revert.class_changed"]);
    }

    /// Row 3: a target from the middle of a move (receive, commit or cancel) is refused as what it
    /// is, and no `--accept-*` flag clears it.
    #[test]
    fn a_mid_move_target_is_refused_whatever_is_accepted() {
        for (phase, name) in [
            (1, "phase 1 (receive)"),
            (2, "phase 2 (commit)"),
            (4, "cancel"),
        ] {
            let mut fx = Fx::new(counter(None), counter(Some(phase)));
            fx.secrets_ok = true;
            fx.schema_ok = BTreeSet::from(["DB".to_string()]);
            let findings = fx.run();
            assert_eq!(move_codes(&findings), ["bynk.revert.move_version"]);
            let f = findings.iter().find(|f| f.check == "move").unwrap();
            assert!(
                f.detail.contains(&format!(
                    "the target is the {name} version of agent move `3f9c2a71`"
                )),
                "{}",
                f.detail
            );
        }
    }

    /// Row 4: a go-live version is the receiver after the move, judged as usual.
    #[test]
    fn a_go_live_target_is_judged_as_usual() {
        let findings = Fx::new(counter(None), counter(Some(3))).run();
        assert!(refusals(&findings).is_empty(), "{findings:?}");
        let findings = Fx::new(counter(Some(3)), counter(None)).run();
        assert!(refusals(&findings).is_empty(), "{findings:?}");
    }

    /// A live version from the middle of a move the ledger has no record of (abandoned, or
    /// another checkout's) is refused; one the ledger records is the move under way's, refused
    /// before `evaluate` by `move_open`.
    #[test]
    fn a_mid_move_live_version_is_refused_unless_the_ledger_records_the_move() {
        for phase in [1, 2, 4] {
            let findings = Fx::new(counter(Some(phase)), counter(None)).run();
            assert_eq!(move_codes(&findings), ["bynk.revert.move_version"]);
            let f = findings.iter().find(|f| f.check == "move").unwrap();
            assert!(
                f.detail.contains(
                    "bynk.deploy.lock has no move under way and does not remember it closing: the move finished or was cancelled long ago"
                ) && f.detail.contains("deploy forward instead"),
                "{}",
                f.detail
            );
            let mut fx = Fx::new(counter(Some(phase)), counter(None));
            fx.lock.open_move(
                "default",
                open_move(crate::deploy::ledger::MoveStep::Receiving),
            );
            assert!(move_codes(&fx.run()).is_empty());
        }
    }

    /// After a move finishes, its source is not pushed again: its live version is still the
    /// commit, with no move under way. Rolling it back to its version from before the move would
    /// cross the commit (S8), so it is refused by the class set and as a mid-move version, and
    /// the detail points forward, not at a move to finish.
    #[test]
    fn a_source_after_its_move_finished_is_refused_and_pointed_forward() {
        let source_after = facts(|f| f.transfer = Some(transfer(2)));
        let before = counter(None);
        let findings = Fx::new(source_after, before).run();
        let codes: Vec<_> = refusals(&findings).iter().filter_map(|f| f.code).collect();
        assert!(codes.contains(&"bynk.revert.class_changed"), "{codes:?}");
        assert_eq!(move_codes(&findings), ["bynk.revert.move_version"]);
        let f = findings.iter().find(|f| f.check == "move").unwrap();
        assert!(
            f.detail.contains("the move finished or was cancelled")
                && f.detail
                    .contains("move the context back with `--move-agent`")
                && !f.detail.starts_with("finish"),
            "{}",
            f.detail
        );
    }

    /// #4681: a source live on the commit version of a move this ledger closed is judged as
    /// usual (a target from before the move is still refused, by the class set), while a closed
    /// move's phase 1 version stays refused, and so does a cancelled move's receiver: its callers
    /// are bound to it.
    #[test]
    fn a_closed_moves_source_is_judged_as_usual_and_its_cancelled_receiver_is_not() {
        let closed = |phase| {
            let mut fx = Fx::new(counter(Some(phase)), counter(None));
            let id = transfer(phase).move_id;
            fx.lock.open_move(
                "default",
                crate::deploy::ledger::AgentMoveRecord {
                    move_id: id.clone(),
                    ..open_move(crate::deploy::ledger::MoveStep::Receiving)
                },
            );
            fx.lock.close_move("default", &id);
            fx.run()
        };
        assert!(move_codes(&closed(2)).is_empty());
        assert_eq!(move_codes(&closed(1)), ["bynk.revert.move_version"]);
        let findings = closed(4);
        assert_eq!(move_codes(&findings), ["bynk.revert.move_version"]);
        let f = findings.iter().find(|f| f.check == "move").unwrap();
        assert!(
            f.detail.contains("which was cancelled") && f.detail.contains("cut them off"),
            "{}",
            f.detail
        );

        let source_after = facts(|f| f.transfer = Some(transfer(2)));
        let mut fx = Fx::new(source_after, counter(None));
        let id = transfer(2).move_id;
        fx.lock.open_move(
            "default",
            crate::deploy::ledger::AgentMoveRecord {
                move_id: id.clone(),
                ..open_move(crate::deploy::ledger::MoveStep::Receiving)
            },
        );
        fx.lock.close_move("default", &id);
        let findings = fx.run();
        assert!(move_codes(&findings).is_empty(), "{findings:?}");
        let codes: Vec<_> = refusals(&findings).iter().filter_map(|f| f.code).collect();
        assert!(codes.contains(&"bynk.revert.class_changed"), "{codes:?}");
    }

    /// Once a commit may have landed, the `move_open` refusal no longer offers a cancel, which
    /// would be refused.
    #[test]
    fn the_move_open_refusal_offers_a_cancel_only_before_a_commit() {
        use crate::deploy::ledger::MoveStep;
        for (step, offered) in [
            (MoveStep::Receiving, true),
            (MoveStep::Received, true),
            (MoveStep::Committing, false),
            (MoveStep::GoingLive, false),
        ] {
            let mut lock = lock_with_shop();
            lock.open_move("default", open_move(step));
            let f = move_open_finding(&lock, "default", "shop").unwrap();
            assert_eq!(f.detail.contains("--cancel-move"), offered, "{}", f.detail);
        }
    }

    /// The JSON plan names the move's refusal by its check and its code.
    #[test]
    fn the_json_plan_carries_the_move_refusal() {
        let mut lock = lock_with_shop();
        lock.open_move(
            "default",
            open_move(crate::deploy::ledger::MoveStep::Committing),
        );
        let api = Fake::default();
        let Planned { plan, .. } = plan_at(&api, &lock, long_ago());
        let json = serde_json::to_value(&plan).unwrap();
        assert_eq!(json["ok"], false);
        assert_eq!(
            json["workers"][0]["checks"][0],
            serde_json::json!({
                "check": "move",
                "code": "bynk.revert.move_open",
                "subject": "shop",
                "verdict": "refused",
                "detail": "agent move `3f9c2a71` (shop.orders) is under way at step `committing`; Cloudflare cannot roll a class back across a transfer. Finish the move with `bynk deploy`",
            })
        );
    }
}
