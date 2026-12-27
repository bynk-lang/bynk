use super::run::DeployFormat;
use super::run::DeployOptions;
use crate::cloudflare::CloudflareError;
use crate::deploy::agent_move::agent_state_note;
use crate::deploy::config::DurableObject;
use crate::deploy::config::Resources;
use crate::deploy::config::analytics_dataset_name;
use crate::deploy::config::deployed_worker_name;
use crate::deploy::hyperdrive;
use crate::deploy::kind::LedgerView;
use crate::deploy::kind::Lives;
use crate::deploy::kind::PlanAiSearch;
use crate::deploy::kind::PlanContainer;
use crate::deploy::kind::PlanCx;
use crate::deploy::kind::PlanD1;
use crate::deploy::kind::PlanEventQueue;
use crate::deploy::kind::PlanHyperdrive;
use crate::deploy::kind::PlanKv;
use crate::deploy::kind::PlanMtlsCertificate;
use crate::deploy::kind::PlanQueue;
use crate::deploy::kind::PlanR2;
use crate::deploy::kind::PlanRateLimit;
use crate::deploy::kind::PlanStoredSecret;
use crate::deploy::kind::PlanVectorize;
use crate::deploy::kind::ProjectCx;
use crate::deploy::kind::Slot;
use crate::deploy::kind::WorkerSteps;
use crate::deploy::kind::check_kind_lines;
use crate::deploy::kind::fill_kind_lines;
use crate::deploy::kind::kind_listings;
use crate::deploy::kind::kind_name_problem;
use crate::deploy::kind::kind_unrecordable_in_ci;
use crate::deploy::kind::short_kind_lines;
use crate::deploy::kind::short_kind_orphans;
use crate::deploy::ledger::DeployLock;
use crate::deploy::ledger::Orphans;
use crate::deploy::ledger::UNRESTRICTED_AGENT;
use crate::deploy::ledger::confirm_deletion_prompt;
use crate::deploy::ledger::find_orphans;
use crate::deploy::secrets::Origin;
use crate::deploy::secrets::SecretSource;
use crate::deploy::secrets::WantedSecret;
use crate::deploy::secrets::project_edges;
use crate::deploy::secrets::wanted_secrets;
use crate::deploy::secrets::{Edge, edge_keys_of};
use bynk_driver::emsg;
use serde::Serialize;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::io;
use std::io::{IsTerminal, Write};
use std::path::Path;

/// The whole-project plan (slice 2). `order` is the upload order, dependencies
/// first; `contexts` carries it with each context's own actions. Slice 0's
/// single-worker `Plan` is the one-element case of this.
#[derive(Debug, Serialize)]
pub(crate) struct Plan<'a> {
    environment: &'a str,
    /// #3797: why the run cannot go ahead, as entries a client reads without matching stderr. A
    /// plan that is printed with entries here exits non-zero. Always present, so a client reads
    /// one shape.
    refusals: Vec<super::Entry>,
    /// #3797: what the run says about itself but goes ahead with.
    warnings: Vec<super::Entry>,
    /// Slice 5: every ledger entry this environment no longer declares, by
    /// its ledger key, which is what `--prune` deletes by. Not serialised:
    /// the plan shows [`Plan::shown_orphans`].
    #[serde(skip)]
    pub(crate) orphans: Orphans,
    /// The same orphans as the account names them (#2028): a queue or Worker
    /// under its [`env_qualify`](crate::deploy::config::env_qualify)d name. Printed before the per-context
    /// breakdown, so an orphan is seen before what's actually being pushed.
    #[serde(rename = "orphans")]
    pub(super) shown_orphans: Orphans,
    /// The resolved upload order — the plan's headline, since Cloudflare
    /// rejects a Worker uploaded before its binding target. Each Worker by
    /// its [`deployed_worker_name`] (#2028).
    pub(super) order: Vec<String>,
    pub(crate) contexts: Vec<ContextPlan<'a>>,
    /// #3494: what checking the plan against the account found to say, printed
    /// after it.
    #[serde(skip)]
    account_notes: Vec<String>,
    /// #3943: what a named environment takes from `default` (its `env(…)`
    /// constants left to `[vars]` or a default, and `Service @worker` and `Email`
    /// values equal to `default`'s). Advisory; present in the JSON only when
    /// there is any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shared_with_default: Vec<super::shared::SharedWithDefault>,
    /// #3565: each agent move set `--move-agent` names, as a `--dry-run` plans it: its moves and
    /// the Workers each phase pushes. Present only when there is one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    moves: Vec<crate::deploy::move_sets::PlannedSet>,
    /// #3790: the fraction of requests the environment's deployed Workers record a request trace
    /// for (`[deploy.environments.<env>] trace_sample`). Present only when it is above zero, so a
    /// plan for an environment that traces nothing is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    trace_sample: Option<f64>,
    /// #5127: the gradual deployments the ledger records as open in this environment. Present only
    /// when there is one, so the plan of a project with no split is the document it always was.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    splits: Vec<super::splits::PlanSplit>,
}

/// #3786: a Worker's triggers. The crons, the `workers_dev` setting and the queue consumers are
/// what the emitted `wrangler.toml` declares; the routes and custom domains are the group's own
/// `[deploy.workers.<key>]` entry, which the push attaches after the upload, in the default
/// environment only (#5678). All lists are present, empty when there is none, so a client reads
/// one shape.
#[derive(Debug, Default, Serialize)]
pub(crate) struct PlanTriggers {
    /// Cron schedules (`[triggers] crons`), sorted.
    pub(crate) crons: Vec<String>,
    /// Route patterns the Worker is attached to (`pay.example.com/*`).
    pub(crate) routes: Vec<String>,
    /// Custom domains the Worker is attached to.
    pub(crate) custom_domains: Vec<String>,
    /// #5678: whether the group names routes or custom domains that this named environment does
    /// not claim. For the readable plan, which says why none is listed.
    #[serde(skip)]
    pub(crate) left_to_default: bool,
    /// `workers_dev`, when the config sets it; left out when it does not, which leaves it to
    /// Wrangler's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) workers_dev: Option<bool>,
    /// The queues the Worker consumes, as their account names (environment-qualified), sorted.
    pub(crate) queue_consumers: Vec<String>,
}

/// #4965: the static assets a Worker uploads with its code, from the build's staged directory.
///
/// `directory` is relative to the build output (`workers/<worker>/assets`), the folder
/// `bynk build --target workers` stages from the project's `asset` declarations and the emitted
/// `wrangler.toml`'s `[assets]` block points at. `files` and `bytes` count the files Cloudflare
/// serves: the emitted `_headers` is not one (Cloudflare: "this file will not itself be served as a
/// static asset, but will instead be parsed by Workers",
/// <https://developers.cloudflare.com/workers/static-assets/headers/>), so it is left out of both.
///
/// `action` is `create` only where the plan can know it offline: the Worker is not yet deployed in
/// this environment, so every file uploads. Otherwise it is left out. The ledger records no asset
/// hashes (#3072) and Cloudflare decides per file at upload time, through its assets-upload
/// session, which of them are new, so a dry run cannot tell an update from no change, and never
/// says either.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct PlanAssets {
    pub(crate) directory: String,
    pub(crate) files: u64,
    pub(crate) bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) action: Option<&'static str>,
}

/// The files directly under a Worker's assets directory that configure serving rather than being
/// served (see [`PlanAssets`]); a file of that name deeper down is an ordinary asset.
const ASSET_CONFIG_FILES: [&str; 2] = ["_headers", "_redirects"];

/// Count the served files under `dir` and their bytes: regular files, at any depth, minus the
/// root's [`ASSET_CONFIG_FILES`]. `None` when the directory is absent.
fn count_assets(dir: &std::path::Path) -> std::io::Result<Option<(u64, u64)>> {
    if !dir.is_dir() {
        return Ok(None);
    }
    let (mut files, mut bytes) = (0, 0);
    let mut pending = vec![(dir.to_path_buf(), true)];
    while let Some((folder, is_root)) = pending.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if meta.is_dir() {
                pending.push((entry.path(), false));
            } else if meta.is_file() {
                let name = entry.file_name();
                let config = is_root && ASSET_CONFIG_FILES.iter().any(|c| name == *c);
                if !config {
                    files += 1;
                    bytes += meta.len();
                }
            }
        }
    }
    Ok(Some((files, bytes)))
}

