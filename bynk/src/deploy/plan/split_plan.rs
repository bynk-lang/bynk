//! #5130 (slice 3b-1): the plan of `bynk deploy --percentage N`, which `--dry-run` and
//! `--format json` show and a real run applies (slice 4).
//! `design/tracks/gradual-deployments.md` §5.3, §6, §7.3.
//!
//! The checks themselves are `deploy::split_checks`. This gathers what they read: each Worker's
//! candidate facts from the build, the stable's facts and the newest deployment from the account,
//! and the migrations the account has applied, then turns each verdict into the plan's `splits`
//! entries, `refusals` and `warnings`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::cloudflare::{CloudflareError, Rest};
use crate::deploy::Deployment;
use crate::deploy::config::{Resources, deployed_worker_name, read_contracts_manifest};
use crate::deploy::facts::{Built, Facts};
use crate::deploy::ledger::DeployLock;
use crate::deploy::plan::Entry;
use crate::deploy::provisioning::schema_agent_versions;
use crate::deploy::revert::{rest_applied_migrations, rest_deployments, rest_version_facts};
use crate::deploy::split_accepts;
use crate::deploy::split_checks::{self, AccountState, Disposition, Run, Sides};

use super::refusals::Supplied;
use super::split_edges;
use super::splits::{LockChange, PlanSplit, Planned};

/// What the checks read from the account. Narrower than `revert::Account`, so a `--dry-run` needs
/// REST and no wrangler.
pub(crate) trait SplitReads {
    /// The Worker's deployments, newest first.
    fn deployments(&self, script: &str) -> Result<Vec<Deployment>, CloudflareError>;
    /// The text of a version's deploy facts variable, `None` when it has none.
    fn version_facts(&self, script: &str, version: &str)
    -> Result<Option<String>, CloudflareError>;
    /// The migration files a D1 database has applied, in order.
    fn applied_migrations(&self, database_id: &str) -> Result<Vec<String>, CloudflareError>;
    /// The names of the secrets the Worker has set: names only, never values.
    fn secret_names(&self, script: &str) -> Result<BTreeSet<String>, CloudflareError>;
}

/// [`SplitReads`] over Cloudflare's REST API.
pub(crate) struct RestReads(pub(crate) Rest);

impl RestReads {
    /// From `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, or why not.
    pub(crate) fn from_env() -> Result<Self, CloudflareError> {
        Ok(RestReads(crate::cloudflare::rest::for_purpose(
            "plan a gradual deployment against the account",
            "an API token that can read the account's Workers and D1 databases",
        )?))
    }
}

impl SplitReads for RestReads {
    fn deployments(&self, script: &str) -> Result<Vec<Deployment>, CloudflareError> {
        rest_deployments(&self.0, script)
    }

    fn version_facts(
        &self,
        script: &str,
        version: &str,
    ) -> Result<Option<String>, CloudflareError> {
        rest_version_facts(&self.0, script, version)
    }

    fn applied_migrations(&self, database_id: &str) -> Result<Vec<String>, CloudflareError> {
        rest_applied_migrations(&self.0, database_id)
    }

    /// `GET /accounts/{account}/workers/scripts/{script}/secrets`: a list of `{name, type}`.
    fn secret_names(&self, script: &str) -> Result<BTreeSet<String>, CloudflareError> {
        let body = self.0.get(&format!("/workers/scripts/{script}/secrets"))?;
        let entries = body["result"]
            .as_array()
            .ok_or_else(|| format!("GET /workers/scripts/{script}/secrets: no `result` list"))?;
        entries
            .iter()
            .map(|e| {
                e["name"].as_str().map(str::to_string).ok_or_else(|| {
                    CloudflareError::from(format!(
                        "GET /workers/scripts/{script}/secrets: an entry has no `name`"
                    ))
                })
            })
            .collect()
    }
}

/// What the plan of a start reads from the run.
pub(super) struct Cx<'a> {
    pub(super) environment: &'a str,
    pub(super) project_root: &'a Path,
    pub(super) workers_dir: &'a Path,
    /// The Workers of the run, in upload order (callee first).
    pub(super) order: &'a [String],
    pub(super) resources: &'a BTreeMap<String, Resources>,
    pub(super) lock: &'a DeployLock,
    /// `--percentage`.
    pub(super) percentage: u8,
    /// `--accept-schema-ahead`, one per binding.
    pub(super) accepted_schema_ahead: &'a [String],
    /// What the user supplied to set (`--secret NAME`, `--secrets-file`, `--force`); a split sets
    /// none of it, so any is refused as `bynk.split.secrets`. (The flags conflict with
    /// `--percentage` at parse time; this is the check behind them.)
    pub(super) supplied_secrets: &'a Supplied,
}

/// What the plan of a start adds to the plan.
#[derive(Debug, Default)]
pub(crate) struct Report {
    pub(super) splits: Vec<PlanSplit>,
    pub(super) refusals: Vec<Entry>,
    pub(super) warnings: Vec<Entry>,
    /// Notes printed after the plan (a Worker skipped because its build is the live one).
    pub(super) notes: Vec<String>,
}

