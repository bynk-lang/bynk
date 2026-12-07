//! #5130 (slice 3b-1): the plan of `bynk deploy --percentage N`, which `--dry-run` and
//! `--format json` show and a real run is refused after (`bynk.split.not_yet`, until slice 4
//! applies it). `design/tracks/gradual-deployments.md` §5.3, §6, §7.3.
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
use crate::deploy::split_checks::{self, AccountState, Disposition, Run, Sides};

use super::splits::{PlanSplit, Planned};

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
    pub(super) supplied_secrets: &'a [String],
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
        let mut secret_changes: Vec<String> = cx.supplied_secrets.to_vec();
        let mut secrets_unreadable = false;
        let wanted = wanted_secrets(declared, worker, &edges);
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
        report.refusals.extend(verdict.findings.refusals);
        report.warnings.extend(verdict.findings.warnings);
        let stable_id = read
            .as_ref()
            .and_then(|r| r.stable_version.clone())
            .unwrap_or_default();
        let at = (name.clone(), members(declared, worker));
        let candidate_id = ledger.map(|l| l.candidate.clone());
        match verdict.disposition {
            Disposition::Refused => {}
            Disposition::WouldStart | Disposition::WouldResume => {
                report.splits.push(PlanSplit::planned(
                    at,
                    (stable_id, candidate_id),
                    Planned::Start {
                        percentage: cx.percentage,
                    },
                ))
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
fn members(declared: &Resources, worker: &str) -> Vec<String> {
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
    .attached(cx.project_root, worker)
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
                    supplied_secrets: &[],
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
                supplied_secrets: &[],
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

    /// A secret the user supplied is refused whatever the account holds.
    #[test]
    fn a_supplied_secret_is_refused() {
        let p = project("supplied", &["shop-orders"]);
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
                supplied_secrets: &["--secret STRIPE_KEY".to_string()],
            },
            Ok(&fake),
        );
        assert_eq!(codes(&report), ["bynk.split.secrets"]);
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
                supplied_secrets: &[],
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
}