#[derive(Debug, Serialize)]
pub(crate) struct ContextPlan<'a> {
    /// The Worker this context deploys as: its [`deployed_worker_name`] in
    /// this environment, the name the push hands Wrangler (#2028).
    pub(crate) worker: String,
    /// #3786: the contexts this Worker holds: a `[deploy.workers.<key>]` group's members in the
    /// manifest's order, or the one context of a Worker that is its own.
    pub(crate) contexts: Vec<String>,
    /// #3786: what makes the Worker run, as the push will configure it.
    pub(crate) triggers: PlanTriggers,
    /// #3786: this Worker is a `[deploy.workers.<key>]` group (even of one context), so its name
    /// does not say which contexts it holds. Not serialised: `contexts` says.
    #[serde(skip)]
    grouped: bool,
    /// Size of the bundle Wrangler would upload for this Worker.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<crate::bundle_size::BundleSize>,
    /// #4965: the static assets the Worker uploads with its code; left out when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) assets: Option<PlanAssets>,
    /// One line per KV namespace the Worker binds: the bare `KV` first, then
    /// each derived instance in binding order (S4b, #1967). Empty for a
    /// context with no KV. Filled by [`Kv`](crate::deploy::kind::Kv) (1D.1a, #3929).
    pub(crate) kv: Vec<PlanKv<'a>>,
    /// P5 (#2323): one line per R2 bucket the Worker binds, in binding order. Filled by [`R2`](crate::deploy::kind::R2)
    /// (1D.1b, #3929).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) r2: Vec<PlanR2<'a>>,
    /// #3479: one line per Vectorize index the Worker binds, in binding order. Filled by
    /// [`Vectorize`](crate::deploy::kind::Vectorize) (1D.1c, #3929).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) vectorize: Vec<PlanVectorize<'a>>,
    /// P4a (#2602): one line per D1 database the Worker binds, in binding
    /// order. Filled by [`D1`](crate::deploy::kind::D1) (1D.1b, #3929).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) d1: Vec<PlanD1<'a>>,
    /// #3319: one line per Hyperdrive config the Worker binds (a `Postgres`
    /// instance), in binding order. Never the connection string. Filled by [`Hyperdrive`](crate::deploy::kind::Hyperdrive)
    /// (1D.1c, #3929).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) hyperdrive: Vec<PlanHyperdrive<'a>>,
    /// P3 (#2342): one line per rate limiter the Worker binds, in binding
    /// order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) ratelimits: Vec<PlanRateLimit<'a>>,
    /// One line per queue this context consumes or (P2, #2578) sends to, in
    /// name order.
    pub(crate) queues: Vec<PlanQueue>,
    /// #3898 (3c): one line per event queue and event dead-letter queue of this context's
    /// subscribing services, in name order: event delivery's, not the project's queues.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) event_queues: Vec<PlanEventQueue>,
    /// P3b (#2582): one line per Analytics Engine dataset the Worker writes
    /// to, in binding order. No action: the platform creates a dataset on its
    /// first write, and Bynk never deletes one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) datasets: Vec<PlanDataset<'a>>,
    /// #3301: one line per Secrets Store secret the Worker reads, in binding
    /// order. Linked: found on the account before the push, never created,
    /// never deleted. Whether it exists is asked after authenticating, so the
    /// plan, which stays offline under `--dry-run`, does not claim it. Filled by
    /// [`StoredSecret`](crate::deploy::kind::StoredSecret) (1D.1e, #3929).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) stored_secrets: Vec<PlanStoredSecret<'a>>,
    /// #3480: one line per AI Search instance the Worker queries, in binding
    /// order. Linked: found on the account before the push, never created,
    /// never deleted, and asked after authenticating, so the plan does not
    /// claim it exists. Filled by [`AiSearch`](crate::deploy::kind::AiSearch) (1D.1e, #3929).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) ai_search: Vec<PlanAiSearch<'a>>,
    /// #3513 A: one line per mTLS certificate the Worker presents, in binding order. Linked: found
    /// on the account before the push and never uploaded, and asked after authenticating, so the
    /// plan, which stays offline under `--dry-run`, does not claim it exists. Filled by
    /// [`MtlsCertificate`](crate::deploy::kind::MtlsCertificate) (1D.1e, #3929).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) mtls_certificates: Vec<PlanMtlsCertificate<'a>>,
    /// #1796: one line per Durable Object class the push declares in
    /// `exports`, in class-name order. Empty for a context with no agent and
    /// no events fan-out.
    pub(super) durable_objects: Vec<PlanDurableObject<'a>>,
    /// #3477: one line per container, in class-name order: where its image comes
    /// from and the instance type Bynk passes when it starts. The application
    /// itself is `wrangler deploy`'s to reconcile, which the line says. Filled by
    /// [`ContainerImage`](crate::deploy::kind::ContainerImage) (1D.1e, #3929).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) containers: Vec<PlanContainer<'a>>,
    /// State-migrations S3 (#2248): each class an `agent New replaces Old`
    /// renames — the push moves its stored data. In old-name order.
    #[serde(
        rename = "durable_objects_renamed",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) renamed_durable_objects: Vec<PlanDurableObjectRename<'a>>,
    /// State-migrations S3 (#2248): each class a `removed agent` deletes, as
    /// `<context>.<Class>` — the name `--confirm-delete` takes. Irreversible.
    #[serde(
        rename = "durable_objects_deleted",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) deleted_durable_objects: Vec<PlanDeletion>,
    /// #3819: each agent class whose `@jurisdiction` differs from the one it was last pushed
    /// under. Its Durable Object ids change, so every existing instance is orphaned:
    /// destructive, and refused unless `--confirm-jurisdiction` names it.
    #[serde(
        rename = "durable_objects_jurisdiction_changed",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) jurisdiction_changes: Vec<PlanJurisdictionChange>,
    /// One line per secret this run will set on this context, in name order.
    secrets: Vec<PlanSecret>,
    /// False when this context reads at least one secret the compiler cannot
    /// name — a computed `Secrets.get` argument, or an adapter binding `given`
    /// `bynk.Secrets` (#1976) — so `secrets` is **not** everything it reads
    /// (ADR 0196 D2).
    ///
    /// Carried in the machine surface as well as the human one, because this is
    /// the field that stops a CI job trusting a short list — the failure the
    /// whole increment exists to prevent is a reader taking silence for absence.
    secrets_complete: bool,
    /// #4683: each queue this Worker stops consuming with this push, detached before it, since
    /// Cloudflare refuses a version without a queue handler while the queue lists the Worker.
    /// From the ledger only; a Worker with no record of what it consumed is checked against the
    /// account by the push, which says what it detached.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) consumer_detaches: Vec<crate::deploy::kind::PlanConsumerDetach>,
    /// `deploy` first time, `redeploy` when the ledger has pushed it before —
    /// the honest word, since a re-run re-pushes rather than skipping.
    pub(super) action: &'static str,
    /// The workers this one binds to, in the emitted config, each by its
    /// [`deployed_worker_name`] — the target the push's Service Binding names.
    pub(super) binds_to: Vec<String>,
    /// Interop I5 (#1972): its Service Bindings to Workers outside the
    /// project, in binding order. Bound, never provisioned.
    foreign_services: Vec<PlanForeignService<'a>>,
    /// #3328: the addresses the Worker's `from email` services claim, in address
    /// order. Advisory: wrangler reconciles the Email Routing rules to this list
    /// on the push, so one no longer listed loses its rule.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    email_addresses: Vec<&'a str>,
    /// #3328: addresses the last push carried that this one no longer lists.
    /// Wrangler deletes their rules, so mail to them would bounce: the run is
    /// refused unless `--prune` confirms it ([`confirm_address_removals`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    removed_email_addresses: Vec<String>,
    /// #3883: the named environment this Worker has `from email` addresses in the source for
    /// but claims none in, because `[deploy.email]` maps it none. Its push leaves
    /// `addresses` out, which Wrangler reads as "change no Email Routing rule".
    #[serde(skip_serializing_if = "Option::is_none")]
    email_unclaimed: Option<&'a str>,
    /// #3883: the addresses the last push of an environment that now claims none carried.
    /// Their Email Routing rules are still live (an omitted `addresses` changes no rule) and
    /// still point at this Worker, which no longer accepts mail to them. Kept in the ledger.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    email_left_in_place: Vec<String>,
    /// 1D.2b (#4001): what the apply executes for this context. Never printed.
    #[serde(skip)]
    pub(crate) steps: WorkerSteps<'a>,
}

impl<'a> ContextPlan<'a> {
    /// The steps the apply executes for this context ([`apply_worker`](crate::deploy::apply::apply_worker)).
    pub(crate) fn steps(&self) -> &WorkerSteps<'a> {
        &self.steps
    }
}

/// Interop I5 (#1972): one Service Binding to a foreign Worker. No action:
/// `bynk deploy` neither creates nor changes the Worker. Whether it exists is
/// asked of the account after authenticating, so `--dry-run` stays offline
/// and the plan never claims it.
#[derive(Debug, Serialize)]
struct PlanForeignService<'a> {
    binding: &'a str,
    worker: &'a str,
}

/// P3b (#2582): one Analytics Engine dataset.
#[derive(Debug, Serialize)]
pub(super) struct PlanDataset<'a> {
    /// `ANALYTICS_<SNAKE>`.
    binding: &'a str,
    /// The dataset's account-facing name, [`analytics_dataset_name`]d.
    pub(super) dataset: String,
}

/// One secret the run intends to set on one context.
///
/// There is deliberately **no presence field**. Presence is a live question
/// (`wrangler secret list`), and the plan is derived before `deploy`
/// authenticates — which is what keeps `--dry-run` working offline. So the plan
/// says what it will *try*, and the run reports the skip when a secret turns out
/// to be there. The ledger cannot help: it records no secret at all, because a
/// recorded presence could only ever be a stale one (ADR 0195 D1/D4).
#[derive(Debug, Serialize)]
struct PlanSecret {
    /// Owned: the name set is derived (declared ∪ supplied) rather than
    /// borrowed from any one source.
    name: String,
    /// `declared` — the compiler proved a handler reads it. `supplied` — the
    /// user named it. The mark is the floor-not-census contract made legible:
    /// no `declared` line for a `bynk.Secrets` name does **not** mean the
    /// context needs none (ADR 0195 D2).
    origin: Origin,
    /// `set`, or `overwrite` under `--force`. A `set` line may still report a
    /// skip at wire time — see the type's note. #3939: `keep` for an `ApiKey`
    /// actor's pepper on a redeploy, which nothing sets.
    action: &'static str,
    /// #3939: what the run does if a `keep` line's secret turns out to be missing (`mint`), shown
    /// beside the origin as `minted only if missing`; absent on every other line. The plan states
    /// the rule, not presence, which it cannot observe offline.
    #[serde(skip_serializing_if = "Option::is_none")]
    on_missing: Option<&'static str>,
    /// #3939 (slice 3): a managed pepper whose actor declares `previous`: the variable named, which
    /// a pepper `deploy` minted can never fill, since nobody holds its value. Rotation needs a
    /// supplied pepper.
    #[serde(skip_serializing_if = "Option::is_none")]
    rotation_needs_supplied_pepper: Option<String>,
}