/// The §5.3 / §6 plan of `--percentage` for every Worker in `cx.order`, against `reads` (or the
/// reason there are none: without credentials every Worker is refused `credentials_missing`).
pub(super) fn plan_start(cx: &Cx<'_>, reads: Result<&dyn SplitReads, &CloudflareError>) -> Report {
    let mut report = Report::default();
    let accepted: BTreeSet<String> = cx.accepted_schema_ahead.iter().cloned().collect();
    let edges = crate::deploy::secrets::project_edges(cx.resources);
    let moving = workers_in_a_move(cx.lock, cx.environment);
    // What each Worker that passed its own checks would serve, and the shapes of its new build.
    let mut serving = split_edges::Served::new();
    let mut shapes: BTreeMap<String, bynk_check::contract_compat::ServiceShape> = BTreeMap::new();
    for worker in cx.order {
        let Some(declared) = cx.resources.get(worker) else {
            continue;
        };
        let name = deployed_worker_name(cx.environment, worker);
        let worker_dir = cx.workers_dir.join(worker);
        let candidate = candidate_facts(cx, worker, &worker_dir, declared);
        let ledger = cx.lock.splits(cx.environment).get(worker);
        let read = match reads {
            Ok(reads) => Some(read_account(
                reads,
                &name,
                (
                    &candidate,
                    !wanted_secrets(declared, worker, &edges).is_empty(),
                ),
                ledger.map(|l| l.stable.as_str()),
            )),
            Err(_) => None,
        };
        if let Some(Err(why)) = read.as_ref().map(|r| &r.newest) {
            report.refusals.push(
                Entry::new(
                    "bynk.split.no_stable",
                    format!("no stable version could be established: {why}"),
                )
                .with("worker", name.as_str()),
            );
            continue;
        }
        let account: Option<&Deployment> = read
            .as_ref()
            .and_then(|r| r.newest.as_ref().ok())
            .and_then(Option::as_ref);
        let none = BTreeMap::new();
        let stable_facts = read.as_ref().and_then(|r| r.stable_facts.as_ref());
        let applied = read.as_ref().map_or(&none, |r| &r.applied);
        // §5.3: a Worker that would deploy exactly what is live is skipped with a note, not split.
        if ledger.is_none()
            && account.is_some()
            && stable_facts.is_some_and(|stable| already_live(&candidate, stable))
        {
            report.notes.push(format!(
                "bynk: note: `{name}` is not split: its build is the one already live"
            ));
            continue;
        }
        let would_create = would_create(declared, &candidate);
        // Never derived from declared names alone: a declared or mint-if-missing secret the
        // Worker already has is not set again, so only an absent one is a change; a list that
        // cannot be read is refused.
        let wanted = wanted_secrets(declared, worker, &edges);
        // #5285: only what reaches this Worker: `--secret NAME` where it declares `NAME`,
        // `--secrets-file` and `--force` where it has any secret.
        let mut secret_changes: Vec<String> = cx.supplied_secrets.for_worker(&wanted);
        let mut secrets_unreadable = false;
        if let (Some(read), false) = (&read, wanted.is_empty()) {
            match &read.secrets {
                Some(Ok(held)) => {
                    secret_changes.extend(wanted.difference(held).cloned());
                }
                _ => secrets_unreadable = true,
            }
        }
        let run = Run {
            worker: &name,
            credentials: reads.is_ok(),
            // `deploy` has already refused a wrangler below `WRANGLER_MIN` in its preflight.
            wrangler_ok: true,
            secret_changes: &secret_changes,
            secrets_unreadable,
            would_create: &would_create,
            agent_move_open: moving.contains(worker),
            accepted_schema_ahead: &accepted,
            applied,
        };
        let account_state = match account {
            Some(deployment) => AccountState::Newest(deployment),
            None => AccountState::NotDeployed,
        };
        let verdict = split_checks::check_start(
            &run,
            cx.percentage,
            declared,
            Sides {
                stable: stable_facts,
                candidate: Some(&candidate),
            },
            account_state,
            ledger,
        );
        if let (false, Some(stable)) = (verdict.findings.refused(), stable_facts) {
            serving.insert(
                worker.clone(),
                vec![split_edges::Side::of_facts("stable", stable), {
                    // D11(a): a candidate already built (an open split resumed or adjusted)
                    // was built accepting what its split recorded; one this run builds is
                    // given what its stable callers need when it is built.
                    let side = split_edges::Side::of_facts("candidate", &candidate);
                    match ledger.filter(|l| !l.is_pending()) {
                        Some(open) => match crate::deploy::split_accepts::built_with(
                            cx.project_root,
                            &open.accepts,
                        ) {
                            Some(built) => side.built_accepting(built),
                            // The lock cannot be read: what the candidate accepts is not known.
                            None => side,
                        },
                        None => side,
                    }
                }],
            );
            shapes.extend(candidate_shapes(&worker_dir));
        }
        report.refusals.extend(verdict.findings.refusals);
        report.warnings.extend(verdict.findings.warnings);
        let stable_id = read
            .as_ref()
            .and_then(|r| r.stable_version.clone())
            .unwrap_or_default();
        let at = (name.clone(), members(declared, worker));
        let candidate_id = ledger
            .filter(|l| !l.is_pending())
            .map(|l| l.candidate.clone());
        match verdict.disposition {
            Disposition::Refused => {}
            Disposition::WouldStart | Disposition::WouldResume => {
                report
                    .warnings
                    .extend(baked_pins(cx, worker, &name, &stable_id));
                // D11(a): the older contracts the candidate would accept for its stable callers.
                let change = LockChange::of(&split_accepts::wanted(
                    worker,
                    &at.1,
                    &read_contracts_manifest(&worker_dir).unwrap_or_default(),
                    cx.lock,
                    cx.environment,
                ));
                report.splits.push(
                    PlanSplit::planned(
                        at,
                        (stable_id, candidate_id),
                        Planned::Start {
                            percentage: cx.percentage,
                        },
                    )
                    .with_lock_change(change),
                )
            }
            Disposition::WouldAdjust { from } => report.splits.push(PlanSplit::planned(
                at,
                (stable_id, candidate_id),
                Planned::Adjust {
                    from,
                    to: cx.percentage,
                },
            )),
            Disposition::Unchanged => report.splits.push(PlanSplit::planned(
                at,
                (stable_id, candidate_id),
                Planned::Open {
                    percentage: cx.percentage,
                },
            )),
        }
    }
    // §6.2: every pair of versions that can meet across a service binding.
    for worker in cx.resources.keys() {
        if !serving.contains_key(worker)
            && let Some(sides) =
                split_edges::ledger_sides(cx.lock, cx.environment, worker, cx.project_root)
        {
            serving.insert(worker.clone(), sides);
        }
    }
    let lookup = |hash: &str| shapes.get(hash).cloned().or_else(|| cx.lock.shape_of(hash));
    let none = BTreeSet::new();
    let found =
        split_edges::check_edges((cx.resources, cx.environment), (&serving, &none), &lookup);
    report.refusals.extend(found.refusals);
    report.warnings.extend(found.warnings);
    // D11(d): a callee a candidate caller is pinned to serves more than its percentage.
    let pinned = pinned_callees(cx, &serving);
    report.splits = std::mem::take(&mut report.splits)
        .into_iter()
        .map(|entry| {
            let caller = pinned
                .iter()
                .find(|(key, _)| deployed_worker_name(cx.environment, key) == entry.worker())
                .map(|(_, shares)| shares);
            // Only when every pinned caller is routed alike: with callers at different shares the
            // callee's share depends on how much of the traffic each carries, which is not known.
            match (
                matches!(entry.state(), "would_start" | "would_adjust" | "open"),
                caller,
            ) {
                (true, Some(shares)) if shares.len() == 1 => {
                    let caller = shares.iter().copied().next().unwrap_or(0);
                    entry.with_effective_share(caller)
                }
                _ => entry,
            }
        })
        .collect();
    // A binding asserted additive that no Worker of the run declares is a typo, not an assertion.
    let declared_bindings: BTreeSet<&str> = cx
        .order
        .iter()
        .filter_map(|w| cx.resources.get(w))
        .flat_map(|r| r.d1_databases.iter().map(|d| d.binding.as_str()))
        .collect();
    for binding in &accepted {
        if !declared_bindings.contains(binding.as_str()) {
            report.warnings.push(
                Entry::new(
                    "bynk.split.accept_schema_ahead_unused",
                    format!(
                        "`--accept-schema-ahead {binding}` names no D1 binding of the Workers in this run, so it asserts nothing"
                    ),
                )
                .with("binding", binding.as_str()),
            );
        }
    }
    report
}

/// D11(b), (d): the callees (by Worker key) some candidate caller is pinned to, each with the
/// shares (percent) its pinned callers are routed at: a split Worker whose candidate expects, of a
/// callee that is also split, another contract than the callee's stable provides (a **changed**
/// edge, the only one pinned). A caller of this run is routed at the run's percentage; one outside
/// it (a `--worker` run of the callee alone) at the share its open split is recorded at.
fn pinned_callees(cx: &Cx<'_>, serving: &split_edges::Served) -> BTreeMap<String, BTreeSet<u8>> {
    let mut out: BTreeMap<String, BTreeSet<u8>> = BTreeMap::new();
    for (caller, declared) in cx.resources {
        let Some(caller_candidate) = serving
            .get(caller)
            .and_then(|sides| sides.iter().find(|s| s.label == "candidate"))
        else {
            continue;
        };
        let caller_share = if cx.order.contains(caller) {
            cx.percentage
        } else {
            cx.lock
                .splits(cx.environment)
                .get(caller)
                .map_or(0, |split| split.percentage)
        };
        for callee in &declared.binds_to {
            let (Some(callee_sides), Some(callee_declared)) =
                (serving.get(callee), cx.resources.get(callee))
            else {
                continue;
            };
            let Some(stable) = callee_sides.iter().find(|s| s.label == "stable") else {
                continue;
            };
            if callee_sides.len() < 2 {
                continue;
            }
            let changed = members(callee_declared, callee)
                .iter()
                .filter_map(|context| caller_candidate.expects.get(context))
                .flat_map(|services| services.iter())
                .any(|(service, hash)| stable.provides.get(service) != Some(hash));
            if changed {
                out.entry(callee.clone()).or_default().insert(caller_share);
            }
        }
    }
    out
}

/// D11(c), #5317: `bynk.split.pin_baked`, a **warning** for each Worker whose live version still
/// carries a pin (set when its own split was promoted; a promote does not re-upload) to the version
/// `worker` serves now. Once `worker` is split that version is its stable, so every call from that
/// Worker would be pinned to the stable and the candidate would get less of the project's own calls
/// than `N(2 - N)`. It only skews traffic, so it warns; redeploying the caller builds a new version,
/// which carries none.
fn baked_pins(cx: &Cx<'_>, worker: &str, name: &str, stable: &str) -> Vec<Entry> {
    if stable.is_empty() {
        return Vec::new();
    }
    cx.lock
        .all_live_pins(cx.environment)
        .filter(|(caller, pins)| *caller != worker && pins.get(worker).is_some_and(|v| v == stable))
        .map(|(caller, _)| {
            let caller_name = deployed_worker_name(cx.environment, caller);
            Entry::new(
                "bynk.split.pin_baked",
                format!(
                    "`{caller_name}` still carries a pin to `{name}`'s version `{stable}` (set when its own split was promoted): once `{name}` is split that is its stable, so every call from `{caller_name}` would go to the stable and the candidate would get less of the project's own calls than `--percentage` implies. Redeploy `{caller_name}` first to clear it (`bynk deploy --worker {caller}`)"
                ),
            )
            .with("caller", caller_name.as_str())
            .with("callee", name)
        })
        .collect()
}

/// The shapes of the contracts the Worker's new build provides and expects, by hash: what the
/// candidate's side of a pair is judged by, since the ledger files them only once it is pushed.
fn candidate_shapes(
    worker_dir: &Path,
) -> BTreeMap<String, bynk_check::contract_compat::ServiceShape> {
    let manifest = read_contracts_manifest(worker_dir).unwrap_or_default();
    manifest
        .provides_shapes
        .values()
        .chain(manifest.expects_shapes.values().flat_map(BTreeMap::values))
        .filter_map(|text| bynk_check::contract_compat::ServiceShape::from_text(text))
        .map(|shape| (shape.hash(), shape))
        .collect()
}

/// Whether deploying `candidate` would change nothing the stable's facts record. The source
/// identity alone is not enough (`build` covers the `.bynk` sources, not `bynk.toml` or the emitted
/// config), so the whole record is compared: a new cron, binding, migration or route is a change.
/// Only the trace sampling rate is left out, which a split does not vary. A candidate with no
/// build identity is never "already live": an unknown is not a match.
fn already_live(candidate: &Facts, stable: &Facts) -> bool {
    let same = |facts: &Facts| Facts {
        trace_sample: None,
        ..facts.clone()
    };
    candidate.build.is_some() && same(candidate) == same(stable)
}

/// The contexts a Worker hosts: a group's members, or the one context of a Worker of its own.
pub(crate) fn members(declared: &Resources, worker: &str) -> Vec<String> {
    if declared.members.is_empty() {
        vec![bynk_project::paths::context_of_worker_dir(worker)]
    } else {
        declared.members.clone()
    }
}

/// The facts the candidate would record: what `bynk deploy` sets on a version it pushes.
fn candidate_facts(cx: &Cx<'_>, worker: &str, worker_dir: &Path, declared: &Resources) -> Facts {
    crate::deploy::facts::build_facts(
        worker,
        cx.environment,
        declared,
        &read_contracts_manifest(worker_dir).unwrap_or_default(),
        cx.lock,
        &schema_agent_versions(cx.project_root),
        &bynk_project::worker_layout::WorkerLayout::for_project(
            cx.project_root,
            &std::collections::HashMap::new(),
        ),
    )
    .built(&Built::of(cx.project_root, worker_dir, None))
    .attached(cx.project_root, worker, cx.environment)
}

/// #5131: the secrets `worker` wants that its account does not hold (`held`), read again just
/// before the upload (§13 item 8): what the plan judged from an earlier read.
pub(crate) fn secrets_missing(
    resources: &BTreeMap<String, Resources>,
    worker: &str,
    held: &BTreeSet<String>,
) -> BTreeSet<String> {
    let Some(declared) = resources.get(worker) else {
        return BTreeSet::new();
    };
    let edges = crate::deploy::secrets::project_edges(resources);
    wanted_secrets(declared, worker, &edges)
        .difference(held)
        .cloned()
        .collect()
}

/// #5285, #5699: the names of the secrets `worker` declares, reads (`Secrets.get("NAME")`) or is
/// minted (what a `--secret NAME` can reach there), for a gate outside the plan.
pub(crate) fn worker_secret_names(
    resources: &BTreeMap<String, Resources>,
    worker: &str,
) -> BTreeSet<String> {
    let Some(declared) = resources.get(worker) else {
        return BTreeSet::new();
    };
    let edges = crate::deploy::secrets::project_edges(resources);
    let mut names = wanted_secrets(declared, worker, &edges);
    names.extend(declared.read_secrets.iter().cloned());
    names
}

/// The secrets a run would set if the Worker lacks them: what the compiler proved a handler reads,
/// and the keys `deploy` mints when unset (an actor's signing key or pepper, a foreign caller's
/// secret, a managed edge key).
fn wanted_secrets(
    declared: &Resources,
    worker: &str,
    edges: &[crate::deploy::secrets::Edge],
) -> BTreeSet<String> {
    declared
        .declared_secrets
        .iter()
        .cloned()
        .chain(declared.session_keys.iter().map(|k| k.binding.clone()))
        .chain(declared.foreign_callers.iter().map(|c| c.binding.clone()))
        // The managed edge keys (`BYNK_CALL_FROM_*`, `BYNK_CALL_TO_*`): a deploy mints one onto
        // both ends of a service binding when either end lacks it.
        .chain(crate::deploy::secrets::edge_keys_of(worker, edges))
        .collect()
}

/// The Workers an agent move under way in `environment` touches: each Worker of the set, and each
/// move's source and receiver.
fn workers_in_a_move(lock: &DeployLock, environment: &str) -> BTreeSet<String> {
    lock.open_moves(environment)
        .iter()
        .flat_map(|record| {
            record.deployments.keys().cloned().chain(
                record
                    .moves
                    .iter()
                    .flat_map(|m| [m.from_worker.clone(), m.to_worker.clone()]),
            )
        })
        .collect()
}

/// The bindings whose resource the run would create: declared, with no id the ledger records.
fn would_create(declared: &Resources, candidate: &Facts) -> Vec<String> {
    let mut bindings: Vec<String> = Vec::new();
    if declared.needs_kv {
        bindings.push("KV".to_string());
    }
    bindings.extend(declared.kv_instances.iter().cloned());
    bindings.extend(declared.d1_databases.iter().map(|d| d.binding.clone()));
    bindings.extend(declared.ratelimits.iter().cloned());
    bindings.retain(|b| !candidate.ids.contains_key(b));
    bindings
}

/// What one Worker's account reads found.
struct Read {
    /// The newest deployment (`None` when the Worker has none), or why it could not be read.
    newest: Result<Option<Deployment>, String>,
    stable_version: Option<String>,
    stable_facts: Option<Facts>,
    applied: BTreeMap<String, Vec<String>>,
    /// The Worker's secret names; `None` when the list was not read (nothing to check).
    secrets: Option<Result<BTreeSet<String>, String>>,
}