/// One context's secret lines: the wanted secrets as the run will attempt them (presence is not
/// knowable here, since the plan runs before auth so `--dry-run` stays offline), then each
/// `SignedCookie` actor's signing key and each `ApiKey` actor's pepper (#3386, #3939), which
/// `deploy` mints when unset. A key the operator supplied is listed once, as `supplied`.
///
/// A pepper is never overwritten by `deploy`, `--force` included (the maintainer's ruling on
/// #4595), so on a Worker the lock records as deployed (its first deploy minted the pepper) its
/// line is `keep … (managed; minted only if missing)`, with or without `--force`. On a first deploy
/// it is `set`. The line states the rule rather than presence, which the plan cannot observe: if
/// the pepper is gone, the run mints it, as `decide_pepper` does for any absent pepper.
/// #4700: what the plan says of each edge-key secret of `worker`. The plan is drawn before the
/// account is read, so it cannot know whether each end already holds its key. A key is only
/// `set` where the run certainly puts it: a Worker not yet deployed, an end the ledger says was
/// keyed against another Worker (a move changed it), or `--force`. Otherwise `deploy` keeps what
/// both ends hold, so the line says the set is conditional rather than promising a write the
/// apply may skip.
fn edge_key_lines(
    mut secrets: Vec<PlanSecret>,
    (worker, edges, order): (&str, &[Edge], &[String]),
    (lock, environment, force): (&DeployLock, &str, bool),
) -> Vec<PlanSecret> {
    if force {
        return secrets;
    }
    for secret in secrets.iter_mut().filter(|s| s.origin == Origin::Managed) {
        let Some(edge) = edges.iter().find(|e| {
            e.ends().is_ok_and(|ends| {
                ends.iter()
                    .any(|(w, key)| *w == worker && *key == secret.name)
            })
        }) else {
            continue;
        };
        let new = !lock.is_deployed(environment, &edge.caller)
            || !lock.is_deployed(environment, &edge.callee)
            // A run that deploys only one end cannot re-key the edge (it keeps what is held).
            || (order.contains(&edge.caller)
                && order.contains(&edge.callee)
                && crate::deploy::edge_keyed::rekey_wanted(lock, environment, edge));
        if !new {
            secret.action = "set if absent or re-keyed";
        }
    }
    secrets
}

/// #4700: a warning for each edge the ledger says was last keyed between other Workers (a move
/// changed one end) that this run cannot re-key because it does not deploy both ends. A silent
/// keep there is the bug itself: the edge answers 401 until a whole-project deploy.
fn unrepaired_edge_notes(
    edges: &[Edge],
    order: &[String],
    lock: &DeployLock,
    environment: &str,
) -> Vec<String> {
    let in_run = |w: &String| order.contains(w);
    edges
        .iter()
        .filter(|e| in_run(&e.caller) != in_run(&e.callee))
        .filter(|e| crate::deploy::edge_keyed::rekey_wanted(lock, environment, e))
        .map(|e| crate::deploy::edge_keyed::unrepaired_warning(environment, e))
        .collect()
}

fn plan_secrets(
    wanted: Vec<WantedSecret>,
    session_keys: &[crate::deploy::config::SessionKey],
    (force, deployed): (bool, bool),
) -> Vec<PlanSecret> {
    let attempt = if force { "overwrite" } else { "set" };
    let mut out: Vec<PlanSecret> = wanted
        .into_iter()
        .map(|want| PlanSecret {
            name: want.name,
            origin: want.origin,
            action: attempt,
            on_missing: None,
            rotation_needs_supplied_pepper: None,
        })
        .collect();
    for key in session_keys {
        if out.iter().any(|s| s.name == key.binding) {
            continue;
        }
        let pepper = key.kind == crate::deploy::config::SessionKeyKind::Pepper;
        let (action, on_missing) = match (pepper, deployed) {
            (true, true) => ("keep", Some("mint")),
            (true, false) => ("set", None),
            (false, _) => (attempt, None),
        };
        out.push(PlanSecret {
            name: key.binding.clone(),
            origin: Origin::Managed,
            action,
            on_missing,
            rotation_needs_supplied_pepper: key.previous.clone().filter(|_| pepper),
        });
    }
    out
}

/// One Durable Object class the push declares (#1796). It replaces the
/// migration-tag line ADR 0194 D1 described: with `exports` there is no tag,
/// only a declared set that Cloudflare reconciles on every deploy.
#[derive(Debug, Serialize)]
pub(super) struct PlanDurableObject<'a> {
    pub(super) class: &'a str,
    /// The backend the config declares (`sqlite`), read from the file rather
    /// than assumed, so the plan and the upload can't disagree.
    pub(super) storage: &'a str,
    /// #3819: the `@jurisdiction` the agent's ids are minted under, when it has one. Not in the
    /// config the push reads: the Worker reaches the namespace through
    /// `namespace.jurisdiction(…)`, and `deploy` records it per class.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) jurisdiction: Option<&'a str>,
    /// Always `Cloudflare`, and that is the point: the field names an owner
    /// other than `bynk`, which is the whole content of the advisory (ADR 0194
    /// D1's principle). A consumer reading the plan learns that this line is
    /// not a claim that the namespace exists or doesn't, without having to
    /// know the ADR.
    pub(super) reconciled_by: &'static str,
}

/// State-migrations S3 (#2248): one Durable Object class rename the push
/// applies through an `exports` tombstone. `already_applied` when an earlier
/// push in this environment carried it (#2276 Decision D): the data has moved,
/// and the declaration is waiting for Cloudflare's `stale_tombstone`.
#[derive(Debug, Serialize)]
pub(super) struct PlanDurableObjectRename<'a> {
    from: &'a str,
    to: &'a str,
    pub(super) already_applied: bool,
}

/// State-migrations S3 (#2248): one `deleted` tombstone the push carries.
/// `already_applied` when an earlier push in this environment carried it (the
/// ledger says so, #2253 review): the declaration is waiting for Cloudflare's
/// `stale_tombstone`, nothing more is destroyed, and no confirmation is asked.
#[derive(Debug, Serialize)]
pub(super) struct PlanDeletion {
    pub(super) class: String,
    pub(super) already_applied: bool,
}

impl PlanDeletion {
    /// #3898 (4b): the retired events fan-out class, which stored nothing.
    fn is_stateless_fanout(&self) -> bool {
        // The plan names a class by its context and its own name (`shop.__EventsFanout`).
        self.class.rsplit('.').next()
            == Some(bynk_emit::emitter::wrangler::EVENTS_FANOUT_CLASS_NAME)
    }
}

/// #3819: one agent class whose `@jurisdiction` changed since its last push: its name as
/// `--confirm-jurisdiction` takes it (`<context>.<Class>`), and the jurisdiction before and
/// after (`none` for the unrestricted namespace).
#[derive(Debug, Serialize)]
pub(super) struct PlanJurisdictionChange {
    pub(super) class: String,
    pub(super) from: String,
    pub(super) to: String,
}

/// State-migrations S3 (#2248): a class's name as `--confirm-delete` takes it,
/// `<context>.<Class>`. A Worker's directory name is its context's qualified
/// name with `.` replaced by `-` (`worker_dir_name`), and an identifier holds
/// no `-`, so the context name is recovered exactly.
fn qualified_class(worker: &str, class: &str) -> String {
    format!("{}.{class}", worker.replace('-', "."))
}

/// What the plan would destroy must be confirmed before anything is pushed: a
/// Durable Object class by name (`--confirm-delete`), and an Email Routing rule
/// by `--prune`.
pub(super) fn confirm_destructive(
    plan: &Plan<'_>,
    opts: &DeployOptions,
    lock: &DeployLock,
) -> bool {
    confirm_deletions(plan, &opts.confirm_delete, lock)
        && confirm_jurisdiction_changes(plan, &opts.confirm_jurisdiction, lock)
        && confirm_address_removals(plan, opts.prune, opts.yes)
}

/// #3328 (ADR 0805 F): wrangler deletes the Email Routing rule of an address a
/// Worker no longer lists, and mail to it then bounces. So a removal is
/// refused, before anything is pushed, unless `--prune` confirms it through the
/// ordinary prune prompt (`--yes` answers it). A first deploy has no record, so
/// removes nothing; an added address asks nothing.
pub(super) fn confirm_address_removals(plan: &Plan<'_>, prune: bool, yes: bool) -> bool {
    let removed: Vec<(&str, &str)> = plan
        .contexts
        .iter()
        .flat_map(|c| {
            c.removed_email_addresses
                .iter()
                .map(move |a| (c.worker.as_str(), a.as_str()))
        })
        .collect();
    if removed.is_empty() {
        return true;
    }
    if !prune {
        let list = removed
            .iter()
            .map(|(worker, address)| format!("`{address}` (`{worker}`)"))
            .collect::<Vec<_>>()
            .join(", ");
        emsg!(
            "bynk: error: this deploy would remove the Email Routing rule for {list}, and mail to it would bounce; nothing was pushed. Pass --prune to confirm the removal, or put the address back"
        );
        return false;
    }
    for (worker, address) in &removed {
        emsg!("bynk: will remove the Email Routing rule for `{address}` (`{worker}`)");
    }
    confirm_deletion_prompt(yes, removed.len())
}