fn read_account(
    reads: &dyn SplitReads,
    script: &str,
    (candidate, wants_secrets): (&Facts, bool),
    ledger_stable: Option<&str>,
) -> Read {
    let newest = reads
        .deployments(script)
        .map(|deployments| deployments.into_iter().next())
        .map_err(|e| format!("could not read `{script}`'s deployments ({e})"));
    // The stable: the one version serving alone, or the split's recorded stable.
    let stable_version = newest
        .as_ref()
        .ok()
        .and_then(|d| d.as_ref())
        .and_then(Deployment::sole_version)
        .map(str::to_string)
        .or_else(|| ledger_stable.map(str::to_string));
    // A facts read that fails is the same as none: the checks refuse it as `facts_missing`.
    let stable_facts = stable_version
        .as_deref()
        .and_then(|version| reads.version_facts(script, version).ok().flatten())
        .and_then(|text| Facts::decode(&text));
    let mut applied = BTreeMap::new();
    for binding in candidate.migrations.keys() {
        let Some(database) = candidate.ids.get(binding) else {
            continue;
        };
        // A read that fails leaves the binding out, which the check reads as pending.
        if let Ok(done) = reads.applied_migrations(database) {
            applied.insert(binding.clone(), done);
        }
    }
    let secrets = wants_secrets.then(|| {
        reads
            .secret_names(script)
            .map_err(|e| format!("could not list `{script}`'s secrets ({e})"))
    });
    Read {
        newest,
        stable_version,
        stable_facts,
        applied,
        secrets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A stand-in account: each Worker's deployments and each version's facts text, by name.
    #[derive(Default)]
    struct Fake {
        deployments: BTreeMap<String, Result<Vec<Deployment>, String>>,
        facts: BTreeMap<(String, String), String>,
        applied: BTreeMap<String, Vec<String>>,
        /// Each Worker's secret names, or why they cannot be listed; a Worker not named here has
        /// none.
        secrets: BTreeMap<String, Result<BTreeSet<String>, String>>,
        asked: RefCell<Vec<String>>,
    }

    impl SplitReads for Fake {
        fn deployments(&self, script: &str) -> Result<Vec<Deployment>, CloudflareError> {
            self.asked.borrow_mut().push(script.to_string());
            match self.deployments.get(script) {
                Some(Ok(d)) => Ok(d.clone()),
                Some(Err(e)) => Err(e.as_str().into()),
                None => Ok(Vec::new()),
            }
        }

        fn version_facts(
            &self,
            script: &str,
            version: &str,
        ) -> Result<Option<String>, CloudflareError> {
            Ok(self
                .facts
                .get(&(script.to_string(), version.to_string()))
                .cloned())
        }

        fn applied_migrations(&self, database_id: &str) -> Result<Vec<String>, CloudflareError> {
            self.applied
                .get(database_id)
                .cloned()
                .ok_or_else(|| "no such database".into())
        }

        fn secret_names(&self, script: &str) -> Result<BTreeSet<String>, CloudflareError> {
            match self.secrets.get(script) {
                Some(Ok(names)) => Ok(names.clone()),
                Some(Err(e)) => Err(e.as_str().into()),
                None => Ok(BTreeSet::new()),
            }
        }
    }

    fn deployment(versions: &[(&str, u32)]) -> Deployment {
        Deployment {
            id: "d".into(),
            created_on: "t".into(),
            trigger: None,
            message: None,
            versions: versions.iter().map(|(v, p)| (v.to_string(), *p)).collect(),
        }
    }

    struct Project {
        root: std::path::PathBuf,
        order: Vec<String>,
        resources: BTreeMap<String, Resources>,
        lock: DeployLock,
    }

    fn project(tag: &str, workers: &[&str]) -> Project {
        let root =
            std::env::temp_dir().join(format!("bynk-split-plan-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Project {
            root,
            order: workers.iter().map(|w| w.to_string()).collect(),
            resources: workers
                .iter()
                .map(|w| (w.to_string(), Resources::default()))
                .collect(),
            lock: toml::from_str("version = 1\n").unwrap(),
        }
    }

    impl Project {
        fn plan(&self, reads: Result<&dyn SplitReads, &CloudflareError>) -> Report {
            let workers_dir = self.root.join("workers");
            plan_start(
                &Cx {
                    environment: "default",
                    project_root: &self.root,
                    workers_dir: &workers_dir,
                    order: &self.order,
                    resources: &self.resources,
                    lock: &self.lock,
                    percentage: 10,
                    accepted_schema_ahead: &[],
                    supplied_secrets: &Supplied::default(),
                },
                reads,
            )
        }

        /// What `worker`'s stable version would carry: the candidate's facts, with another build.
        fn stable_facts(&self, worker: &str) -> String {
            let workers_dir = self.root.join("workers");
            let cx = Cx {
                environment: "default",
                project_root: &self.root,
                workers_dir: &workers_dir,
                order: &self.order,
                resources: &self.resources,
                lock: &self.lock,
                percentage: 10,
                accepted_schema_ahead: &[],
                supplied_secrets: &Supplied::default(),
            };
            let facts = candidate_facts(
                &cx,
                worker,
                &workers_dir.join(worker),
                &self.resources[worker],
            );
            Facts {
                build: Some("older".into()),
                ..facts
            }
            .encode()
            .unwrap()
        }
    }

    fn codes(report: &Report) -> Vec<&str> {
        report.refusals.iter().map(|e| e.code.as_str()).collect()
    }

    fn live(project: &Project, workers: &[&str]) -> Fake {
        let mut fake = Fake::default();
        for worker in workers {
            fake.deployments
                .insert(worker.to_string(), Ok(vec![deployment(&[("s1", 100)])]));
            fake.facts.insert(
                (worker.to_string(), "s1".into()),
                project.stable_facts(worker),
            );
        }
        fake
    }

    /// Every Worker of the run, callee first, is planned as a start that routes the percentage.
    #[test]
    fn a_clean_run_plans_every_worker_as_a_start_in_order() {
        let p = project("clean", &["shop-pricing", "shop-orders"]);
        let fake = live(&p, &["shop-pricing", "shop-orders"]);
        let report = p.plan(Ok(&fake));
        assert!(report.refusals.is_empty(), "{:?}", report.refusals);
        let json = serde_json::to_value(&report.splits).unwrap();
        assert_eq!(json.as_array().unwrap().len(), 2);
        assert_eq!(json[0]["worker"], "shop-pricing");
        assert_eq!(json[1]["worker"], "shop-orders");
        for entry in json.as_array().unwrap() {
            assert_eq!(entry["state"], "would_start");
            assert_eq!(entry["stable"], "s1");
            assert_eq!(entry["percentage"], 10);
            assert_eq!(entry["source"], "account");
            assert!(entry.get("candidate").is_none());
        }
        assert_eq!(
            report.splits[1].line(),
            "shop-orders  would upload a candidate and route 10% to it (stable s1)"
        );
        assert_eq!(
            fake.asked.borrow().as_slice(),
            ["shop-pricing", "shop-orders"]
        );
    }

    /// D11(d): the callees a candidate caller is pinned to are found from a changed edge, with the
    /// share each pinned caller is routed at: the run's percentage for a caller in the run, the
    /// recorded one for a caller outside it. An unchanged edge pins nothing.
    #[test]
    fn pinned_callees_are_those_on_a_changed_edge_with_their_callers_shares() {
        use split_edges::Side;
        let mut p = project("pinned", &["shop-pricing", "shop-orders"]);
        p.resources.get_mut("shop-orders").unwrap().binds_to = vec!["shop-pricing".into()];
        let hashes = |hash: &str| BTreeMap::from([("price".to_string(), hash.to_string())]);
        let side = |label: &'static str, provides: &str, expects: &str| Side {
            label,
            provides: hashes(provides),
            expects: BTreeMap::from([("shop.pricing".to_string(), hashes(expects))]),
            ..Side::default()
        };
        let served = |candidate_expects: &str| -> split_edges::Served {
            BTreeMap::from([
                (
                    "shop-pricing".to_string(),
                    vec![side("stable", "h1", "-"), side("candidate", "h2", "-")],
                ),
                (
                    "shop-orders".to_string(),
                    vec![
                        side("stable", "-", "h1"),
                        side("candidate", "-", candidate_expects),
                    ],
                ),
            ])
        };
        let workers_dir = p.root.join("workers");
        let cx = |order: &[String], percentage: u8, lock: &DeployLock| -> Vec<(String, Vec<u8>)> {
            let cx = Cx {
                environment: "default",
                project_root: &p.root,
                workers_dir: &workers_dir,
                order,
                resources: &p.resources,
                lock,
                percentage,
                accepted_schema_ahead: &[],
                supplied_secrets: &Supplied::default(),
            };
            pinned_callees(&cx, &served("h2"))
                .into_iter()
                .map(|(callee, shares)| (callee, shares.into_iter().collect()))
                .collect()
        };
        // Both in the run, at 10%: the caller's share is the run's.
        assert_eq!(
            cx(&p.order, 10, &p.lock),
            [("shop-pricing".to_string(), vec![10])]
        );
        // The callee alone in the run, its caller's open split recorded at 10%: that share.
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_split(
            "default",
            "shop-orders",
            crate::deploy::ledger::SplitRecord {
                stable: "s".into(),
                candidate: "c".into(),
                percentage: 10,
                ..Default::default()
            },
        );
        assert_eq!(
            cx(&["shop-pricing".to_string()], 50, &lock),
            [("shop-pricing".to_string(), vec![10])]
        );
        // An unchanged edge (the candidate caller expects what the stable callee provides) pins nothing.
        let workers_dir = p.root.join("workers");
        let unchanged = Cx {
            environment: "default",
            project_root: &p.root,
            workers_dir: &workers_dir,
            order: &p.order,
            resources: &p.resources,
            lock: &p.lock,
            percentage: 10,
            accepted_schema_ahead: &[],
            supplied_secrets: &Supplied::default(),
        };
        assert!(pinned_callees(&unchanged, &served("h1")).is_empty());
    }

    /// D11(c): a Worker whose live version still carries a pin to the version the callee serves now
    /// (its own split was promoted) is warned about when the callee is split: that version is about to
    /// be the callee's stable. A pin to another version (the callee was redeployed since) is not.
    #[test]
    fn a_promoted_caller_pinned_to_the_callees_stable_warns_at_the_callees_split() {
        let mut p = project("pin-baked", &["shop-pricing"]);
        // `shop-orders` was split and promoted; its live version still pins `shop-pricing` at `s1`.
        for (pinned, expect_warning) in [("s1", true), ("older", false)] {
            p.lock
                .record_deployed("default", "shop-orders", Some(BTreeMap::new()));
            p.lock.record_split(
                "default",
                "shop-orders",
                crate::deploy::ledger::SplitRecord {
                    stable: "x".into(),
                    candidate: "y".into(),
                    pins: BTreeMap::from([("shop-pricing".to_string(), pinned.to_string())]),
                    ..Default::default()
                },
            );
            assert!(p.lock.promote_split("default", "shop-orders"));
            assert!(p.lock.splits("default").is_empty());
            let fake = live(&p, &["shop-pricing"]);
            let report = p.plan(Ok(&fake));
            assert!(report.refusals.is_empty(), "{:?}", report.refusals);
            let baked: Vec<&Entry> = report
                .warnings
                .iter()
                .filter(|e| e.code == "bynk.split.pin_baked")
                .collect();
            assert_eq!(
                baked.len(),
                usize::from(expect_warning),
                "{pinned}: {baked:?}"
            );
            if let Some(entry) = baked.first() {
                assert!(
                    entry.message.contains("`shop-orders` still carries a pin"),
                    "{}",
                    entry.message
                );
                assert!(
                    entry.message.contains("Redeploy `shop-orders` first"),
                    "{}",
                    entry.message
                );
                assert_eq!(entry.subject["callee"], "shop-pricing");
            }
        }
    }

    #[test]
    fn without_credentials_every_worker_is_refused() {
        let p = project("creds", &["shop-pricing", "shop-orders"]);
        let missing: CloudflareError = "CLOUDFLARE_API_TOKEN is not set".into();
        let report = p.plan(Err(&missing));
        assert_eq!(
            codes(&report),
            [
                "bynk.split.credentials_missing",
                "bynk.split.credentials_missing"
            ]
        );
        assert!(report.splits.is_empty());
    }

    #[test]
    fn a_worker_not_on_the_account_or_unreadable_has_no_stable() {
        let p = project("nostable", &["shop-orders"]);
        let empty = Fake::default();
        assert_eq!(codes(&p.plan(Ok(&empty))), ["bynk.split.no_stable"]);
        let mut broken = Fake::default();
        broken
            .deployments
            .insert("shop-orders".into(), Err("503 from Cloudflare".into()));
        let report = p.plan(Ok(&broken));
        assert_eq!(codes(&report), ["bynk.split.no_stable"]);
        assert!(report.refusals[0].message.contains("503 from Cloudflare"));
    }

    #[test]
    fn a_stable_without_readable_facts_is_refused_not_passed() {
        let p = project("nofacts", &["shop-orders"]);
        let mut fake = live(&p, &["shop-orders"]);
        fake.facts.clear();
        let report = p.plan(Ok(&fake));
        assert!(
            codes(&report).contains(&"bynk.split.facts_missing"),
            "{:?}",
            codes(&report)
        );
        assert!(report.splits.is_empty());
    }

    #[test]
    fn a_split_the_ledger_does_not_know_is_refused_and_the_run_names_the_worker() {
        let p = project("unrecorded", &["shop-orders"]);
        let mut fake = live(&p, &["shop-orders"]);
        fake.deployments.insert(
            "shop-orders".into(),
            Ok(vec![deployment(&[("s1", 90), ("c1", 10)])]),
        );
        let report = p.plan(Ok(&fake));
        assert_eq!(codes(&report), ["bynk.split.unrecorded"]);
        assert_eq!(report.refusals[0].subject["worker"], "shop-orders");
    }

    /// A D1 database whose pending migration the stable's database has not applied is refused
    /// unless the binding is asserted; the account's applied list is what is compared.
    #[test]
    fn pending_migrations_are_judged_against_what_the_account_applied() {
        let mut p = project("migrations", &["shop-orders"]);
        p.resources.get_mut("shop-orders").unwrap().d1_databases =
            vec![crate::deploy::config::D1Decl {
                binding: "DB".into(),
                name: "shop-orders".into(),
                migrations: vec!["0001.sql".into(), "0002.sql".into()],
                jurisdiction: None,
            }];
        p.lock.record::<crate::deploy::kind::D1>(
            "default",
            "shop-orders",
            "DB",
            crate::deploy::ledger::D1Record::of("shop-orders", "db-1", None),
        );
        let mut fake = live(&p, &["shop-orders"]);
        // The stable was built with only the first migration.
        let mut stable = Facts::decode(&p.stable_facts("shop-orders")).unwrap();
        stable
            .migrations
            .insert("DB".into(), vec!["0001.sql".into()]);
        fake.facts.insert(
            ("shop-orders".into(), "s1".into()),
            stable.encode().unwrap(),
        );
        fake.applied.insert("db-1".into(), vec!["0001.sql".into()]);
        assert_eq!(codes(&p.plan(Ok(&fake))), ["bynk.split.migrations_pending"]);
        fake.applied
            .insert("db-1".into(), vec!["0001.sql".into(), "0002.sql".into()]);
        assert!(p.plan(Ok(&fake)).refusals.is_empty());
    }

    /// §6.5 / D9, failing closed: a declared or mint-if-missing secret the Worker lacks is a secret
    /// the run would set; one it has is not, so a Worker whose secrets are all present stays
    /// splittable; a list that cannot be read is refused. Never derived from declared names alone.
    #[test]
    fn a_missing_secret_is_a_change_a_held_one_is_not_and_an_unreadable_list_is_refused() {
        let mut p = project("secrets", &["shop-orders"]);
        {
            let declared = p.resources.get_mut("shop-orders").unwrap();
            declared.declared_secrets = vec!["STRIPE_KEY".into()];
            declared.session_keys = vec![crate::deploy::config::SessionKey {
                actor: "User".into(),
                binding: "SESSION_KEY".into(),
                kind: crate::deploy::config::SessionKeyKind::Cookie,
                previous: None,
            }];
        }
        let mut fake = live(&p, &["shop-orders"]);
        // Present: both held, so nothing would be set.
        fake.secrets.insert(
            "shop-orders".into(),
            Ok(BTreeSet::from([
                "STRIPE_KEY".into(),
                "SESSION_KEY".into(),
                "OTHER".into(),
            ])),
        );
        let held = p.plan(Ok(&fake));
        assert!(held.refusals.is_empty(), "{:?}", held.refusals);
        assert_eq!(held.splits.len(), 1);
        // Absent: the minted key is missing, so the run would set it; named in the fact.
        fake.secrets.insert(
            "shop-orders".into(),
            Ok(BTreeSet::from(["STRIPE_KEY".into()])),
        );
        let absent = p.plan(Ok(&fake));
        assert_eq!(codes(&absent), ["bynk.split.secrets"]);
        assert_eq!(
            absent.refusals[0].subject["secrets"],
            serde_json::json!(["SESSION_KEY"])
        );
        assert_eq!(absent.refusals[0].subject["unreadable"], false);
        // Unreadable: refused, with the fact saying it could not be checked.
        fake.secrets
            .insert("shop-orders".into(), Err("403 from Cloudflare".into()));
        let unreadable = p.plan(Ok(&fake));
        assert_eq!(codes(&unreadable), ["bynk.split.secrets"]);
        assert_eq!(unreadable.refusals[0].subject["unreadable"], true);
        // Nothing declared, nothing to check: the list is not even read.
        let none = project("nosecrets", &["shop-orders"]);
        let mut quiet = live(&none, &["shop-orders"]);
        quiet
            .secrets
            .insert("shop-orders".into(), Err("never asked".into()));
        assert!(none.plan(Ok(&quiet)).refusals.is_empty());
    }

    /// A secret the user supplied is refused whatever the account holds, when the Worker has it.
    #[test]
    fn a_supplied_secret_is_refused() {
        let mut p = project("supplied", &["shop-orders"]);
        p.resources
            .get_mut("shop-orders")
            .unwrap()
            .declared_secrets
            .push("STRIPE_KEY".to_string());
        let fake = live(&p, &["shop-orders"]);
        let workers_dir = p.root.join("workers");
        let report = plan_start(
            &Cx {
                environment: "default",
                project_root: &p.root,
                workers_dir: &workers_dir,
                order: &p.order,
                resources: &p.resources,
                lock: &p.lock,
                percentage: 10,
                accepted_schema_ahead: &[],
                supplied_secrets: &Supplied::of(&crate::deploy::DeployOptions {
                    secrets: vec!["STRIPE_KEY".to_string()],
                    ..Default::default()
                }),
            },
            Ok(&fake),
        );
        assert_eq!(codes(&report), ["bynk.split.secrets"]);
    }

    /// #5285 (D9): a split Worker is refused only for a secret the run would set on it. A
    /// `--secret NAME` that another Worker declares does not reach it, and `--force` or
    /// `--secrets-file` overwrite nothing on a Worker that has no secret.
    #[test]
    fn a_secret_another_worker_declares_is_not_this_workers_refusal() {
        let plan_with = |tag: &str, declared: &[&str], opts: crate::deploy::DeployOptions| {
            let mut p = project(tag, &["shop-orders"]);
            p.resources
                .get_mut("shop-orders")
                .unwrap()
                .declared_secrets
                .extend(declared.iter().map(|d| d.to_string()));
            let mut fake = live(&p, &["shop-orders"]);
            // The account already holds what the Worker declares, so only the run's flags can
            // be a reason to refuse.
            fake.secrets.insert(
                "shop-orders".to_string(),
                Ok(declared.iter().map(|d| d.to_string()).collect()),
            );
            let workers_dir = p.root.join("workers");
            let report = plan_start(
                &Cx {
                    environment: "default",
                    project_root: &p.root,
                    workers_dir: &workers_dir,
                    order: &p.order,
                    resources: &p.resources,
                    lock: &p.lock,
                    percentage: 10,
                    accepted_schema_ahead: &[],
                    supplied_secrets: &Supplied::of(&opts),
                },
                Ok(&fake),
            );
            codes(&report).contains(&"bynk.split.secrets")
        };
        let secret = |n: &str| crate::deploy::DeployOptions {
            secrets: vec![n.to_string()],
            ..Default::default()
        };
        let force = crate::deploy::DeployOptions {
            force: true,
            ..Default::default()
        };
        // `B_KEY` belongs to another Worker: this one (which declares `A_KEY`) is not refused.
        assert!(!plan_with("other-secret", &["A_KEY"], secret("B_KEY")));
        // `--force` on a Worker with no secret overwrites nothing.
        assert!(!plan_with("force-none", &[], force.clone()));
        // The same flags on a Worker that does have the secret are refused.
        assert!(plan_with("own-secret", &["A_KEY"], secret("A_KEY")));
        assert!(plan_with("force-some", &["A_KEY"], force));
    }

    /// §5.3, tightened: the source identity alone (`build`) does not say a Worker is unchanged, so
    /// a candidate that differs from the stable in any other recorded fact (a cron, a binding's
    /// id, a migration, a class) is not "already live"; only a record identical but for the trace
    /// sampling rate is. A candidate with no build identity is never skipped.
    #[test]
    fn only_a_candidate_identical_to_the_live_facts_is_already_live() {
        let stable = Facts {
            build: Some("b-1".into()),
            crons: Some(vec![]),
            migrations: BTreeMap::from([("DB".into(), vec!["0001.sql".into()])]),
            ..Facts::default()
        };
        assert!(already_live(&stable.clone(), &stable));
        // Only the sampling rate differs: still the same Worker.
        let resampled = Facts {
            trace_sample: Some(1000),
            ..stable.clone()
        };
        assert!(already_live(&resampled, &stable));
        // The same sources, a changed config: not live.
        let with_cron = Facts {
            crons: Some(vec!["*/5 * * * *".into()]),
            ..stable.clone()
        };
        let with_migration = Facts {
            migrations: BTreeMap::from([("DB".into(), vec!["0001.sql".into(), "0002.sql".into()])]),
            ..stable.clone()
        };
        let with_binding = Facts {
            ids: BTreeMap::from([("KV".into(), "kv-2".into())]),
            ..stable.clone()
        };
        for changed in [with_cron, with_migration, with_binding] {
            assert!(!already_live(&changed, &stable), "{changed:?}");
        }
        // No build identity to compare: an unknown is not a match.
        let unbuilt = Facts {
            build: None,
            ..stable.clone()
        };
        assert!(!already_live(&unbuilt, &unbuilt));
    }

    /// The managed edge keys are mint-if-missing secrets like the others: one a Worker lacks is
    /// a secret the run would set, and a Worker holding them all stays splittable.
    #[test]
    fn a_missing_edge_key_is_a_secret_the_run_would_set() {
        let mut p = project("edgekeys", &["shop-pricing", "shop-orders"]);
        p.resources.get_mut("shop-orders").unwrap().binds_to = vec!["shop-pricing".into()];
        let edges = crate::deploy::secrets::project_edges(&p.resources);
        let pricing_keys = crate::deploy::secrets::edge_keys_of("shop-pricing", &edges);
        let orders_keys = crate::deploy::secrets::edge_keys_of("shop-orders", &edges);
        assert!(!pricing_keys.is_empty() && !orders_keys.is_empty());
        let mut fake = live(&p, &["shop-pricing", "shop-orders"]);
        let report = p.plan(Ok(&fake));
        assert_eq!(
            codes(&report),
            ["bynk.split.secrets", "bynk.split.secrets"],
            "{:?}",
            report.refusals
        );
        assert_eq!(
            report.refusals[0].subject["secrets"],
            serde_json::json!(pricing_keys)
        );
        fake.secrets.insert(
            "shop-pricing".into(),
            Ok(pricing_keys.iter().cloned().collect()),
        );
        fake.secrets.insert(
            "shop-orders".into(),
            Ok(orders_keys.iter().cloned().collect()),
        );
        let held = p.plan(Ok(&fake));
        assert!(held.refusals.is_empty(), "{:?}", held.refusals);
    }

    /// A Worker in an agent move under way in the ledger is refused `bynk.split.move_open`, whatever
    /// else is true of it; one outside the move is not.
    #[test]
    fn a_worker_in_an_open_agent_move_is_refused() {
        let mut p = project("moveopen", &["shop-pricing", "shop-orders"]);
        p.lock = toml::from_str(
            r#"
version = 2

[[environments.default.agent_moves]]
move = "m1"
step = "received"
started = "2026-12-07T10:00:00Z"
bynk = "0.909.12"

[environments.default.agent_moves.deployments]
shop-orders = "d1"

[[environments.default.agent_moves.moves]]
context = "shop.orders"
classes = ["Cart"]
from_worker = "shop-orders"
from_script = "shop-orders"
to_worker = "shop-pricing"
to_script = "shop-pricing"
"#,
        )
        .unwrap();
        let fake = live(&p, &["shop-pricing", "shop-orders"]);
        let report = p.plan(Ok(&fake));
        assert!(
            codes(&report).contains(&"bynk.split.move_open"),
            "{:?}",
            codes(&report)
        );
        let outside = project("moveclear", &["shop-pricing"]);
        let fake = live(&outside, &["shop-pricing"]);
        assert!(outside.plan(Ok(&fake)).refusals.is_empty());
    }

    /// A resume says the candidate is already uploaded.
    #[test]
    fn a_resume_says_it_routes_to_the_uploaded_candidate() {
        let at = ("shop-orders".to_string(), vec!["shop.orders".to_string()]);
        let resume = PlanSplit::planned(
            at.clone(),
            ("s1".into(), Some("c1".into())),
            Planned::Start { percentage: 10 },
        );
        assert_eq!(
            resume.line(),
            "shop-orders  would route 10% to the uploaded candidate c1 (stable s1)"
        );
        let fresh = PlanSplit::planned(at, ("s1".into(), None), Planned::Start { percentage: 10 });
        assert!(fresh.line().contains("would upload a candidate"));
    }

    /// An `--accept-schema-ahead` binding no Worker of the run declares warns, and one that does not.
    #[test]
    fn an_assertion_about_a_binding_nobody_declares_warns() {
        let mut p = project("acceptunused", &["shop-orders"]);
        p.resources.get_mut("shop-orders").unwrap().d1_databases =
            vec![crate::deploy::config::D1Decl {
                binding: "DB".into(),
                name: "shop-orders".into(),
                migrations: vec![],
                jurisdiction: None,
            }];
        let fake = live(&p, &["shop-orders"]);
        let workers_dir = p.root.join("workers");
        let accepted = ["DB".to_string(), "Db".to_string()];
        let report = plan_start(
            &Cx {
                environment: "default",
                project_root: &p.root,
                workers_dir: &workers_dir,
                order: &p.order,
                resources: &p.resources,
                lock: &p.lock,
                percentage: 10,
                accepted_schema_ahead: &accepted,
                supplied_secrets: &Supplied::default(),
            },
            Ok(&fake),
        );
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert_eq!(
            report.warnings[0].code,
            "bynk.split.accept_schema_ahead_unused"
        );
        assert_eq!(report.warnings[0].subject["binding"], "Db");
    }

    fn shape(ret: &str) -> bynk_check::contract_compat::ServiceShape {
        use bynk_check::contract_compat::{ServiceShape, Shape};
        ServiceShape {
            name: "price".into(),
            params: vec![("sku".into(), Shape::Base("Text".into()))],
            ret: Shape::Base(ret.into()),
        }
    }

    /// Write `worker`'s build manifest: what it provides (service price at `provides`) and what it
    /// expects of `shop.pricing`'s price (at `expects`), each with its shape.
    fn write_manifest(p: &Project, worker: &str, provides: Option<&str>, expects: Option<&str>) {
        let mut manifest = serde_json::json!({ "version": 1 });
        if let Some(ret) = provides {
            manifest["provides"] = serde_json::json!({ "price": shape(ret).hash() });
            manifest["provides_shapes"] = serde_json::json!({ "price": shape(ret).to_text() });
        }
        if let Some(ret) = expects {
            manifest["expects"] =
                serde_json::json!({ "shop.pricing": { "price": shape(ret).hash() } });
            manifest["expects_shapes"] =
                serde_json::json!({ "shop.pricing": { "price": shape(ret).to_text() } });
        }
        let dir = p.root.join("workers").join(worker);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(bynk_emit::emitter::contracts::CONTRACTS_MANIFEST),
            manifest.to_string(),
        )
        .unwrap();
    }

    /// The live version of a Worker, whose facts provide `provides` and expect `expects` of price.
    fn live_with_contracts(p: &Project, provides: Option<&str>, expects: Option<&str>) -> Fake {
        let mut fake = live(p, &["shop-pricing", "shop-orders"]);
        // Both Workers already hold their edge keys, so nothing is set.
        let edges = crate::deploy::secrets::project_edges(&p.resources);
        for worker in ["shop-pricing", "shop-orders"] {
            fake.secrets.insert(
                worker.to_string(),
                Ok(crate::deploy::secrets::edge_keys_of(worker, &edges)
                    .into_iter()
                    .collect()),
            );
        }
        let edit = |worker: &str, fake: &mut Fake, f: &dyn Fn(&mut Facts)| {
            let key = (worker.to_string(), "s1".to_string());
            let mut facts = Facts::decode(&fake.facts[&key]).unwrap();
            f(&mut facts);
            fake.facts.insert(key, facts.encode().unwrap());
        };
        edit("shop-pricing", &mut fake, &|f| {
            f.provides = provides
                .map(|r| BTreeMap::from([("price".to_string(), shape(r).hash())]))
                .unwrap_or_default();
        });
        edit("shop-orders", &mut fake, &|f| {
            f.expects = expects
                .map(|r| {
                    BTreeMap::from([(
                        "shop.pricing".to_string(),
                        BTreeMap::from([("price".to_string(), shape(r).hash())]),
                    )])
                })
                .unwrap_or_default();
        });
        fake
    }

    /// §6.2 through the plan: a callee candidate that is breaking for its live caller is refused
    /// for each pair that can meet (the stable caller and the candidate caller), nothing
    /// uploaded; a candidate that changes nothing for the caller passes.
    #[test]
    fn a_callee_candidate_breaking_for_its_callers_is_refused_pair_by_pair() {
        let mut p = project("edges", &["shop-pricing", "shop-orders"]);
        p.resources.get_mut("shop-orders").unwrap().binds_to = vec!["shop-pricing".into()];
        // The live callee's shape is filed in the ledger, as a push files it.
        p.lock.record_shapes(
            BTreeMap::from([("price".to_string(), shape("Int").to_text())]),
            BTreeMap::new(),
        );
        // The callee's new build returns Bool; the caller's build still expects Int.
        write_manifest(&p, "shop-pricing", Some("Bool"), None);
        write_manifest(&p, "shop-orders", None, Some("Int"));
        let fake = live_with_contracts(&p, Some("Int"), Some("Int"));
        let report = p.plan(Ok(&fake));
        let breaking: Vec<&str> = report
            .refusals
            .iter()
            .filter(|e| e.code == "bynk.split.contract_breaking")
            .map(|e| e.message.as_str())
            .collect();
        assert_eq!(breaking.len(), 2, "{:?}", report.refusals);
        assert!(breaking[0].contains("shop-orders stable against shop-pricing candidate"));
        assert!(breaking[1].contains("shop-orders candidate against shop-pricing candidate"));
        // The callee's candidate is the same as its stable: no pair differs.
        write_manifest(&p, "shop-pricing", Some("Int"), None);
        let report = p.plan(Ok(&fake));
        assert!(report.refusals.is_empty(), "{:?}", report.refusals);
        // The live contracts' shape is on record nowhere (neither in the ledger nor in the new
        // builds) and the hashes differ: unknown, never a pass.
        write_manifest(&p, "shop-pricing", Some("Bool"), None);
        let fake = live_with_contracts(&p, Some("Text"), Some("Text"));
        let report = p.plan(Ok(&fake));
        assert!(
            report
                .refusals
                .iter()
                .any(|e| e.code == "bynk.split.contract_unknown"),
            "{:?}",
            report.refusals
        );
    }

    // ---- `--promote` (§8.1) ----------------------------------------------------------------

    fn promote_plan(p: &Project, reads: Result<&dyn SplitReads, &CloudflareError>) -> Report {
        let workers_dir = p.root.join("workers");
        super::super::split_promote::plan_promote(
            &Cx {
                environment: "default",
                project_root: &p.root,
                workers_dir: &workers_dir,
                order: &p.order,
                resources: &p.resources,
                lock: &p.lock,
                percentage: 0,
                accepted_schema_ahead: &[],
                supplied_secrets: &Supplied::default(),
            },
            reads,
        )
    }

    /// A project whose `workers` each have a recorded split (stable `s1`, candidate `c1`, at 10%),
    /// open on the account too, with both versions' facts readable.
    fn open_splits(tag: &str, workers: &[&str]) -> (Project, Fake) {
        let mut p = project(tag, workers);
        let mut fake = live(&p, workers);
        for worker in workers {
            p.lock.record_split(
                "default",
                worker,
                crate::deploy::ledger::SplitRecord {
                    stable: "s1".into(),
                    candidate: "c1".into(),
                    percentage: 10,
                    ..Default::default()
                },
            );
            fake.deployments.insert(
                worker.to_string(),
                Ok(vec![deployment(&[("s1", 90), ("c1", 10)])]),
            );
            fake.facts
                .insert((worker.to_string(), "c1".into()), p.stable_facts(worker));
        }
        (p, fake)
    }

    #[test]
    fn promoting_open_splits_is_planned_for_each_worker() {
        let (p, fake) = open_splits("promote", &["shop-pricing", "shop-orders"]);
        let report = promote_plan(&p, Ok(&fake));
        assert!(report.refusals.is_empty(), "{:?}", report.refusals);
        let json = serde_json::to_value(&report.splits).unwrap();
        assert_eq!(json.as_array().unwrap().len(), 2);
        for entry in json.as_array().unwrap() {
            assert_eq!(entry["state"], "would_promote");
            assert_eq!(entry["stable"], "s1");
            assert_eq!(entry["candidate"], "c1");
            assert_eq!(entry["percentage"], 10);
            assert_eq!(entry["source"], "account");
        }
        assert_eq!(
            report.splits[0].line(),
            "shop-pricing  stable s1  candidate c1  10%  would promote the candidate to 100%"
        );
    }

    #[test]
    fn promoting_with_no_split_open_is_none_and_an_unrecorded_one_is_refused() {
        let p = project("promote_none", &["shop-orders"]);
        let fake = live(&p, &["shop-orders"]);
        assert_eq!(codes(&promote_plan(&p, Ok(&fake))), ["bynk.split.none"]);
        // The account has a split the ledger does not record.
        let mut unrecorded = live(&p, &["shop-orders"]);
        unrecorded.deployments.insert(
            "shop-orders".into(),
            Ok(vec![deployment(&[("s1", 90), ("c1", 10)])]),
        );
        assert_eq!(
            codes(&promote_plan(&p, Ok(&unrecorded))),
            ["bynk.split.unrecorded"]
        );
        let missing: CloudflareError = "no token".into();
        assert_eq!(
            codes(&promote_plan(&p, Err(&missing))),
            ["bynk.split.credentials_missing"]
        );
    }

    /// With the stable leaving, the pair of candidates is judged on its own: a callee candidate
    /// that was compatible only because the stable caller was still there is breaking for the
    /// promoted caller (§8.1 step 3).
    #[test]
    fn a_promote_judges_the_candidates_pair_on_its_own() {
        let (mut p, mut fake) = open_splits("promote_edges", &["shop-pricing", "shop-orders"]);
        p.resources.get_mut("shop-orders").unwrap().binds_to = vec!["shop-pricing".into()];
        p.lock.record_shapes(
            BTreeMap::from([
                ("int".to_string(), shape("Int").to_text()),
                ("bool".to_string(), shape("Bool").to_text()),
            ]),
            BTreeMap::new(),
        );
        let edit = |worker: &str, fake: &mut Fake, f: &dyn Fn(&mut Facts)| {
            let key = (worker.to_string(), "c1".to_string());
            let mut facts = Facts::decode(&fake.facts[&key]).unwrap();
            f(&mut facts);
            fake.facts.insert(key, facts.encode().unwrap());
        };
        // The promoted callee provides Bool; the promoted caller still expects Int.
        edit("shop-pricing", &mut fake, &|f| {
            f.provides = BTreeMap::from([("price".to_string(), shape("Bool").hash())]);
        });
        edit("shop-orders", &mut fake, &|f| {
            f.expects = BTreeMap::from([(
                "shop.pricing".to_string(),
                BTreeMap::from([("price".to_string(), shape("Int").hash())]),
            )]);
        });
        let report = promote_plan(&p, Ok(&fake));
        assert_eq!(
            codes(&report),
            ["bynk.split.contract_breaking"],
            "{:?}",
            report.refusals
        );
        assert!(
            report.refusals[0]
                .message
                .contains("shop-orders candidate against shop-pricing candidate")
        );
    }

    /// Every Worker of the project already holds its edge keys, so no run would set one.
    fn hold_edge_keys(p: &Project, fake: &mut Fake) {
        let edges = crate::deploy::secrets::project_edges(&p.resources);
        for worker in p.resources.keys() {
            fake.secrets.insert(
                worker.clone(),
                Ok(crate::deploy::secrets::edge_keys_of(worker, &edges)
                    .into_iter()
                    .collect()),
            );
        }
    }

    /// A peer outside the run with no contracts in the ledger (a push from before they were
    /// recorded) cannot be judged: refused as unknown, naming that peer, never passed.
    #[test]
    fn a_peer_with_no_recorded_contracts_is_unknown_and_named() {
        let mut p = project("peer_unrecorded", &["shop-pricing", "shop-orders"]);
        // Only the callee is in the run; its caller is live, recorded as deployed with no contracts.
        p.order = vec!["shop-pricing".into()];
        p.resources.get_mut("shop-orders").unwrap().binds_to = vec!["shop-pricing".into()];
        p.lock = toml::from_str(
            "version = 1\n\n[environments.default.workers.shop-orders]\ndeployed = true\n",
        )
        .unwrap();
        write_manifest(&p, "shop-pricing", Some("Int"), None);
        let mut fake = live(&p, &["shop-pricing"]);
        hold_edge_keys(&p, &mut fake);
        let report = p.plan(Ok(&fake));
        let unknown: Vec<&Entry> = report
            .refusals
            .iter()
            .filter(|e| e.code == "bynk.split.contract_unknown")
            .collect();
        assert_eq!(unknown.len(), 1, "{:?}", report.refusals);
        assert!(
            unknown[0]
                .message
                .contains("no contracts are recorded for shop-orders"),
            "{}",
            unknown[0].message
        );
        assert_eq!(unknown[0].subject["caller"], "shop-orders");
    }

    /// A recorded split whose candidate contracts were never written (empty beside a stable that
    /// provides services) is unknown, not "provides nothing": never reported as breaking.
    #[test]
    fn a_split_recorded_without_its_candidates_contracts_is_unknown_not_breaking() {
        let mut p = project("split_no_contracts", &["shop-pricing", "shop-orders"]);
        // The callee has a recorded split; only its caller is in the run.
        p.order = vec!["shop-orders".into()];
        p.resources.get_mut("shop-orders").unwrap().binds_to = vec!["shop-pricing".into()];
        let price = shape("Int").hash();
        p.lock = toml::from_str(&format!(
            "version = 1\n\n[environments.default.workers.shop-pricing]\ndeployed = true\ncontracts = {{ price = \"{price}\" }}\nexpects = {{}}\n\n[environments.default.splits.shop-pricing]\nstable = \"s1\"\ncandidate = \"c1\"\npercentage = 10\n"
        ))
        .unwrap();
        write_manifest(&p, "shop-orders", None, Some("Int"));
        let mut fake = live(&p, &["shop-orders"]);
        hold_edge_keys(&p, &mut fake);
        let report = p.plan(Ok(&fake));
        let codes: Vec<&str> = report.refusals.iter().map(|e| e.code.as_str()).collect();
        assert!(codes.contains(&"bynk.split.contract_unknown"), "{codes:?}");
        assert!(
            !codes.contains(&"bynk.split.contract_breaking"),
            "{codes:?}"
        );
        let named = report
            .refusals
            .iter()
            .find(|e| e.code == "bynk.split.contract_unknown")
            .unwrap();
        assert!(named.message.contains("shop-pricing"), "{}", named.message);
    }

    /// A foreign caller is checked against every version of the callee through the plan: one that
    /// calls at a contract the callee candidate does not provide is refused.
    #[test]
    fn a_foreign_caller_is_checked_against_the_callee_candidate_through_the_plan() {
        let p = project("foreign", &["shop-pricing"]);
        // The candidate provides Bool; the foreign caller calls at Int.
        write_manifest(&p, "shop-pricing", Some("Bool"), None);
        let mut fake = live(&p, &["shop-pricing"]);
        let key = ("shop-pricing".to_string(), "s1".to_string());
        let mut facts = Facts::decode(&fake.facts[&key]).unwrap();
        facts.provides = BTreeMap::from([("price".to_string(), shape("Int").hash())]);
        facts.foreign = BTreeMap::from([(
            "Billing".to_string(),
            BTreeMap::from([("price".to_string(), shape("Int").hash())]),
        )]);
        fake.facts.insert(key, facts.encode().unwrap());
        let report = p.plan(Ok(&fake));
        let foreign: Vec<&Entry> = report
            .refusals
            .iter()
            .filter(|e| e.message.contains("foreign caller `Billing`"))
            .collect();
        assert_eq!(foreign.len(), 1, "{:?}", report.refusals);
        assert_eq!(foreign[0].code, "bynk.split.contract_unknown");
        assert!(foreign[0].message.contains("candidate"));
    }
}