/// State-migrations S3 (#2248, Decision E): every class this plan deletes must
/// be confirmed by name — by `--confirm-delete`, or by typing it at an
/// interactive prompt. `--yes` never stands in, and a confirmation for a class
/// the plan does not delete is refused, so a stale CI flag cannot approve a
/// different deletion.
pub(super) fn confirm_deletions(plan: &Plan<'_>, confirmed: &[String], lock: &DeployLock) -> bool {
    let all: Vec<&PlanDeletion> = plan
        .contexts
        .iter()
        .flat_map(|c| c.deleted_durable_objects.iter())
        .collect();
    // Only a pending deletion destroys anything, so only it is confirmed. The events fan-out
    // class stored nothing (#3898), so retiring it destroys nothing and is not confirmed.
    let deletions: Vec<&String> = all
        .iter()
        .filter(|d| !d.already_applied && !d.is_stateless_fanout())
        .map(|d| &d.class)
        .collect();
    for name in confirmed {
        // A confirmation for a deletion already applied — in this plan, or
        // recorded by the ledger after its declaration was removed — is
        // harmless, so a CI flag left in place doesn't fail the next deploy.
        let applied = all.iter().any(|d| &d.class == name)
            || name.rsplit_once('.').is_some_and(|(context, class)| {
                lock.has_deleted_class(plan.environment, &context.replace('.', "-"), class)
            });
        if !deletions.contains(&name) && !applied {
            emsg!(
                "bynk: error: --confirm-delete {name} names no class this plan deletes; refusing"
            );
            return false;
        }
    }
    let unconfirmed: Vec<&&String> = deletions
        .iter()
        .filter(|d| !confirmed.iter().any(|c| c == **d))
        .collect();
    if unconfirmed.is_empty() {
        return true;
    }
    if !io::stdin().is_terminal() {
        emsg!(
            "bynk: error: this deploy deletes stored agent data; confirm each class with {}",
            unconfirmed
                .iter()
                .map(|d| format!("--confirm-delete {d}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        return false;
    }
    for name in unconfirmed {
        eprint!(
            "Deleting `{name}` destroys all of its stored data, irreversibly. Type `{name}` to \
             confirm: "
        );
        let _ = io::stderr().flush();
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer).is_err() || answer.trim() != name.as_str() {
            emsg!("bynk: error: `{name}` not confirmed; nothing was deployed");
            return false;
        }
    }
    true
}

/// #3819: each agent class of `worker` whose declared `@jurisdiction` differs from the one it was
/// last pushed under. The ledger's record is what the last push hosted. A Worker that has been
/// deployed but whose ledger holds no record of its classes at all (one from before `@jurisdiction`)
/// was pushed unrestricted, since every agent was. Once the Worker has a record, a class missing
/// from it is new, and so is a Worker never pushed: neither has instances to orphan. A class that
/// is the target of a rename (`agent New replaces Old`) keeps its namespace and its instances, so
/// it is compared with the old class's record, unless it has been pushed under its new name since.
fn jurisdiction_changes(
    lock: &DeployLock,
    environment: &str,
    worker: &str,
    objects: &[DurableObject],
    renames: &[(String, String)],
) -> Vec<PlanJurisdictionChange> {
    let deployed = lock.is_deployed(environment, worker);
    let recorded_any = lock.has_agent_jurisdictions(environment, worker);
    objects
        .iter()
        .filter_map(|object| {
            let now = object.jurisdiction.as_deref().unwrap_or(UNRESTRICTED_AGENT);
            let before = match lock.recorded_agent_jurisdiction(environment, worker, &object.class)
            {
                Some(recorded) => recorded,
                None => match renames.iter().find(|(_, to)| *to == object.class) {
                    // The rename's old class was deployed, so it was recorded, or, in a ledger
                    // from before `@jurisdiction`, was unrestricted.
                    Some((from, _)) => lock
                        .recorded_agent_jurisdiction(environment, worker, from)
                        .or(deployed.then_some(UNRESTRICTED_AGENT))?,
                    None if deployed && !recorded_any => UNRESTRICTED_AGENT,
                    None => return None,
                },
            };
            (before != now).then(|| PlanJurisdictionChange {
                class: qualified_class(worker, &object.class),
                from: before.to_string(),
                to: now.to_string(),
            })
        })
        .collect()
}

/// #3819: a changed `@jurisdiction` orphans every instance of the class, so it must be confirmed
/// by name — by `--confirm-jurisdiction`, or by typing it at an interactive prompt. `--yes` never
/// stands in. A confirmation for a class this plan does not change is refused, so a stale CI flag
/// cannot approve a different change, unless the ledger already records the class under this Worker:
/// the change was applied by an earlier deploy (or a deploy that stopped part-way), which is harmless,
/// as `--confirm-delete` treats a deletion already applied.
pub(super) fn confirm_jurisdiction_changes(
    plan: &Plan<'_>,
    confirmed: &[String],
    lock: &DeployLock,
) -> bool {
    let changes: Vec<&PlanJurisdictionChange> = plan
        .contexts
        .iter()
        .flat_map(|c| c.jurisdiction_changes.iter())
        .collect();
    for name in confirmed {
        let applied = name.rsplit_once('.').is_some_and(|(context, class)| {
            lock.recorded_agent_jurisdiction(plan.environment, &context.replace('.', "-"), class)
                .is_some()
        });
        if !changes.iter().any(|c| &c.class == name) && !applied {
            emsg!(
                "bynk: error: --confirm-jurisdiction {name} names no class whose jurisdiction this plan changes; refusing"
            );
            return false;
        }
    }
    let unconfirmed: Vec<&&PlanJurisdictionChange> = changes
        .iter()
        .filter(|c| !confirmed.iter().any(|name| name == &c.class))
        .collect();
    if unconfirmed.is_empty() {
        return true;
    }
    if !io::stdin().is_terminal() {
        emsg!(
            "bynk: error: this deploy changes the jurisdiction of a stored agent, which mints different Durable Object ids and orphans every existing instance; confirm each class with {}",
            unconfirmed
                .iter()
                .map(|c| format!("--confirm-jurisdiction {}", c.class))
                .collect::<Vec<_>>()
                .join(" ")
        );
        return false;
    }
    for change in unconfirmed {
        eprint!(
            "Changing `{}` from {} to {} orphans all of its existing instances, irreversibly. Type `{}` to confirm: ",
            change.class, change.from, change.to, change.class
        );
        let _ = io::stderr().flush();
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer).is_err() || answer.trim() != change.class {
            emsg!(
                "bynk: error: `{}` not confirmed; nothing was deployed",
                change.class
            );
            return false;
        }
    }
    true
}

/// The project's Worker groups (#3562): which Worker directory a context is in,
/// and which contexts a Worker holds. What `deploy` keys the ledger by, so a
/// dependency's contract is looked up under the Worker that provides it.
pub(crate) struct GroupNames {
    layout: bynk_project::worker_layout::WorkerLayout,
}

impl GroupNames {
    pub(crate) fn of(project_root: &Path) -> Self {
        Self::of_manifest(project_root, None)
    }

    /// [`GroupNames::of`], reading `manifest` as `bynk.toml` when given (#4671).
    pub(crate) fn of_manifest(project_root: &Path, manifest: Option<&str>) -> Self {
        let overlay: std::collections::HashMap<_, _> = manifest
            .map(|text| (project_root.join("bynk.toml"), text.to_string()))
            .into_iter()
            .collect();
        Self {
            layout: bynk_project::worker_layout::WorkerLayout::for_project(project_root, &overlay),
        }
    }

    /// The directory of the Worker `context` is in: its own, or its group's.
    pub(crate) fn dir(&self, context: &str) -> String {
        self.layout.dir(context)
    }

    /// The Worker that holds the group member named `context`, dotted
    /// (`shop.a`) or dashed (`shop-a`) as `--context` takes it; `None` for a
    /// context on its own Worker, or no context.
    pub(crate) fn holding(&self, context: &str) -> Option<String> {
        self.layout.groups().find_map(|(dir, members)| {
            members
                .iter()
                .any(|m| m == context || m.replace('.', "-") == context)
                .then(|| dir.to_string())
        })
    }

    /// The name of `worker`'s script on Cloudflare: its group's `name` or key, or
    /// the Worker's own name for a context on its own.
    pub(crate) fn script(&self, worker: &str) -> String {
        self.layout
            .group_members(worker)
            .and_then(<[String]>::first)
            .map_or_else(
                || worker.to_string(),
                |first| self.layout.script_name(first),
            )
    }

    /// The contexts of the group whose directory is `worker`; none for a
    /// context's own Worker.
    pub(crate) fn members(&self, worker: &str) -> Vec<String> {
        self.layout
            .group_members(worker)
            .map(<[String]>::to_vec)
            .unwrap_or_default()
    }
}

/// Render the plan exactly as the user sees it. Pure, so the output surface the
/// deploy guide documents is goldened rather than described — `print_plan` is
/// the transport.
pub(crate) fn plan_report(plan: &Plan<'_>, format: DeployFormat) -> String {
    match format {
        DeployFormat::Short => {
            let mut out = String::new();
            // Before the per-context section, deliberately: an orphan is a
            // fact about the account regardless of what this run is about to
            // do, and a reader should see it before the noise of what's being
            // pushed (slice 5).
            // The Worker block sits in the list between Hyperdrive's orphans and the queues.
            short_kind_orphans(&plan.shown_orphans, &mut out, &mut |out| {
                for worker in &plan.shown_orphans.workers {
                    // #3562: a removed group's members, from the ledger.
                    let members = plan.shown_orphans.worker_contexts.get(worker);
                    match members {
                        Some(contexts) => out.push_str(&format!(
                            "orphan worker {worker} (contexts {})\n",
                            contexts.join(", ")
                        )),
                        None => out.push_str(&format!("orphan worker {worker}\n")),
                    }
                    // #3562 (G5): it is not empty: it still holds an agent's state.
                    if let Some(state) = plan.shown_orphans.worker_agent_state.get(worker) {
                        out.push_str(&agent_state_note(worker, state));
                    }
                }
            });
            for context in &plan.contexts {
                // Each kind's lines, with the datasets after the queues and the bindings and
                // Durable Object classes between the linked kinds and the containers.
                short_kind_lines(context, &mut out, &mut |slot, out| match slot {
                    Slot::Datasets => {
                        for dataset in &context.datasets {
                            out.push_str(&format!(
                                "dataset {} ({}; created on first write)\n",
                                dataset.dataset, dataset.binding
                            ));
                        }
                    }
                    Slot::BindingsAndObjects => {
                        // Interop I5 (#1972): bound, not provisioned — the Worker is
                        // not Bynk's, so the line says so rather than an action.
                        for service in &context.foreign_services {
                            out.push_str(&format!(
                                "service {} {} (foreign Worker; not provisioned)\n",
                                service.binding, service.worker
                            ));
                        }
                        // #3328: Email Routing rules, reconciled by the push.
                        for address in &context.email_addresses {
                            out.push_str(&format!(
                                "email address {address} (Email Routing rule; advisory — wrangler reconciles it)\n"
                            ));
                        }
                        if let Some(environment) = context.email_unclaimed {
                            out.push_str(&format!(
                                "email: none (no mapping for `{environment}` in [deploy.email]; the Worker claims no address, so production's Email Routing rules are left alone)\n"
                            ));
                        }
                        for address in &context.email_left_in_place {
                            out.push_str(&format!(
                                "email address {address} no longer accepted (its Email Routing rule is left in place and still points at this Worker; remove it in the dashboard)\n"
                            ));
                        }
                        for address in &context.removed_email_addresses {
                            out.push_str(&format!(
                                "email address {address} removed (its Email Routing rule is deleted by the push; needs --prune)\n"
                            ));
                        }
                        // Between the provisioning lines and the push, because that is
                        // where it happens: the `exports` declaration rides the config
                        // `wrangler deploy` reads rather than being a step of its own.
                        // Flagged advisory in place — a reader must not take it for a
                        // claim that the namespace does or doesn't exist yet (#1796,
                        // ADR 0194 D1's principle).
                        for object in &context.durable_objects {
                            // #3819: a pinned agent says where its ids are minted.
                            let pinned = object
                                .jurisdiction
                                .map(|j| format!(", jurisdiction {j}"))
                                .unwrap_or_default();
                            out.push_str(&format!(
                                "durable object {} ({}{pinned}; advisory — {} reconciles it)\n",
                                object.class, object.storage, object.reconciled_by
                            ));
                        }
                    }
                    // Before the queues, in the orphan report only.
                    Slot::WorkerOrphans => {}
                });
                // State-migrations S3 (#2248): the declared class renames and
                // deletions, stated for what they do to stored data.
                for rename in &context.renamed_durable_objects {
                    out.push_str(&if rename.already_applied {
                        format!(
                            "rename durable object {} → {} (already applied by an earlier deploy; the tombstone stays until Cloudflare reports it stale)\n",
                            rename.from, rename.to
                        )
                    } else {
                        format!(
                            "rename durable object {} → {} (moves its stored data)\n",
                            rename.from, rename.to
                        )
                    });
                }
                // #3819: a changed `@jurisdiction` mints different ids, so it strands the instances.
                for change in &context.jurisdiction_changes {
                    out.push_str(&format!(
                        "change jurisdiction of durable object {} ({} → {}; its existing instances are orphaned, irreversibly; needs --confirm-jurisdiction {})\n",
                        change.class, change.from, change.to, change.class
                    ));
                }
                for deletion in &context.deleted_durable_objects {
                    out.push_str(&if deletion.is_stateless_fanout() && !deletion.already_applied {
                        format!(
                            "retire durable object {} (the retired events fan-out; it stores nothing, so no data is deleted)\n",
                            deletion.class
                        )
                    } else if deletion.already_applied {
                        format!(
                            "delete durable object {} (already deleted by an earlier deploy; the tombstone stays until Cloudflare reports it stale)\n",
                            deletion.class
                        )
                    } else {
                        format!(
                            "delete durable object {} (all stored data; irreversible)\n",
                            deletion.class
                        )
                    });
                }
                short_triggers(context, &mut out);
                // Before the lines it qualifies, not after: a reader who takes
                // the list for the whole story is the failure this increment
                // exists to prevent (ADR 0196 D2).
                if !context.secrets_complete {
                    out.push_str(&format!(
                        "secrets incomplete {} (reads at least one name the compiler cannot see)\n",
                        context.worker
                    ));
                }
                // Names only, never values (ADR 0195 D1). The origin rides each
                // line because the three are not equally known: `declared` is
                // required, `read` is advisory, `supplied` is the user's word.
                for secret in &context.secrets {
                    out.push_str(&format!(
                        "secret {} {} ({}{})\n",
                        secret.action,
                        secret.name,
                        secret.origin.label(),
                        secret
                            .on_missing
                            .map(|_| "; minted only if missing")
                            .unwrap_or_default()
                    ));
                    if let Some(previous) = &secret.rotation_needs_supplied_pepper {
                        out.push_str(&format!(
                            "note {}: rotation needs a supplied pepper; `previous` names `{previous}`, but nobody holds the value of a pepper `bynk deploy` minted, so it cannot be moved there. Supply the pepper yourself (`{}` in the environment or `--secrets-file`) from the first deploy; supplying one later replaces a minted pepper and ends every key issued under it\n",
                            secret.name, secret.name
                        ));
                    }
                }
                for detach in &context.consumer_detaches {
                    out.push_str(&format!(
                        "consumer detach {} from {}\n",
                        detach.queue, detach.worker
                    ));
                }
                out.push_str(&format!("{} {}\n", context.action, context.worker));
            }
            // The order is the plan's load-bearing claim once there is more
            // than one context, so state it rather than leaving it implied by
            // the line order above.
            if plan.order.len() > 1 {
                out.push_str(&format!("order {}\n", plan.order.join(" → ")));
            }
            // #5127: the splits the ledger records, after the order.
            if !plan.splits.is_empty() {
                out.push_str("splits\n");
                for split in &plan.splits {
                    out.push_str(&format!("  {}\n", split.line()));
                }
            }
            // #3565: each agent move set, with its phases, after the order it is placed in.
            for (n, set) in plan.moves.iter().enumerate() {
                for line in set.lines(n + 1) {
                    out.push_str(&line);
                    out.push('\n');
                }
            }
            // #3790: what the deployed Workers record, and where it is read.
            if let Some(rate) = plan.trace_sample {
                out.push_str(&format!(
                    "request traces sampled at {} of requests (`trace_sample`); read them with `bynk tail --format json`\n",
                    percent(rate)
                ));
            }
            // #3943: advisory, after the plan it qualifies.
            for shared in &plan.shared_with_default {
                out.push_str(&shared.line(plan.environment));
                out.push('\n');
            }
            out
        }
        DeployFormat::Json => {
            format!(
                "{}\n",
                serde_json::to_string_pretty(plan).expect("plan serialises")
            )
        }
    }
}

/// A rate in `0..=1` as a percentage without trailing zeros (`0.01` is `1%`, `0.0005` `0.05%`).
fn percent(rate: f64) -> String {
    let text = format!("{:.4}", rate * 100.0);
    format!("{}%", text.trim_end_matches('0').trim_end_matches('.'))
}

/// #3786: what a Worker holds and what makes it run, as advisory lines before its push line: its
/// contexts when it is a group, then each cron, route, custom domain, `workers_dev` setting and
/// queue consumer.
fn short_triggers(context: &ContextPlan<'_>, out: &mut String) {
    if context.grouped {
        out.push_str(&format!(
            "contexts {} ({})\n",
            context.contexts.join(", "),
            context.worker
        ));
    }
    let triggers = &context.triggers;
    for cron in &triggers.crons {
        out.push_str(&format!("trigger cron {cron}\n"));
    }
    for route in &triggers.routes {
        out.push_str(&format!("trigger route {route}\n"));
    }
    for domain in &triggers.custom_domains {
        out.push_str(&format!("trigger custom domain {domain}\n"));
    }
    if triggers.left_to_default {
        out.push_str(
            "trigger routes and custom domains: none (they are the default environment's, so its Worker keeps them)\n",
        );
    }
    if let Some(on) = triggers.workers_dev {
        out.push_str(&format!(
            "trigger workers.dev {}\n",
            if on { "on" } else { "off" }
        ));
    }
    for queue in &triggers.queue_consumers {
        out.push_str(&format!("trigger queue consumer {queue}\n"));
    }
}

pub(in crate::deploy) fn print_plan(plan: &Plan<'_>, format: DeployFormat) {
    print!("{}", plan_report(plan, format));
}

/// What CI must not make: a resource whose id Cloudflare mints or the ledger
/// allocates, which a CI job that cannot commit `bynk.deploy.lock` would lose,
/// leaving an orphan nobody can find again. Printed, and `true` when there is
/// one. A queue's name comes from the source, so CI creating one loses nothing
/// (ADR 0194 D2), and a bucket's, database's or dataset's likewise.
///
/// - A KV namespace's id is minted (S4b, #1967: each derived instance's too).
/// - A rate limiter's id is allocated by the ledger (P3, #2342): one allocated
///   and never committed would be allocated again next run, possibly another
///   number, resetting the limiter's counters.
/// - A Hyperdrive config's id is minted (#3319); a team that deploys from CI
///   adopts one (`config_id`) instead.
pub(crate) fn unrecordable_in_ci(
    order: &[String],
    resources: &BTreeMap<String, Resources>,
    lock: &DeployLock,
    environment: &str,
    hyperdrive: &hyperdrive::Wants,
) -> bool {
    if !is_ci() {
        return false;
    }
    if let Some(message) = kind_unrecordable_in_ci(&ProjectCx {
        ledger: LedgerView::of(lock, environment),
        resources,
        order,
    }) {
        emsg!("{message}");
        return true;
    }
    hyperdrive::refused_in_ci(order, resources, lock, environment, hyperdrive)
}

/// The first collision among the names the account scopes: a KV namespace's
/// title (a derived instance's joins two names with the separator Worker names
/// already use), an R2 bucket's, a D1 database's and an Analytics dataset's.
pub(super) fn account_name_problem(
    resources: &BTreeMap<String, Resources>,
    lock: &DeployLock,
    environment: &str,
) -> Option<String> {
    kind_name_problem(&ProjectCx {
        ledger: LedgerView::of(lock, environment),
        resources,
        order: &[],
    })
    .or_else(|| analytics_dataset_problem(resources, lock, environment))
}

/// #4683: the queues `worker` stops consuming with this push, as the plan shows their detach:
/// the queue's account name and the Worker's script as the queue lists it.
fn consumer_detaches(
    lock: &DeployLock,
    environment: &str,
    worker: &str,
    declared: &Resources,
) -> Vec<crate::deploy::kind::PlanConsumerDetach> {
    let env = lock.environments.get(environment);
    let script = env
        .and_then(|env| env.worker_script(environment, worker))
        .unwrap_or_else(|| deployed_worker_name(environment, worker));
    crate::deploy::kind::dropped_consumers(env, worker, declared)
        .unwrap_or_default()
        .into_iter()
        .map(|queue| crate::deploy::kind::PlanConsumerDetach {
            queue: bynk_project::environment::env_qualify(environment, &queue),
            worker: script.clone(),
        })
        .collect()
}

impl<'a> Plan<'a> {
    /// What the plan says about each Worker beyond its resources: the routes and custom domains
    /// it is attached to (#3786), its static assets (#4965) and, for a JSON dry run, its bundle
    /// size.
    pub(crate) fn with_worker_facts(
        self,
        tb: &dyn crate::probe::Toolbox,
        opts: &DeployOptions,
        project_root: &std::path::Path,
        workers_dir: &std::path::Path,
        workers: &[String],
    ) -> Self {
        self.with_attachments(project_root, workers)
            .with_worker_sizes(tb, opts, project_root, workers_dir, workers)
            .with_worker_assets(opts, workers_dir, workers)
    }

    /// #4965: the static assets each Worker uploads, counted from the directory the build staged
    /// (a local read: no Wrangler, no account). A Worker with none gets no entry. A directory
    /// that cannot be read leaves the entry out with a warning on stderr, never a zero count.
    /// Only the JSON plan shows it, so only a JSON run reads the folders (and can warn), as
    /// `with_worker_sizes` does.
    pub(crate) fn with_worker_assets(
        mut self,
        opts: &DeployOptions,
        workers_dir: &std::path::Path,
        workers: &[String],
    ) -> Self {
        if opts.format != DeployFormat::Json {
            return self;
        }
        for context in &mut self.contexts {
            let Some(worker) = workers.iter().find(|name| {
                crate::deploy::deployed_worker_name(self.environment, name) == context.worker
            }) else {
                continue;
            };
            let dir = workers_dir
                .join(worker)
                .join(bynk_emit::emit_model::WORKER_ASSETS_DIR);
            match count_assets(&dir) {
                Ok(Some((files, bytes))) if files > 0 => {
                    context.assets = Some(PlanAssets {
                        directory: format!(
                            "workers/{worker}/{}",
                            bynk_emit::emit_model::WORKER_ASSETS_DIR
                        ),
                        files,
                        bytes,
                        action: (context.action == "deploy").then_some("create"),
                    });
                }
                Ok(_) => {}
                Err(why) => {
                    eprintln!("bynk: warning: no static assets listed for Worker `{worker}`: {why}")
                }
            }
        }
        self
    }

    /// #3786: the routes and custom domains a `[deploy.workers.<key>]` group attaches its Worker
    /// to in the plan's environment, from the manifest, as the build writes them to the emitted
    /// config (#5678); the push applies them after the upload. `workers` is the upload order's
    /// Worker names, which the plan's contexts follow one for one.
    pub(crate) fn with_attachments(
        mut self,
        project_root: &std::path::Path,
        workers: &[String],
    ) -> Self {
        let groups =
            bynk_project::worker_groups::try_read_worker_groups(project_root).unwrap_or_default();
        for (context, worker) in self.contexts.iter_mut().zip(workers) {
            if let Some(group) = groups.get(worker) {
                let named = group.attachments(bynk_project::email_deploy::DEFAULT_ENVIRONMENT);
                let claimed = group.attachments(self.environment);
                context.triggers.left_to_default = claimed.is_empty() && !named.is_empty();
                context.triggers.routes = claimed.routes;
                context.triggers.custom_domains = claimed.custom_domains;
            }
        }
        self
    }

    /// Attach the bundle Wrangler would upload for each Worker in the plan.
    pub(crate) fn with_worker_sizes(
        mut self,
        tb: &dyn crate::probe::Toolbox,
        opts: &DeployOptions,
        project_root: &std::path::Path,
        workers_dir: &std::path::Path,
        workers: &[String],
    ) -> Self {
        // The sizes are only in the JSON plan, so only a JSON dry run pays for bundling.
        if !(opts.dry_run && opts.format == DeployFormat::Json) {
            return self;
        }
        for context in &mut self.contexts {
            if let Some(worker) = workers.iter().find(|name| {
                crate::deploy::deployed_worker_name(self.environment, name) == context.worker
            }) {
                context.size = crate::bundle_size::measure_or_warn(
                    tb,
                    project_root,
                    worker,
                    &workers_dir.join(worker),
                );
            }
        }
        self
    }
    /// #3494: the listings the account is asked for: one per kind (and R2
    /// jurisdiction) of which this plan would create something.
    pub(crate) fn account_listings(&self) -> BTreeSet<super::on_account::Listing> {
        let mut wanted = BTreeSet::new();
        for c in &self.contexts {
            kind_listings(c, &mut wanted);
        }
        wanted
    }

    /// #3494: this plan with what `on` says the account already holds: a
    /// resource it would create that is already there is `reuse`, since the
    /// deploy adopts it (R2, D1, Vectorize) or reuses it (a queue), and one it
    /// would only create if absent (a queue sent to) is `create` when it is not.
    /// A KV namespace is noted instead: Cloudflare refuses a second namespace of
    /// one title, so the deploy cannot create it.
    pub(crate) fn checked_against(mut self, on: &super::on_account::OnAccount) -> Self {
        self.account_notes.extend(on.notes.iter().cloned());
        for c in &mut self.contexts {
            check_kind_lines(c, on, &mut self.account_notes);
        }
        self
    }

    /// #3494: [`Plan::checked_against`] the account, when
    /// `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` say which and allow
    /// it to be read; a plan with nothing to create, and no recorded event queue to confirm,
    /// asks nothing. Without them the plan is the ledger's, and a note says so. #3898 (3c): what the account's plan allows
    /// for event delivery is noted here too ([`Plan::noting_free_plan_event_delivery`]).
    pub(crate) fn checked_against_account(self) -> Self {
        self.checked_against_listings(
            super::on_account::RestListings::from_env()
                .as_ref()
                .map(|l| l as &dyn super::on_account::Listings),
        )
    }

    /// [`Plan::checked_against_account`] over `listings`, or the reason there are none (a test's
    /// stand-in). #4751: a recorded event queue is listed too, so one deleted out of band reads
    /// `create`; the unchecked note therefore names `reuse` as well as `create`.
    pub(crate) fn checked_against_listings(
        self,
        listings: Result<&dyn super::on_account::Listings, &CloudflareError>,
    ) -> Self {
        let this = self.noting_free_plan_event_delivery();
        let wanted = this.account_listings();
        if wanted.is_empty() {
            return this;
        }
        match listings {
            Ok(listings) => {
                let on = super::on_account::OnAccount::read(&wanted, listings);
                this.checked_against(&on)
            }
            Err(why) => {
                let mut plan = this;
                plan.account_notes.push(format!(
                    "bynk: note: the plan's `create` and `reuse` lines are what \
                     `bynk.deploy.lock` records, not checked against the account; {why}"
                ));
                plan
            }
        }
    }

    /// #3898 (3c, D9, D13): a project with event subscribers is told, once, what event delivery
    /// costs on Workers Free. The plan cannot tell the account's plan yet (a follow-up), so the
    /// note is stated for any such project, worded for Workers Free.
    pub(crate) fn noting_free_plan_event_delivery(mut self) -> Self {
        if self.contexts.iter().any(|c| !c.event_queues.is_empty()) {
            self.account_notes.push(free_plan_event_note());
        }
        self
    }

    /// #4056 Decision E: before a recorded KV namespace is reused, the deploy reads the account's
    /// live namespace ids (slice 5's drift read, over REST since 1D.4a) and creates one that has
    /// gone. Without `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` the read is skipped and
    /// the ledger trusted, as a failed read always was; a note says so, so the lost check is
    /// stated, not silent. `applies` is false for a `--dry-run`, which reads nothing.
    pub(crate) fn noting_unchecked_kv(self, applies: bool) -> Self {
        self.noting_unchecked_kv_with(applies, || {
            crate::cloudflare::rest::for_kind(crate::cloudflare::rest::Purpose::Kv).map(drop)
        })
    }

    /// [`Plan::noting_unchecked_kv`] over `credentials`, the run's KV client check (a test's
    /// stand-in).
    pub(crate) fn noting_unchecked_kv_with(
        self,
        applies: bool,
        credentials: impl FnOnce() -> Result<(), crate::cloudflare::CloudflareError>,
    ) -> Self {
        let reuses = self
            .contexts
            .iter()
            .any(|c| c.kv.iter().any(|kv| kv.action == "reuse"));
        if !applies || !reuses {
            return self;
        }
        let Err(why) = credentials() else {
            return self;
        };
        let mut plan = self;
        plan.account_notes.push(kv_unchecked_note(&why));
        plan
    }

    /// #3494: what checking the plan against the account found to say.
    pub(crate) fn account_notes(&self) -> &[String] {
        &self.account_notes
    }

    /// #3797: the refusals and warnings the run found so far, which the JSON plan lists.
    pub(crate) fn with_report(
        mut self,
        refusals: Vec<super::Entry>,
        warnings: Vec<super::Entry>,
    ) -> Self {
        self.refusals = refusals;
        self.warnings = warnings;
        self
    }

    /// #3797: more warnings for the plan's `warnings`, found while the plan is derived and printed.
    pub(crate) fn with_warnings(mut self, warnings: Vec<super::Entry>) -> Self {
        self.warnings.extend(warnings);
        self
    }

    /// #3797: one more refusal for the plan's `refusals`, for a refusal made once the plan is
    /// derived: the plan is still printed, with it in the document.
    pub(crate) fn with_refusal(mut self, refusal: super::Entry) -> Self {
        self.refusals.push(refusal);
        self
    }

    /// #5130: the refusals the plan carries so far.
    pub(crate) fn refusals(&self) -> &[super::Entry] {
        &self.refusals
    }

    /// #5131: the stable version of the split this plan applies to `worker` (its deployed name);
    /// `None` for a Worker the plan leaves alone (its build is the one already live).
    pub(crate) fn split_stable(&self, worker: &str) -> Option<&str> {
        self.splits.iter().find_map(|split| split.to_apply(worker))
    }

    /// #5130: what planning `--percentage` found: an entry for each Worker the run would split
    /// (replacing the ledger's record of it), and the refusals, warnings and notes of its checks.
    pub(super) fn with_split_report(mut self, report: super::split_plan::Report) -> Self {
        for split in report.splits {
            self.splits.retain(|open| open.worker() != split.worker());
            self.splits.push(split);
        }
        self.refusals.extend(report.refusals);
        self.warnings.extend(report.warnings);
        self.account_notes.extend(report.notes);
        self
    }

    /// #3565: the agent move sets the run plans, listed in the plan; #3790: and the sample rate
    /// (parts per million) the environment's Workers record requests at, `None` for none.
    pub(crate) fn with_moves(
        mut self,
        moves: Vec<crate::deploy::move_sets::PlannedSet>,
        trace_sample: Option<u32>,
    ) -> Self {
        self.moves = moves;
        self.with_trace_sample(trace_sample)
    }

    /// The rate [`Plan::with_trace_sample`] was given, back in parts per million: what the build
    /// this plan applies was made with (a cancel's rebuild reads the move's recorded manifest, not
    /// the current one).
    pub(crate) fn trace_sample_ppm(&self) -> Option<u32> {
        self.trace_sample
            .map(|f| (f * f64::from(bynk_project::trace_sample::ALWAYS)).round() as u32)
    }

    /// #3790: the sample rate (parts per million) the environment's Workers record requests at,
    /// reported in the plan; `None` for an environment that records none.
    pub(crate) fn with_trace_sample(mut self, ppm: Option<u32>) -> Self {
        self.trace_sample =
            ppm.map(|p| f64::from(p) / f64::from(bynk_project::trace_sample::ALWAYS));
        self
    }

    /// #3943: what the environment takes from `default`, listed after the plan.
    pub(crate) fn with_shared(mut self, shared: Vec<super::shared::SharedWithDefault>) -> Self {
        self.shared_with_default = shared;
        self
    }

    /// Each converted kind's lines again, with what the run has read in `lives`: for
    /// Hyperdrive (#3319), each config as `bynk.toml` and the environment say it will be handled
    /// (a `sync` from the variable, an `adopt`), once the deploy has read them.
    pub(crate) fn with_lives(
        mut self,
        order: &[String],
        resources: &'a BTreeMap<String, Resources>,
        lock: &DeployLock,
        lives: Lives<'_>,
    ) -> Self {
        for (worker, context) in order.iter().zip(self.contexts.iter_mut()) {
            let cx = PlanCx {
                ledger: LedgerView::of(lock, self.environment),
                worker,
            };
            fill_kind_lines(context, &resources[worker], &cx, lives);
        }
        self
    }
}

/// Derive the plan over the resolved order. Pure, so the per-context breakdown
/// and the ordering claim are unit-tested without a Cloudflare account.
///
/// Indexes `resources` rather than defending a miss: `order` ⊆ the workers it
/// was read for, and the deploy loop indexes the same map anyway — so a
/// tolerated miss here would only understate the plan a moment before the run
/// panicked on it regardless.
pub(crate) fn derive_plan<'a>(
    order: &'a [String],
    resources: &'a BTreeMap<String, Resources>,
    lock: &DeployLock,
    // Not borrowed into the plan: a `PlanSecret` owns its name, because the set
    // is derived (declared ∪ supplied) rather than taken from either source.
    secrets: &SecretSource,
    force: bool,
    environment: &'a str,
) -> Plan<'a> {
    let edges = project_edges(resources);
    let foreign_secrets: BTreeSet<String> = resources
        .values()
        .flat_map(|r| r.foreign_callers.iter().map(|f| f.binding.clone()))
        .collect();
    let orphans = find_orphans(lock, environment, resources);
    Plan {
        environment,
        refusals: Vec::new(),
        warnings: Vec::new(),
        account_notes: unrepaired_edge_notes(&edges, order, lock, environment),
        shared_with_default: Vec::new(),
        moves: Vec::new(),
        trace_sample: None,
        splits: super::splits::recorded(lock, environment, resources),
        shown_orphans: orphans.as_named_in(environment),
        orphans,
        order: order
            .iter()
            .map(|worker| deployed_worker_name(environment, worker))
            .collect(),
        contexts: order
            .iter()
            .map(|worker| {
                let declared = &resources[worker];
                let mut context = ContextPlan {
                    worker: deployed_worker_name(environment, worker),
                    contexts: if declared.members.is_empty() {
                        vec![bynk_project::paths::context_of_worker_dir(worker)]
                    } else {
                        declared.members.clone()
                    },
                    grouped: !declared.members.is_empty(),
                    triggers: PlanTriggers {
                        crons: declared.crons.clone(),
                        routes: Vec::new(),
                        custom_domains: Vec::new(),
                        left_to_default: false,
                        workers_dev: declared.workers_dev,
                        queue_consumers: declared
                            .queues
                            .iter()
                            .chain(&declared.consumed_event_queues)
                            .map(|queue| {
                                // As the push and the plan's `event_queues` name it: an event
                                // queue keeps its hash and cuts its slug to fit.
                                bynk_project::environment::qualify_event_queue(environment, queue)
                                    .unwrap_or_else(|| {
                                        crate::deploy::config::env_qualify(environment, queue)
                                    })
                            })
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect(),
                    },
                    size: None,
                    assets: None,
                    kv: Vec::new(),
                    r2: Vec::new(),
                    vectorize: Vec::new(),
                    d1: Vec::new(),
                    hyperdrive: Vec::new(),
                    ratelimits: Vec::new(),
                    queues: Vec::new(),
                    event_queues: Vec::new(),
                    datasets: declared
                        .analytics_datasets
                        .iter()
                        .map(|dataset| PlanDataset {
                            binding: &dataset.binding,
                            dataset: analytics_dataset_name(environment, &dataset.name),
                        })
                        .collect(),
                    stored_secrets: Vec::new(),
                    ai_search: Vec::new(),
                    mtls_certificates: Vec::new(),
                    durable_objects: declared
                        .durable_objects
                        .iter()
                        .map(|object| PlanDurableObject {
                            class: &object.class,
                            storage: &object.storage,
                            jurisdiction: object.jurisdiction.as_deref(),
                            reconciled_by: "Cloudflare",
                        })
                        .collect(),
                    containers: Vec::new(),
                    renamed_durable_objects: declared
                        .renamed_durable_objects
                        .iter()
                        .map(|(from, to)| PlanDurableObjectRename {
                            from,
                            to,
                            already_applied: lock.has_renamed_class(environment, worker, from, to),
                        })
                        .collect(),
                    jurisdiction_changes: jurisdiction_changes(
                        lock,
                        environment,
                        worker,
                        &declared.durable_objects,
                        &declared.renamed_durable_objects,
                    ),
                    deleted_durable_objects: declared
                        .deleted_durable_objects
                        .iter()
                        .map(|class| PlanDeletion {
                            class: qualified_class(worker, class),
                            already_applied: lock.has_deleted_class(environment, worker, class),
                        })
                        .collect(),
                    secrets: edge_key_lines(
                        plan_secrets(
                            wanted_secrets(
                                &declared.declared_secrets,
                                &declared.read_secrets,
                                secrets,
                            )
                            .into_iter()
                            // I3 (#1971): a foreign caller's secret is never spread.
                            .filter(|w| !foreign_secrets.contains(&w.name))
                            // I2 (#1971): the key for each edge this Worker is on.
                            .chain(edge_keys_of(worker, &edges).into_iter().map(|name| {
                                WantedSecret {
                                    name,
                                    origin: Origin::Managed,
                                }
                            }))
                            // I3 (#1971): and the secret of each foreign caller it
                            // admits, which `deploy` mints and hands off.
                            .chain(declared.foreign_callers.iter().map(|f| WantedSecret {
                                name: f.binding.clone(),
                                origin: Origin::Managed,
                            }))
                            .collect(),
                            &declared.session_keys,
                            (force, lock.is_deployed(environment, worker)),
                        ),
                        (worker, &edges, order),
                        (lock, environment, force),
                    ),
                    secrets_complete: declared.reads_complete,
                    consumer_detaches: consumer_detaches(lock, environment, worker, declared),
                    action: if lock.is_deployed(environment, worker) {
                        "redeploy"
                    } else {
                        "deploy"
                    },
                    binds_to: declared
                        .binds_to
                        .iter()
                        .map(|target| deployed_worker_name(environment, target))
                        .collect(),
                    foreign_services: declared
                        .foreign_services
                        .iter()
                        .map(|f| PlanForeignService {
                            binding: &f.binding,
                            worker: &f.worker,
                        })
                        .collect(),
                    email_addresses: declared
                        .email_addresses
                        .iter()
                        .map(String::as_str)
                        .collect(),
                    email_unclaimed: declared.email_unclaimed(environment).then_some(environment),
                    email_left_in_place: if declared.email_unclaimed(environment) {
                        lock.removed_email_addresses(environment, worker, &[])
                    } else {
                        Vec::new()
                    },
                    // #3883: an environment that claims none leaves `addresses` out, and
                    // Wrangler changes no rule for an omitted key, so there is nothing to prune.
                    removed_email_addresses: if declared.email_unclaimed(environment) {
                        Vec::new()
                    } else {
                        lock.removed_email_addresses(environment, worker, &declared.email_addresses)
                    },
                    steps: WorkerSteps {
                        worker: Some((worker, declared)),
                        ..WorkerSteps::default()
                    },
                };
                // 1D.1 (#3929): each converted kind's lines.
                let cx = PlanCx {
                    ledger: LedgerView::of(lock, environment),
                    worker,
                };
                fill_kind_lines(&mut context, declared, &cx, Lives::default());
                context
            })
            .collect(),
    }
}

/// P5 (#2323): why a plan with a `recreate` bucket may not proceed without
/// `--yes`, or `None`. The only thing between a changed `@jurisdiction` and a
/// silent move to a new, empty bucket, so `run` consults it before anything is
/// provisioned.
pub(crate) fn recreate_refusal(plan: &Plan<'_>, yes: bool) -> Option<&'static str> {
    (!yes && plan.contexts.iter().any(|c| c.r2.iter().any(|b| b.action == "recreate")))
        .then_some("a changed `@jurisdiction` makes a new R2 bucket and leaves the old one, with its objects, where it is (the plan reports it as an orphan); move the data, then re-run with --yes")
}

/// P3b (#2582): why the datasets the build declares would mix, or `None`.
/// The derived name flattens both a context's `.` and a capability's word
/// breaks to `_`, so `shop.cart`'s `Signups` and `shop`'s `CartSignups` are
/// both `shop_cart_signups`; and `_<env>` meets a name that ends the same way,
/// so `shop`'s `SignupsStaging` by default is `shop`'s `Signups` under
/// `--env staging`. Datasets have no ledger record, so the check is against
/// the build's own instances: in `environment`, and in every other
/// environment the ledger has deployed to.
pub(crate) fn analytics_dataset_problem(
    resources: &BTreeMap<String, Resources>,
    lock: &DeployLock,
    environment: &str,
) -> Option<String> {
    let mut seen: BTreeMap<String, (&str, &str)> = BTreeMap::new();
    for (worker, declared) in resources {
        for dataset in &declared.analytics_datasets {
            let name = analytics_dataset_name(environment, &dataset.name);
            if let Some((other_worker, other_binding)) =
                seen.insert(name.clone(), (worker, &dataset.binding))
            {
                return Some(format!(
                    "`{}` of `{worker}` and `{other_binding}` of `{other_worker}` would both write to the Analytics Engine dataset `{name}`; rename one capability",
                    dataset.binding
                ));
            }
        }
    }
    for other_env in lock
        .environments
        .keys()
        .filter(|e| e.as_str() != environment)
    {
        for (worker, declared) in resources {
            for dataset in &declared.analytics_datasets {
                let there = analytics_dataset_name(other_env, &dataset.name);
                if let Some((other_worker, other_binding)) = seen.get(&there)
                    && (*other_worker != worker.as_str() || *other_binding != dataset.binding)
                {
                    return Some(format!(
                        "`{other_binding}` of `{other_worker}` would write to the Analytics Engine dataset `{there}`, which `{}` of `{worker}` writes to in environment `{other_env}`; rename one capability",
                        dataset.binding
                    ));
                }
            }
        }
    }
    None
}

pub(crate) fn requires_interactive_confirmation(yes: bool, stdin_is_terminal: bool) -> bool {
    !yes && stdin_is_terminal
}

pub(crate) fn is_ci() -> bool {
    std::env::var_os("CI").is_some_and(|value| value != "false")
}

pub(super) fn confirm(yes: bool) -> bool {
    if yes {
        return true;
    }
    if !requires_interactive_confirmation(yes, io::stdin().is_terminal()) {
        emsg!("bynk: error: refusing to mutate in a non-interactive session without --yes");
        return false;
    }
    eprint!("Deploy to Cloudflare? [y/N] ");
    let _ = io::stderr().flush();
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// The note [`Plan::noting_unchecked_kv`] adds, for `why` the account cannot be listed: the
/// missing variables, said as such, or another failure's own text. It speaks of the listing it
/// skips, never of a create or delete, which a reuse does not make.
pub(crate) fn kv_unchecked_note(why: &crate::cloudflare::CloudflareError) -> String {
    let skipped = "each `reuse` of a KV namespace is what `bynk.deploy.lock` records, not checked \
                   against the account's list of namespaces, so one deleted by hand is not \
                   created again";
    match why {
        crate::cloudflare::CloudflareError::Credentials(_) => format!(
            "bynk: note: the KV drift check was skipped because CLOUDFLARE_API_TOKEN and \
             CLOUDFLARE_ACCOUNT_ID are not both set: {skipped}; set both, the token with \"{}\", \
             to check it",
            crate::cloudflare::rest::Purpose::Kv.permission()
        ),
        other @ (crate::cloudflare::CloudflareError::Wrangler(_)
        | crate::cloudflare::CloudflareError::Rest(_)
        | crate::cloudflare::CloudflareError::Other(_)) => {
            format!("bynk: note: the KV drift check was skipped: {skipped}; {other}")
        }
    }
}

/// #3898 (D9, D13): what the deploy plan and `bynk doctor` both say of event delivery's limits on
/// Workers Free. #4679 (live check L6.1): Free keeps a queued message for 1 day at most, so an
/// event that waits longer is lost; the loss warning stays until live check L11 settles it.
pub(crate) const FREE_PLAN_EVENT_LIMIT: &str = "on Workers Free, event delivery is capped by the Queues allowance (10,000 operations a day) at about 3,300 deliveries a day; past it, sends fail and deliveries wait for 00:00 UTC, and Free keeps undelivered events for 1 day at most (14 days on paid plans), so a wait may drop events";

/// #3898: the deploy plan's note, [`FREE_PLAN_EVENT_LIMIT`] and what the deploy does there: it
/// asks for 14 days, and (#4679, live check L6.1) makes the queue with the 1 day Free allows when
/// Free refuses 14.
pub(crate) fn free_plan_event_note() -> String {
    format!(
        "bynk: note: {FREE_PLAN_EVENT_LIMIT}, so production event workloads need Workers Paid; the deploy creates every event queue with a 14-day message retention, or 1 day where Workers Free refuses 14"
    )
}

#[cfg(test)]
mod asset_count_tests {
    use super::count_assets;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bynk-4965-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(dir: &std::path::Path, rel: &str, bytes: &[u8]) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// The OS tier (`ci-os-tier`) runs the tests under `os::` on Windows and macOS too, since
    /// counting a staged folder reads the real file system (`.config/os-surface.toml`).
    mod os {
        use super::*;
        /// #4965: files at any depth count, with their bytes; the root's `_headers` and `_redirects`
        /// configure serving and are not served, but a file of that name in a folder is an asset.
        #[test]
        fn served_files_count_at_any_depth_and_the_roots_config_files_do_not() {
            let dir = scratch("count");
            put(&dir, "a.css", b"1234");
            put(&dir, "img/b.png", b"123456");
            put(&dir, "img/deep/c.png", b"1");
            put(&dir, "_headers", b"/*\n  X: y\n");
            put(&dir, "_redirects", b"/a /b\n");
            put(&dir, "docs/_headers", b"12");
            assert_eq!(count_assets(&dir).unwrap(), Some((4, 13)));
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_missing_directory_is_no_assets_and_an_empty_one_counts_nothing() {
            let dir = scratch("none");
            assert_eq!(count_assets(&dir.join("absent")).unwrap(), None);
            assert_eq!(count_assets(&dir).unwrap(), Some((0, 0)));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
