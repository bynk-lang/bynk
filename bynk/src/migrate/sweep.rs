//! `bynk migrate sweep` (state-migrations S4, #2259 Decisions C–F).
//!
//! The sweep lists every stored instance of the selected agent classes
//! through Cloudflare's API, wakes each one through its Worker's signed
//! `/_bynk/migrate/<Class>` route (which loads it, running any step, and
//! commits it when older), and then raises a class's floor when the run
//! covered every environment the ledger records its Worker in.
//!
//! Environments may be on different Cloudflare accounts (#5575), so each target is
//! swept on its own: the one its Worker was last pushed to, which the ledger
//! records, or the one `--account` names. A target with neither is swept on the
//! run's `CLOUDFLARE_ACCOUNT_ID`, and holds its class's floor: a Worker of the
//! same name there may not be the one the environment runs.
//!
//! Nothing about the result is recorded: how old the stored instances are is
//! Cloudflare's state, and a recorded copy would go stale (Decision F).
//!
//! The side effects sit behind three small traits, so the orchestration is
//! tested against fakes: [`Cloudflare`] (the REST listings), [`Secrets`]
//! (`wrangler secret put`/`delete`) and [`Wake`] (the signed HTTPS call).

use std::collections::BTreeMap;
use std::io::Write;

use crate::cloudflare::CloudflareError;

use bynk_emit::wire_format as wf;
use bynk_project::schema_registry::SchemaRegistry;
use bynk_project::worker_layout::WorkerLayout;
use sha2::{Digest, Sha256};

/// One Durable Object namespace on the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Namespace {
    pub id: String,
    pub script: String,
    pub class: String,
}

/// Cloudflare's REST API, as far as the sweep uses it.
pub(crate) trait Cloudflare {
    /// Every Durable Object namespace on the account (all pages).
    fn namespaces(&self) -> Result<Vec<Namespace>, CloudflareError>;
    /// The ids of the namespace's objects that hold stored data (all pages).
    fn stored_objects(&self, namespace: &str) -> Result<Vec<String>, CloudflareError>;
    /// `https://<script>.<subdomain>.workers.dev` when the Worker serves on
    /// `workers.dev`, `None` when that is turned off for it.
    fn workers_dev_url(&self, script: &str) -> Result<Option<String>, CloudflareError>;
    /// When the Worker's code was last deployed: its newest deployment not
    /// triggered by a secret change, or, when every listed one was, the
    /// oldest listed (the code is at least that old). #2276 Decision A.
    fn last_code_deployment(&self, script: &str) -> Result<std::time::SystemTime, CloudflareError>;
}

/// Setting and deleting a deployed Worker's secret.
pub(crate) trait Secrets {
    fn put(&self, script: &str, name: &str, value: &str) -> Result<(), CloudflareError>;
    fn delete(&self, script: &str, name: &str) -> Result<(), CloudflareError>;
}

/// One signed `POST` to a deployed Worker: the status and the body.
pub(crate) trait Wake {
    fn post(
        &self,
        url: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> Result<(u16, String), String>;
}

/// One agent class in one environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    /// `<context>.<Agent>`, the lock's key.
    pub class: String,
    pub agent: String,
    /// The Worker directory: its `[deploy.workers]` group's, or `<context>`
    /// dasherised.
    pub worker: String,
    pub environment: String,
    /// The deployed Worker's name.
    pub script: String,
    /// The Cloudflare account the environment's Worker is known to be on, or
    /// `None` when neither the ledger nor `--account` says (#5575).
    pub account: Option<String>,
}

impl Target {
    /// The deployed Worker this target is on: a name alone does not say, since
    /// two accounts may each have a Worker of that name.
    fn site(&self) -> Site {
        (self.script.clone(), self.environment.clone())
    }

    /// The account to sweep it on: its own, or the run's.
    fn account_or<'a>(&'a self, in_use: &'a str) -> &'a str {
        self.account.as_deref().unwrap_or(in_use)
    }
}

/// One deployed Worker of a run: its name and its environment.
pub(crate) type Site = (String, String);

/// The account each environment's Workers are on (#5575).
#[derive(Debug, Default)]
pub(crate) struct Accounts {
    /// What the ledger recorded at each Worker's last push, by environment and
    /// Worker directory.
    pub recorded: BTreeMap<(String, String), String>,
    /// What `--account` says, by environment.
    pub given: BTreeMap<String, String>,
}

impl Accounts {
    /// `--account <environment>=<account id>` entries over what the ledger records.
    pub(crate) fn new(
        recorded: BTreeMap<(String, String), String>,
        entries: &[String],
    ) -> Result<Self, String> {
        let mut given = BTreeMap::new();
        for entry in entries {
            let (env, id) = entry
                .split_once('=')
                // The id goes into a request path, so only an id's own characters.
                .filter(|(e, id)| {
                    !e.is_empty() && !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())
                })
                .ok_or_else(|| {
                    format!("`--account {entry}`: expected `<environment>=<account id>`")
                })?;
            if given
                .insert(env.to_string(), id.to_string())
                .is_some_and(|earlier| earlier != id)
            {
                return Err(format!("`--account` names two accounts for `{env}`"));
            }
        }
        Ok(Accounts { recorded, given })
    }

    /// The account `worker` is on in `env`. An `--account` that contradicts the
    /// ledger is refused: one of them is wrong, and a floor would rise on it.
    fn of(&self, env: &str, worker: &str) -> Result<Option<String>, String> {
        let recorded = self.recorded.get(&(env.to_string(), worker.to_string()));
        match (recorded, self.given.get(env)) {
            (Some(r), Some(g)) if r != g => Err(format!(
                "`--account {env}={g}`: `bynk.deploy.lock` records `{worker}` as last deployed to \
                 account {r} in `{env}`; if it has moved, deploy it again so the ledger says so"
            )),
            (recorded, given) => Ok(recorded.or(given).cloned()),
        }
    }
}

/// What a sweep run covers.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub targets: Vec<Target>,
    /// Per class: whether the run covers every environment the ledger records
    /// its Worker in (and there is at least one). Only such a class's floor
    /// can rise.
    pub covers_all: BTreeMap<String, bool>,
    /// Classes whose Worker the ledger records in no environment.
    pub never_deployed: Vec<String>,
}

/// The classes `lock` records, narrowed to `context` (its qualified name, dashed
/// or not, or its Worker directory) and to `environments` (all recorded ones when
/// empty).
pub(crate) fn select(
    lock: &SchemaRegistry,
    deployed: &BTreeMap<String, Vec<String>>,
    layout: &WorkerLayout,
    context: Option<&str>,
    environments: &[String],
    accounts: &Accounts,
) -> Result<Selection, String> {
    let mut targets = Vec::new();
    let mut covers_all = BTreeMap::new();
    let mut never_deployed = Vec::new();
    let mut matched = false;
    for (class, _) in lock.agents() {
        let (unit, agent) = class.rsplit_once('.').unwrap_or(("", class.as_str()));
        let worker = super::worker_of(layout, class);
        if let Some(c) = context
            && c != unit
            && c != unit.replace('.', "-")
            && c != worker
        {
            continue;
        }
        matched = true;
        let recorded = deployed.get(&worker).cloned().unwrap_or_default();
        if recorded.is_empty() {
            never_deployed.push(class.clone());
            covers_all.insert(class.clone(), false);
            continue;
        }
        let chosen: Vec<&String> = recorded
            .iter()
            .filter(|e| environments.is_empty() || environments.contains(e))
            .collect();
        covers_all.insert(class.clone(), chosen.len() == recorded.len());
        for env in chosen {
            targets.push(Target {
                class: class.clone(),
                agent: agent.to_string(),
                worker: worker.clone(),
                environment: env.clone(),
                script: crate::deploy::deployed_worker_name(env, &super::script_of(layout, class)),
                account: accounts.of(env, &worker)?,
            });
        }
    }
    if let Some(c) = context
        && !matched
    {
        return Err(format!(
            "`bynk.schema.lock` records no agent class in context `{c}`"
        ));
    }
    for env in environments {
        if !targets.iter().any(|t| &t.environment == env) {
            return Err(format!(
                "`bynk.deploy.lock` records none of the selected Workers in environment `{env}`"
            ));
        }
    }
    for env in accounts.given.keys() {
        if !targets.iter().any(|t| &t.environment == env) {
            return Err(format!(
                "`--account {env}=…`: this run sweeps nothing in environment `{env}`"
            ));
        }
    }
    Ok(Selection {
        targets,
        covers_all,
        never_deployed,
    })
}

/// One Worker's share of a run: where it serves and what it wakes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ScriptPlan {
    /// The account it is swept on.
    pub account: String,
    pub url: String,
    /// Each target on this Worker, with the ids holding stored data.
    pub classes: Vec<(Target, Vec<String>)>,
    /// When its code was last deployed, read before the run's key is set,
    /// or why that could not be read (which holds the floor).
    pub deployed_at: Result<std::time::SystemTime, String>,
}

/// List what each target holds and find where its Worker serves. `urls` are
/// `--url <script>=<https://…>` overrides, for a Worker not on `workers.dev`.
/// `client` reads the account it is given; `in_use` is the run's own, for a
/// target whose account is not known. A Worker its account does not have refuses
/// the run before it changes anything (#5575): the environment is on another
/// account, and `wrangler secret put` would create a Worker of that name here.
pub(crate) fn prepare<C: Cloudflare>(
    selection: &Selection,
    client: impl Fn(&str) -> C,
    in_use: &str,
    urls: &BTreeMap<String, String>,
) -> Result<BTreeMap<Site, ScriptPlan>, String> {
    let mut accounts: BTreeMap<&str, (C, Vec<Namespace>)> = BTreeMap::new();
    let mut plans: BTreeMap<Site, ScriptPlan> = BTreeMap::new();
    for target in &selection.targets {
        let account = target.account_or(in_use);
        if !accounts.contains_key(account) {
            let cloudflare = client(account);
            let namespaces = cloudflare.namespaces().map_err(|e| {
                format!(
                    "could not read account {account}, which `{}` ({}) is swept on: {e}\n  a run \
                     over several accounts needs a token that reaches each of them; `--env` sweeps \
                     one environment, and raises no floor",
                    target.script, target.environment
                )
            })?;
            accounts.insert(account, (cloudflare, namespaces));
        }
        let (cloudflare, namespaces) = &accounts[account];
        let deployed_at = if plans.contains_key(&target.site()) {
            None
        } else {
            let read = cloudflare.last_code_deployment(&target.script);
            if let Err(e) = &read
                && e.is_worker_missing()
            {
                return Err(missing_worker(target, account));
            }
            Some(read.map_err(|e| e.to_string()))
        };
        let ids = match namespaces
            .iter()
            .find(|n| n.script == target.script && n.class == target.agent)
        {
            // No namespace: the class has never stored anything there.
            None => Vec::new(),
            Some(ns) => cloudflare.stored_objects(&ns.id)?,
        };
        if let Some(deployed_at) = deployed_at {
            let url = match urls.get(&target.script) {
                Some(u) => u.trim_end_matches('/').to_string(),
                None => cloudflare.workers_dev_url(&target.script)?.ok_or_else(|| {
                    format!(
                        "Worker `{}` does not serve on workers.dev; pass `--url {}=https://<its host>`",
                        target.script, target.script
                    )
                })?,
            };
            plans.insert(
                target.site(),
                ScriptPlan {
                    account: account.to_string(),
                    url,
                    classes: Vec::new(),
                    deployed_at,
                },
            );
        }
        plans
            .get_mut(&target.site())
            .expect("inserted above")
            .classes
            .push((target.clone(), ids));
    }
    Ok(plans)
}

/// Why a run stops at a target whose account has no Worker of its name.
fn missing_worker(target: &Target, account: &str) -> String {
    let Target {
        script,
        environment,
        ..
    } = target;
    if target.account.is_some() {
        format!(
            "account {account} has no Worker `{script}`, which `{environment}` is recorded or \
             given as deployed to; nothing was swept"
        )
    } else {
        format!(
            "account {account} (CLOUDFLARE_ACCOUNT_ID) has no Worker `{script}`, so `{environment}` \
             may be on another Cloudflare account; nothing was swept\n  say which with `--account \
             {environment}=<account id>`, or sweep the environments on this account with `--env`"
        )
    }
}

/// What waking one target found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassResult {
    pub target: Target,
    /// The ids listed as holding stored data.
    pub listed: usize,
    /// The ids woken without a fault.
    pub woke: usize,
    /// Each id that faulted, with its fault.
    pub failed: Vec<(String, String)>,
    /// The version the deployed Worker writes, from its answer.
    pub current: Option<i64>,
    /// The oldest version a woken instance now holds.
    pub oldest_after: Option<i64>,
    /// The storage layout the deployed Worker writes (#3189), when its answer
    /// names one. Informational: it never decides whether a floor may rise.
    pub layout: Option<i64>,
    /// The woken instances that were on an older layout and now are not.
    pub layout_moved: usize,
    /// The woken instances whose record was already in the Worker's layout (or a later one).
    pub layout_already: usize,
    /// The `@unique(by:)` values more than one key already holds, found in the woken instances
    /// (#4390). Information only: it never fails the sweep or holds a floor.
    pub duplicates: super::duplicates::Duplicates,
    /// The woken instances still holding outbox rows after the wake's flush, and the rows (#3898 slice 5c).
    /// Information only, like `duplicates`: a queue that is down leaves rows, it never fails the sweep or
    /// holds a floor; the rows and the instance's alarm stay for the next flush.
    pub pending_instances: usize,
    pub pending_rows: u64,
    /// Why the target could not be swept at all.
    pub error: Option<String>,
}

impl ClassResult {
    /// Every listed id woke, and the Worker said which version it writes.
    pub fn complete(&self) -> bool {
        self.error.is_none() && self.failed.is_empty() && self.current.is_some()
    }
}

/// How long the sweep waits for a freshly set key to reach the Worker: before a
/// class's first wake, and again for a batch that meets a copy of the Worker
/// still without it (#5598).
pub(crate) struct Timing {
    pub ready_attempts: u32,
    pub ready_pause: std::time::Duration,
}

impl Timing {
    pub(crate) const LIVE: Timing = Timing {
        ready_attempts: 15,
        ready_pause: std::time::Duration::from_secs(2),
    };
}

/// Wake every planned instance. Each Worker gets a fresh key for the run,
/// set before its first wake and deleted after its last, whatever happens in
/// between; a failure to delete it is reported, never hidden. `stopped` is
/// polled between batches, so a Ctrl-C stops the waking, still deletes the
/// key, and leaves the run incomplete. `secrets` sets them on the account it is
/// given.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute<S: Secrets>(
    plans: &BTreeMap<Site, ScriptPlan>,
    secrets: impl Fn(&str) -> S,
    wake: &dyn Wake,
    batch: usize,
    timing: &Timing,
    mint: &dyn Fn() -> Result<String, String>,
    stopped: &dyn Fn() -> bool,
    out: &mut dyn Write,
) -> Vec<ClassResult> {
    let mut results = Vec::new();
    for ((script, _), plan) in plans {
        let secrets = secrets(&plan.account);
        let blank = |target: &Target, listed: usize, error: String| ClassResult {
            target: target.clone(),
            listed,
            woke: 0,
            failed: Vec::new(),
            current: None,
            oldest_after: None,
            layout: None,
            layout_moved: 0,
            layout_already: 0,
            duplicates: Default::default(),
            pending_instances: 0,
            pending_rows: 0,
            error: Some(error),
        };
        let key = match mint() {
            Ok(k) => k,
            Err(e) => {
                results.extend(
                    plan.classes
                        .iter()
                        .map(|(t, ids)| blank(t, ids.len(), e.clone())),
                );
                continue;
            }
        };
        if let Err(e) = secrets.put(script, wf::MIGRATE_KEY, &key) {
            // Best effort: a `put` interrupted after Cloudflare accepted it
            // fails here with the key set.
            let _ = secrets.delete(script, wf::MIGRATE_KEY);
            let e = format!("could not set {} on `{script}`: {e}", wf::MIGRATE_KEY);
            results.extend(
                plan.classes
                    .iter()
                    .map(|(t, ids)| blank(t, ids.len(), e.clone())),
            );
            continue;
        }
        for (target, ids) in &plan.classes {
            let r = if stopped() {
                blank(target, ids.len(), "interrupted".to_string())
            } else {
                wake_class(&plan.url, target, ids, &key, wake, batch, timing, stopped)
            };
            let _ = writeln!(out, "{}", summary_line(&r));
            results.push(r);
        }
        if let Err(e) = secrets.delete(script, wf::MIGRATE_KEY) {
            let _ = writeln!(
                out,
                "bynk: could not delete {key_name} from `{script}`: {e}\n  delete it now: \
                 CLOUDFLARE_ACCOUNT_ID={account} wrangler secret delete {key_name} --name {script}",
                key_name = wf::MIGRATE_KEY,
                account = plan.account
            );
        }
    }
    results
}

/// One target's line in the run's output.
fn summary_line(r: &ClassResult) -> String {
    let head = format!(
        "{} ({}): {}",
        r.target.script, r.target.environment, r.target.agent
    );
    if let Some(e) = &r.error {
        return format!("{head}  not swept: {e}");
    }
    let mut line = format!(
        "{head}  {} with stored data, woke {} ({} failed)",
        r.listed,
        r.woke,
        r.failed.len()
    );
    if let Some(c) = r.current {
        line.push_str(&format!("; deployed at {c}"));
    }
    if let Some(a) = r.oldest_after {
        line.push_str(&format!(", oldest held now {a}"));
    }
    // Only once the Worker writes a layout beyond the original wholesale one
    // (layout 1) is there a layout to report progress on.
    if let Some(l) = r.layout.filter(|l| *l > 1) {
        line.push_str(&format!(
            "; layout {l}: {} moved up, {} already there",
            r.layout_moved, r.layout_already
        ));
        // An instance with no stored record, or whose layout marker is not a layout,
        // is in neither count, and is said so rather than counted as done.
        let neither = r.woke.saturating_sub(r.layout_moved + r.layout_already);
        if neither > 0 {
            line.push_str(&format!(", {neither} with no readable layout"));
        }
    }
    for (id, fault) in &r.failed {
        line.push_str(&format!("\n    {id}: {fault}"));
    }
    if r.pending_rows > 0 {
        line.push_str(&format!(
            "\n    pending: {} event{} undelivered in {} instance{} (the flush on wake could not send them; \
             they stay stored and the instance's alarm retries)",
            r.pending_rows,
            if r.pending_rows == 1 { "" } else { "s" },
            r.pending_instances,
            if r.pending_instances == 1 { "" } else { "s" },
        ));
    }
    for duplicates in r.duplicates.lines() {
        line.push('\n');
        line.push_str(&duplicates);
    }
    line
}

/// Wake one target's ids in batches. The first call carries no ids: it waits
/// for the key to reach the Worker and learns the version it writes.
#[allow(clippy::too_many_arguments)]
fn wake_class(
    url: &str,
    target: &Target,
    ids: &[String],
    key: &str,
    wake: &dyn Wake,
    batch: usize,
    timing: &Timing,
    stopped: &dyn Fn() -> bool,
) -> ClassResult {
    let path = format!("{}{}", wf::MIGRATE_PATH_PREFIX, target.agent);
    let context = target.class.rsplit_once('.').map_or("", |(u, _)| u);
    let call = |body: &str| -> Result<Answer, Refused> {
        let headers = signed_headers(key, context, &path, body, unix_now());
        match wake
            .post(&format!("{url}{path}"), &headers, body)
            .map_err(Refused::Other)?
        {
            (200, text) => parse_answer(&text).map_err(Refused::Other),
            (status @ (401 | 404), _) => Err(Refused::Key(status)),
            (status, _) => Err(Refused::Other(format!("the Worker answered {status}"))),
        }
    };
    let mut result = ClassResult {
        target: target.clone(),
        listed: ids.len(),
        woke: 0,
        failed: Vec::new(),
        current: None,
        oldest_after: None,
        layout: None,
        layout_moved: 0,
        layout_already: 0,
        duplicates: Default::default(),
        pending_instances: 0,
        pending_rows: 0,
        error: None,
    };
    let mut ready = Err(Refused::Other("not tried".to_string()));
    for attempt in 0..timing.ready_attempts.max(1) {
        if attempt > 0 {
            std::thread::sleep(timing.ready_pause);
        }
        ready = call(r#"{"ids":[]}"#);
        if ready.is_ok() || stopped() {
            break;
        }
    }
    match ready {
        Ok(a) => {
            result.current = Some(a.current);
            result.layout = a.layout;
        }
        Err(e) => {
            // A Worker built before this class existed (or before the lock was
            // in use) has no route for it.
            let hint = if matches!(e, Refused::Key(404)) {
                format!(
                    "; the deployed Worker has no wake route for `{}`: redeploy the `{}` \
                     environment first",
                    target.agent, target.environment
                )
            } else {
                String::new()
            };
            let e = match e {
                Refused::Key(status) => format!("the Worker answered {status}"),
                Refused::Other(e) => e,
            };
            result.error = Some(format!("the wake route did not answer: {e}{hint}"));
            return result;
        }
    }
    // The class's first answer proves one copy of the Worker has the key, not all of them: a
    // batch can still meet one that does not (#5598). Waking is idempotent, so such a batch is
    // asked again until the key has had its time to arrive. A batch that never gets through
    // spends the wait for the rest of the class, so a key that is really gone costs it once.
    let mut waits = timing.ready_attempts;
    let mut wake_batch = |body: &str| -> Result<Answer, String> {
        let mut retried = false;
        loop {
            match call(body) {
                Ok(a) => {
                    waits = timing.ready_attempts;
                    return Ok(a);
                }
                Err(Refused::Key(_)) if waits > 0 && !stopped() => {
                    waits -= 1;
                    std::thread::sleep(timing.ready_pause);
                }
                Err(Refused::Key(status)) => {
                    return Err(format!(
                        "the Worker had not picked up the sweep's key yet (it answered {status}); \
                         sweep again"
                    ));
                }
                Err(Refused::Other(_)) if !retried => retried = true,
                Err(Refused::Other(e)) => return Err(e),
            }
        }
    };
    let mut retry: Vec<String> = Vec::new();
    let absorb = |result: &mut ClassResult, answer: Answer, retry: Option<&mut Vec<String>>| {
        let mut retry = retry;
        for w in answer.results {
            result.duplicates.absorb(w.unique);
            if w.pending > 0 {
                result.pending_instances += 1;
                result.pending_rows += w.pending;
            }
            match w.outcome {
                Outcome::Woke {
                    after,
                    layout_before,
                } => {
                    result.woke += 1;
                    if let (Some(before), Some(now)) = (layout_before, result.layout) {
                        if before < now {
                            result.layout_moved += 1;
                        } else {
                            result.layout_already += 1;
                        }
                    }
                    if let Some(after) = after {
                        result.oldest_after =
                            Some(result.oldest_after.map_or(after, |o: i64| o.min(after)));
                    }
                }
                // A transport fault is worth one retry; a load fault is the
                // instance's own and would only repeat.
                Outcome::Fault(f) if is_transient(&f) && retry.is_some() => {
                    retry.as_mut().expect("checked").push(w.id)
                }
                Outcome::Fault(f) => result.failed.push((w.id, f)),
            }
        }
    };
    for chunk in ids.chunks(batch.max(1)) {
        if stopped() {
            result.error = Some("interrupted".to_string());
            return result;
        }
        let body = ids_body(chunk);
        match wake_batch(&body) {
            Ok(a) => absorb(&mut result, a, Some(&mut retry)),
            Err(e) => result
                .failed
                .extend(chunk.iter().map(|id| (id.clone(), e.clone()))),
        }
    }
    for chunk in std::mem::take(&mut retry).chunks(batch.max(1)) {
        let body = ids_body(chunk);
        match wake_batch(&body) {
            Ok(a) => absorb(&mut result, a, None),
            Err(e) => result
                .failed
                .extend(chunk.iter().map(|id| (id.clone(), e.clone()))),
        }
    }
    result
}

fn is_transient(fault: &str) -> bool {
    fault == "Unreachable" || fault.starts_with("Status")
}

fn ids_body(ids: &[String]) -> String {
    serde_json::json!({ "ids": ids }).to_string()
}

/// Why a wake got no answer to read.
#[derive(Debug)]
enum Refused {
    /// The copy of the Worker that took the call does not hold the run's key: `404` when it
    /// holds none (or has no such route), `401` when it holds another run's.
    Key(u16),
    Other(String),
}

/// The Worker's answer to one wake.
struct Answer {
    current: i64,
    /// The layout the Worker writes; absent from a Worker built before #3189.
    layout: Option<i64>,
    results: Vec<Woken>,
}

struct Woken {
    id: String,
    outcome: Outcome,
    /// The `@unique(by:)` duplicates this instance holds (#4390).
    unique: Vec<super::duplicates::Reported>,
    /// The outbox rows still stored after the instance's flush on wake (#3898 slice 5c).
    pending: u64,
}

enum Outcome {
    /// `after` is `None` for an object with no stored record.
    Woke {
        after: Option<i64>,
        /// The layout the instance's record was in before the wake.
        layout_before: Option<i64>,
    },
    Fault(String),
}

fn parse_answer(text: &str) -> Result<Answer, String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("unreadable answer: {e}"))?;
    let current = v
        .get("current")
        .and_then(serde_json::Value::as_i64)
        .ok_or("the answer names no current version")?;
    let results = v
        .get("results")
        .and_then(serde_json::Value::as_array)
        .ok_or("the answer has no results")?
        .iter()
        .map(|r| {
            let id = r
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let outcome = match r.get("fault").and_then(serde_json::Value::as_str) {
                // A fault of no known kind names its error's class (#5597); the Worker's log has
                // the rest, which can carry stored data.
                Some(f) => Outcome::Fault(match r.get("error").and_then(|e| e.as_str()) {
                    Some(error) => format!("{f} ({error}; the Worker's log has the error)"),
                    None => f.to_string(),
                }),
                None => Outcome::Woke {
                    after: r.get("after").and_then(serde_json::Value::as_i64),
                    layout_before: r.get("layoutBefore").and_then(serde_json::Value::as_i64),
                },
            };
            Woken {
                id,
                outcome,
                unique: super::duplicates::parse(r),
                pending: r
                    .get("pending")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            }
        })
        .collect();
    let layout = v.get("layout").and_then(serde_json::Value::as_i64);
    Ok(Answer {
        current,
        layout,
        results,
    })
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// The headers a sweep signs one wake with: the published call signature
/// (`bynk_check::wire_format::signing_input`), as `bynk.migrate`, under the
/// run's key.
pub(crate) fn signed_headers(
    key: &str,
    context: &str,
    path: &str,
    body: &str,
    now: u64,
) -> Vec<(String, String)> {
    signed_headers_as(wf::MIGRATE_CALLER, key, context, path, body, now)
}

/// The same signature, as `caller`: the headers that prove `caller` sent a `POST`
/// of `body` to `path` on `context`, under `key`.
pub(crate) fn signed_headers_as(
    caller: &str,
    key: &str,
    context: &str,
    path: &str,
    body: &str,
    now: u64,
) -> Vec<(String, String)> {
    let timestamp = now.to_string();
    let digest = hex(&Sha256::digest(body.as_bytes()));
    let input = wf::signing_input(caller, context, "POST", path, "", "1", &timestamp, &digest);
    vec![
        (wf::CALLER_HEADER.to_string(), caller.to_string()),
        (wf::TIMESTAMP_HEADER.to_string(), timestamp),
        (
            wf::SIGNATURE_HEADER.to_string(),
            hex(&hmac_sha256(key.as_bytes(), input.as_bytes())),
        ),
    ]
}

/// HMAC-SHA256 (RFC 2104), as `crypto.subtle` computes it for the runtime's
/// `verifyCall`.
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| k.map(|b| b ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// How long after a code deployment the floor waits (#2276 Decision B).
/// Cloudflare's objects listing was seen to show a newly stored instance 5 to
/// 11 minutes after its first write, so an instance the previous build first
/// stored just before a deploy can be missing from a sweep run straight after
/// it. 30 minutes is about three times the longest lag observed.
pub(crate) const SETTLING_MARGIN: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// The Workers whose listing may not have settled yet, each with why: one
/// deployed less than `margin` before `now`, or one whose last deployment
/// could not be read. A floor never rises on such a Worker's evidence (#2276
/// Decision C). A deployment time ahead of `now` (clock skew) counts as just
/// deployed.
pub(crate) fn unsettled(
    plans: &BTreeMap<Site, ScriptPlan>,
    now: std::time::SystemTime,
    margin: std::time::Duration,
) -> BTreeMap<Site, String> {
    let mut out = BTreeMap::new();
    for (site, plan) in plans {
        let (script, env) = site;
        match &plan.deployed_at {
            Err(e) => {
                out.insert(
                    site.clone(),
                    format!("could not read when `{script}` ({env}) was last deployed: {e}"),
                );
            }
            Ok(at) => {
                let age = now.duration_since(*at).unwrap_or_default();
                if age < margin {
                    let minutes = |d: std::time::Duration| d.as_secs().div_ceil(60);
                    out.insert(
                        site.clone(),
                        format!(
                            "`{script}` ({env}) was deployed {} minute(s) ago; Cloudflare's \
                             listing can lag a new instance by about 10 minutes, so the floor \
                             waits until {} minutes after a deploy; sweep again in {} minute(s)",
                            age.as_secs() / 60,
                            margin.as_secs() / 60,
                            minutes(margin - age)
                        ),
                    );
                }
            }
        }
    }
    out
}

/// The Workers whose account is not known, each with why its class's floor waits
/// (#5575). The run found a Worker of that name on `in_use`, but the
/// environment's own may be on another account, its instances never listed.
pub(crate) fn unplaced(selection: &Selection, in_use: &str) -> BTreeMap<Site, String> {
    selection
        .targets
        .iter()
        .filter(|t| t.account.is_none())
        .map(|t| {
            let env = &t.environment;
            (
                t.site(),
                format!(
                    "`bynk.deploy.lock` does not record which Cloudflare account `{}` ({env}) is \
                     on; it was swept on {in_use}. If that is the account `{env}` runs on, sweep \
                     again with `--account {env}={in_use}`; a deploy with CLOUDFLARE_ACCOUNT_ID \
                     set records it",
                    t.script
                ),
            )
        })
        .collect()
}

/// The floors this run can raise: for each class it covered in every
/// recorded environment, completely, the minimum of each environment's
/// deployed version and every woken instance's version, kept at or below the
/// lock's own version. A class with a Worker in `held` ([`unsettled`],
/// [`unplaced`]) keeps its floor. Only a rise is returned: `(class, from, to)`.
pub(crate) fn floor_raises(
    lock: &SchemaRegistry,
    selection: &Selection,
    results: &[ClassResult],
    held: &BTreeMap<Site, String>,
) -> Vec<(String, i64, i64)> {
    let mut raises = Vec::new();
    for (class, entry) in lock.agents() {
        if !selection.covers_all.get(class).copied().unwrap_or(false) {
            continue;
        }
        let mine: Vec<&ClassResult> = results
            .iter()
            .filter(|r| &r.target.class == class)
            .collect();
        let expected = selection
            .targets
            .iter()
            .filter(|t| &t.class == class)
            .count();
        if mine.len() != expected || mine.is_empty() || !mine.iter().all(|r| r.complete()) {
            continue;
        }
        if mine.iter().any(|r| held.contains_key(&r.target.site())) {
            continue;
        }
        let oldest = mine
            .iter()
            .flat_map(|r| r.current.into_iter().chain(r.oldest_after))
            .min()
            .expect("every complete result names its current version");
        let to = oldest.min(entry.version);
        if to > entry.floor {
            raises.push((class.clone(), entry.floor, to));
        }
    }
    raises
}

/// Why a class's floor stays where it is, for the run's closing lines.
pub(crate) fn floor_held_reason(
    class: &str,
    selection: &Selection,
    results: &[ClassResult],
    held: &BTreeMap<Site, String>,
    // Whether the floor would have risen had no Worker been held: only then
    // is that the reason (#2279 review).
    would_rise: bool,
) -> Option<String> {
    if selection.never_deployed.iter().any(|c| c == class) {
        return Some("its Worker is recorded in no environment".to_string());
    }
    if !selection.covers_all.get(class).copied().unwrap_or(false) {
        return Some(
            "this run did not cover every environment `bynk.deploy.lock` records".to_string(),
        );
    }
    if results
        .iter()
        .any(|r| r.target.class == class && !r.complete())
    {
        return Some("the sweep was incomplete".to_string());
    }
    if !would_rise {
        return None;
    }
    selection
        .targets
        .iter()
        .filter(|t| t.class == class)
        .find_map(|t| held.get(&t.site()).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bynk_project::schema_registry::{AgentEntry, AgentShape};
    use std::cell::RefCell;

    fn lock_with(classes: &[(&str, i64, i64)]) -> SchemaRegistry {
        let mut lock = SchemaRegistry::new();
        for (class, version, floor) in classes {
            lock.insert_agent(
                class.to_string(),
                AgentEntry {
                    version: *version,
                    floor: *floor,
                    shapes: (*floor..=*version)
                        .map(|v| AgentShape {
                            version: v,
                            additive: false,
                            fields: Vec::new(),
                        })
                        .collect(),
                    renamed_from: Vec::new(),
                    timers: Vec::new(),
                },
            );
        }
        lock
    }

    fn deployed(entries: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        entries
            .iter()
            .map(|(w, envs)| (w.to_string(), envs.iter().map(|e| e.to_string()).collect()))
            .collect()
    }

    /// No account recorded or given, as a ledger written before #5575 has it.
    fn unrecorded() -> Accounts {
        Accounts::default()
    }

    fn site(script: &str, environment: &str) -> Site {
        (script.to_string(), environment.to_string())
    }

    impl<S: Secrets> Secrets for &S {
        fn put(&self, script: &str, name: &str, value: &str) -> Result<(), CloudflareError> {
            (**self).put(script, name, value)
        }
        fn delete(&self, script: &str, name: &str) -> Result<(), CloudflareError> {
            (**self).delete(script, name)
        }
    }

    #[test]
    fn hmac_matches_rfc_4231_case_2() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn the_signature_covers_the_published_signing_input() {
        let headers = signed_headers("k", "shop", "/_bynk/migrate/Cart", "{}", 1_700_000_000);
        let digest = hex(&Sha256::digest(b"{}"));
        let input = wf::signing_input(
            "bynk.migrate",
            "shop",
            "POST",
            "/_bynk/migrate/Cart",
            "",
            "1",
            "1700000000",
            &digest,
        );
        assert_eq!(
            headers,
            vec![
                ("X-Bynk-Caller".to_string(), "bynk.migrate".to_string()),
                ("X-Bynk-Timestamp".to_string(), "1700000000".to_string()),
                (
                    "X-Bynk-Signature".to_string(),
                    hex(&hmac_sha256(b"k", input.as_bytes()))
                ),
            ]
        );
    }

    #[test]
    fn selection_covers_every_recorded_environment_unless_narrowed() {
        let lock = lock_with(&[("shop.Cart", 2, 1), ("billing.Ledger", 1, 1)]);
        let deployed = deployed(&[("shop", &["default", "staging"])]);
        let all = select(
            &lock,
            &deployed,
            &WorkerLayout::identity(),
            None,
            &[],
            &unrecorded(),
        )
        .unwrap();
        assert_eq!(
            all.targets
                .iter()
                .map(|t| (t.class.as_str(), t.script.as_str()))
                .collect::<Vec<_>>(),
            vec![("shop.Cart", "shop"), ("shop.Cart", "shop-staging")]
        );
        assert!(all.covers_all["shop.Cart"]);
        assert_eq!(all.never_deployed, vec!["billing.Ledger".to_string()]);

        let narrowed = select(
            &lock,
            &deployed,
            &WorkerLayout::identity(),
            Some("shop"),
            &["staging".to_string()],
            &unrecorded(),
        )
        .unwrap();
        assert_eq!(narrowed.targets.len(), 1);
        assert!(!narrowed.covers_all["shop.Cart"]);

        assert!(
            select(
                &lock,
                &deployed,
                &WorkerLayout::identity(),
                Some("nope"),
                &[],
                &unrecorded(),
            )
            .is_err()
        );
        assert!(
            select(
                &lock,
                &deployed,
                &WorkerLayout::identity(),
                None,
                &["prod".to_string()],
                &unrecorded(),
            )
            .is_err()
        );
    }

    /// #3686: a group member's classes sweep against the group's Worker, under
    /// the script name the group deploys as (its `name`, when it has one).
    #[test]
    fn a_group_members_class_sweeps_the_groups_script() {
        let groups = bynk_project::worker_groups::WorkerGroups::from([(
            "store".to_string(),
            bynk_project::worker_groups::WorkerGroup {
                contexts: vec!["shop.cart".to_string(), "shop.orders".to_string()],
                name: Some("storefront".to_string()),
                ..Default::default()
            },
        )]);
        let layout = WorkerLayout::from_groups(&groups);
        let lock = lock_with(&[("shop.cart.Cart", 2, 1)]);
        let deployed = deployed(&[("store", &["default", "staging"])]);
        let all = select(&lock, &deployed, &layout, None, &[], &unrecorded()).unwrap();
        assert!(all.never_deployed.is_empty(), "{:?}", all.never_deployed);
        assert_eq!(
            all.targets
                .iter()
                .map(|t| (t.worker.as_str(), t.script.as_str()))
                .collect::<Vec<_>>(),
            vec![("store", "storefront"), ("store", "storefront-staging")]
        );
        assert!(all.covers_all["shop.cart.Cart"]);
        // `--context` still takes the member's own name, dotted or dashed.
        for context in ["shop.cart", "shop-cart", "store"] {
            let one = select(&lock, &deployed, &layout, Some(context), &[], &unrecorded()).unwrap();
            assert_eq!(one.targets.len(), 2, "--context {context}");
        }
    }

    struct FakeCloudflare;

    impl Cloudflare for FakeCloudflare {
        fn namespaces(&self) -> Result<Vec<Namespace>, crate::cloudflare::CloudflareError> {
            Ok(vec![
                Namespace {
                    id: "ns-default".into(),
                    script: "shop".into(),
                    class: "Cart".into(),
                },
                Namespace {
                    id: "ns-other".into(),
                    script: "elsewhere".into(),
                    class: "Cart".into(),
                },
            ])
        }
        fn stored_objects(
            &self,
            namespace: &str,
        ) -> Result<Vec<String>, crate::cloudflare::CloudflareError> {
            assert_eq!(namespace, "ns-default");
            Ok((0..5).map(|i| format!("id{i}")).collect())
        }
        fn workers_dev_url(
            &self,
            script: &str,
        ) -> Result<Option<String>, crate::cloudflare::CloudflareError> {
            Ok((script == "shop").then(|| "https://shop.acct.workers.dev".to_string()))
        }
        fn last_code_deployment(
            &self,
            script: &str,
        ) -> Result<std::time::SystemTime, crate::cloudflare::CloudflareError> {
            if script == "shop" {
                Ok(std::time::UNIX_EPOCH)
            } else {
                Err("no permission".into())
            }
        }
    }

    #[test]
    fn prepare_lists_by_worker_and_class_and_finds_each_url() {
        let lock = lock_with(&[("shop.Cart", 2, 1)]);
        let sel = select(
            &lock,
            &deployed(&[("shop", &["default", "staging"])]),
            &WorkerLayout::identity(),
            None,
            &[],
            &unrecorded(),
        )
        .unwrap();
        // `shop-staging` is not on workers.dev and has no override.
        let err = prepare(&sel, |_| FakeCloudflare, "acct", &BTreeMap::new()).unwrap_err();
        assert!(err.contains("--url shop-staging=https://"), "{err}");
        let urls = BTreeMap::from([(
            "shop-staging".to_string(),
            "https://staging.example.com/".to_string(),
        )]);
        let plans = prepare(&sel, |_| FakeCloudflare, "acct", &urls).unwrap();
        assert_eq!(
            plans[&site("shop", "default")].url,
            "https://shop.acct.workers.dev"
        );
        assert_eq!(plans[&site("shop", "default")].classes[0].1.len(), 5);
        // No namespace in staging: nothing stored there, but still woken for
        // its `current`.
        assert_eq!(
            plans[&site("shop-staging", "staging")].url,
            "https://staging.example.com"
        );
        assert!(
            plans[&site("shop-staging", "staging")].classes[0]
                .1
                .is_empty()
        );
    }

    #[derive(Default)]
    struct FakeSecrets {
        log: RefCell<Vec<String>>,
        fail_put: bool,
    }

    impl Secrets for FakeSecrets {
        fn put(
            &self,
            script: &str,
            name: &str,
            _value: &str,
        ) -> Result<(), crate::cloudflare::CloudflareError> {
            self.log.borrow_mut().push(format!("put {script} {name}"));
            if self.fail_put {
                Err("no permission".into())
            } else {
                Ok(())
            }
        }
        fn delete(
            &self,
            script: &str,
            name: &str,
        ) -> Result<(), crate::cloudflare::CloudflareError> {
            self.log
                .borrow_mut()
                .push(format!("delete {script} {name}"));
            Ok(())
        }
    }

    /// A Worker at `current` whose instances start at `before`; ids in
    /// `flaky` fail transiently once, ids in `broken` fault on load.
    struct FakeWorker {
        current: i64,
        before: i64,
        flaky: RefCell<Vec<String>>,
        broken: Vec<String>,
        calls: RefCell<Vec<usize>>,
        not_ready: RefCell<u32>,
        /// How each call that carries ids is refused first: a status per refusal, in order.
        lagging: RefCell<Vec<u16>>,
        /// The layout the Worker writes and the one its instances start in;
        /// `None` is a Worker that reports no layout at all.
        layouts: Option<(i64, i64)>,
        /// Ids answered with exactly this result object instead of the default.
        answers: Vec<(String, serde_json::Value)>,
    }

    impl FakeWorker {
        fn new(current: i64, before: i64) -> Self {
            FakeWorker {
                current,
                before,
                flaky: RefCell::new(Vec::new()),
                broken: Vec::new(),
                calls: RefCell::new(Vec::new()),
                not_ready: RefCell::new(0),
                lagging: RefCell::new(Vec::new()),
                layouts: None,
                answers: Vec::new(),
            }
        }
    }

    impl Wake for FakeWorker {
        fn post(
            &self,
            url: &str,
            headers: &[(String, String)],
            body: &str,
        ) -> Result<(u16, String), String> {
            assert!(url.ends_with("/_bynk/migrate/Cart"), "{url}");
            assert_eq!(headers[0].1, "bynk.migrate");
            if *self.not_ready.borrow() > 0 {
                *self.not_ready.borrow_mut() -= 1;
                return Ok((404, "Not found".into()));
            }
            let v: serde_json::Value = serde_json::from_str(body).unwrap();
            let ids: Vec<String> = v["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i.as_str().unwrap().to_string())
                .collect();
            if !ids.is_empty()
                && let Some(status) = self.lagging.borrow_mut().pop()
            {
                return Ok((status, String::new()));
            }
            self.calls.borrow_mut().push(ids.len());
            let results: Vec<serde_json::Value> = ids
                .iter()
                .map(|id| {
                    let mut flaky = self.flaky.borrow_mut();
                    if let Some((_, answer)) = self.answers.iter().find(|(a, _)| a == id) {
                        answer.clone()
                    } else if let Some(at) = flaky.iter().position(|f| f == id) {
                        flaky.remove(at);
                        serde_json::json!({ "id": id, "fault": "Unreachable" })
                    } else if self.broken.contains(id) {
                        serde_json::json!({ "id": id, "before": 1, "fault": "NoMigrationPath" })
                    } else if let Some((_, from)) = self.layouts {
                        serde_json::json!({
                            "id": id, "before": self.before, "after": self.current,
                            "layoutBefore": from
                        })
                    } else {
                        serde_json::json!({ "id": id, "before": self.before, "after": self.current })
                    }
                })
                .collect();
            let mut answer = serde_json::json!({ "current": self.current, "results": results });
            if let Some((now, _)) = self.layouts {
                answer["layout"] = now.into();
            }
            Ok((200, answer.to_string()))
        }
    }

    const NOW: Timing = Timing {
        ready_attempts: 3,
        ready_pause: std::time::Duration::from_millis(0),
    };

    fn one_plan(ids: usize) -> BTreeMap<Site, ScriptPlan> {
        let target = Target {
            class: "shop.Cart".into(),
            agent: "Cart".into(),
            worker: "shop".into(),
            environment: "default".into(),
            script: "shop".into(),
            account: None,
        };
        BTreeMap::from([(
            site("shop", "default"),
            ScriptPlan {
                account: "acct".into(),
                url: "https://shop.acct.workers.dev".into(),
                classes: vec![(target, (0..ids).map(|i| format!("id{i}")).collect())],
                deployed_at: Ok(std::time::UNIX_EPOCH),
            },
        )])
    }

    fn run(
        plans: &BTreeMap<Site, ScriptPlan>,
        secrets: &FakeSecrets,
        worker: &FakeWorker,
        stopped: bool,
    ) -> (Vec<ClassResult>, String) {
        let mut out = Vec::new();
        let results = execute(
            plans,
            |_| secrets,
            worker,
            2,
            &NOW,
            &|| Ok("key".to_string()),
            &|| stopped,
            &mut out,
        );
        (results, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_sweep_batches_retries_once_and_deletes_its_key() {
        let secrets = FakeSecrets::default();
        let worker = FakeWorker::new(3, 2);
        worker.flaky.borrow_mut().push("id1".into());
        *worker.not_ready.borrow_mut() = 1;
        let (results, out) = run(&one_plan(5), &secrets, &worker, false);
        let r = &results[0];
        assert!(r.complete(), "{r:?}");
        assert_eq!((r.woke, r.current, r.oldest_after), (5, Some(3), Some(3)));
        // The readiness probe (empty), three batches of at most 2, then the
        // one retried id.
        assert_eq!(*worker.calls.borrow(), vec![0, 2, 2, 1, 1]);
        assert_eq!(
            *secrets.log.borrow(),
            vec![
                "put shop BYNK_MIGRATE_KEY".to_string(),
                "delete shop BYNK_MIGRATE_KEY".to_string()
            ]
        );
        assert!(
            out.contains(
                "shop (default): Cart  5 with stored data, woke 5 (0 failed); deployed at 3"
            ),
            "{out}"
        );
    }

    /// #5598: the class's first answer came from a copy of the Worker with the key; a batch then
    /// meets copies without it (`404`) or still on the last run's (`401`).
    #[test]
    fn a_batch_that_meets_a_worker_without_the_key_yet_waits_and_asks_again() {
        let secrets = FakeSecrets::default();
        let worker = FakeWorker::new(3, 2);
        *worker.lagging.borrow_mut() = vec![404, 401, 404];
        let (results, out) = run(&one_plan(3), &secrets, &worker, false);
        assert!(results[0].complete(), "{:?}", results[0]);
        assert_eq!(results[0].woke, 3);
        assert_eq!(*worker.calls.borrow(), vec![0, 2, 1]);
        assert!(out.contains("woke 3 (0 failed)"), "{out}");
    }

    #[test]
    fn a_key_that_never_arrives_is_said_so_and_waited_for_once() {
        let secrets = FakeSecrets::default();
        let worker = FakeWorker::new(3, 2);
        *worker.lagging.borrow_mut() = vec![404; 50];
        let (results, out) = run(&one_plan(6), &secrets, &worker, false);
        assert!(!results[0].complete());
        assert_eq!(results[0].failed.len(), 6);
        assert!(
            out.contains("id0: the Worker had not picked up the sweep's key yet (it answered 404)"),
            "{out}"
        );
        // The first batch: one call and three waited retries. The other two: one call each.
        assert_eq!(worker.lagging.borrow().len(), 50 - 6);
        assert_eq!(secrets.log.borrow().len(), 2, "the key is still deleted");
    }

    /// Any other refusal keeps its one immediate retry.
    #[test]
    fn a_batch_refused_for_another_reason_is_retried_once() {
        let secrets = FakeSecrets::default();
        let worker = FakeWorker::new(3, 2);
        *worker.lagging.borrow_mut() = vec![500];
        assert!(run(&one_plan(2), &secrets, &worker, false).0[0].complete());
        *worker.lagging.borrow_mut() = vec![500, 500];
        let (results, _) = run(&one_plan(2), &secrets, &worker, false);
        assert_eq!(results[0].failed[0].1, "the Worker answered 500");
    }

    #[test]
    fn a_fault_of_no_known_kind_names_its_error() {
        let secrets = FakeSecrets::default();
        let mut worker = FakeWorker::new(3, 3);
        worker.answers = vec![(
            "id0".into(),
            serde_json::json!({ "id": "id0", "before": 1, "fault": "Fault", "error": "TypeError" }),
        )];
        let (_, out) = run(&one_plan(1), &secrets, &worker, false);
        assert!(
            out.contains("id0: Fault (TypeError; the Worker's log has the error)"),
            "{out}"
        );
    }

    #[test]
    fn a_load_fault_leaves_the_sweep_incomplete() {
        let secrets = FakeSecrets::default();
        let mut worker = FakeWorker::new(3, 3);
        worker.broken.push("id0".into());
        let (results, out) = run(&one_plan(2), &secrets, &worker, false);
        assert!(!results[0].complete());
        assert_eq!(
            results[0].failed,
            vec![("id0".to_string(), "NoMigrationPath".to_string())]
        );
        assert!(out.contains("id0: NoMigrationPath"), "{out}");
        assert_eq!(secrets.log.borrow().len(), 2, "the key is still deleted");
    }

    #[test]
    fn a_failed_put_wakes_nothing_and_an_interrupt_still_deletes_the_key() {
        let secrets = FakeSecrets {
            fail_put: true,
            ..Default::default()
        };
        let worker = FakeWorker::new(3, 2);
        let (results, _) = run(&one_plan(2), &secrets, &worker, false);
        assert!(
            results[0]
                .error
                .as_deref()
                .unwrap()
                .contains("no permission")
        );
        assert!(worker.calls.borrow().is_empty());
        // A put that failed may still have landed, so the key is deleted too.
        assert_eq!(
            secrets.log.borrow().last().map(String::as_str),
            Some("delete shop BYNK_MIGRATE_KEY")
        );

        let secrets = FakeSecrets::default();
        let (results, _) = run(&one_plan(2), &secrets, &worker, true);
        assert_eq!(results[0].error.as_deref(), Some("interrupted"));
        assert_eq!(
            *secrets.log.borrow(),
            vec![
                "put shop BYNK_MIGRATE_KEY".to_string(),
                "delete shop BYNK_MIGRATE_KEY".to_string()
            ]
        );
    }

    #[test]
    fn layout_progress_is_reported_once_the_worker_writes_a_later_layout() {
        let secrets = FakeSecrets::default();
        let mut worker = FakeWorker::new(3, 3);
        worker.layouts = Some((2, 1));
        let (results, out) = run(&one_plan(3), &secrets, &worker, false);
        let r = &results[0];
        assert!(r.complete(), "{r:?}");
        assert_eq!((r.layout, r.layout_moved), (Some(2), 3));
        assert!(
            out.contains("layout 2: 3 moved up, 0 already there"),
            "{out}"
        );

        // Instances already in the Worker's layout are counted as already there.
        let mut worker = FakeWorker::new(3, 3);
        worker.layouts = Some((2, 2));
        let (results, out) = run(&one_plan(2), &secrets, &worker, false);
        assert_eq!(results[0].layout_moved, 0);
        assert!(
            out.contains("layout 2: 0 moved up, 2 already there"),
            "{out}"
        );
    }

    #[test]
    fn empty_instances_and_unreadable_markers_are_not_counted_as_already_there() {
        let secrets = FakeSecrets::default();
        let mut worker = FakeWorker::new(3, 3);
        worker.layouts = Some((2, 1));
        worker.answers = vec![
            // No stored record: the wake answers before and after as null.
            (
                "id0".into(),
                serde_json::json!({ "id": "id0", "before": null, "after": null }),
            ),
            // A marker that is not a layout: layoutBefore is null.
            (
                "id1".into(),
                serde_json::json!({ "id": "id1", "before": 3, "after": 3, "layoutBefore": null }),
            ),
            // Already in the Worker's layout.
            (
                "id2".into(),
                serde_json::json!({ "id": "id2", "before": 3, "after": 3, "layoutBefore": 2 }),
            ),
        ];
        // id3 and id4 take the default: layout 1, so they move up.
        let (results, out) = run(&one_plan(5), &secrets, &worker, false);
        let r = &results[0];
        assert_eq!((r.layout_moved, r.layout_already), (2, 1), "{r:?}");
        assert!(
            out.contains("layout 2: 2 moved up, 1 already there, 2 with no readable layout"),
            "{out}"
        );
    }

    #[test]
    fn the_original_layout_and_a_worker_that_reports_none_add_nothing_to_the_line() {
        let secrets = FakeSecrets::default();
        let mut worker = FakeWorker::new(3, 2);
        worker.layouts = Some((1, 1));
        let (_, out) = run(&one_plan(2), &secrets, &worker, false);
        assert!(!out.contains("layout"), "{out}");
        let (results, out) = run(&one_plan(2), &secrets, &FakeWorker::new(3, 2), false);
        assert_eq!(results[0].layout, None);
        assert!(!out.contains("layout"), "{out}");
    }

    #[test]
    fn a_layout_never_changes_whether_the_floor_may_rise() {
        // The same sweep with and without a layout answer raises the same floor.
        let secrets = FakeSecrets::default();
        let plain = run(&one_plan(3), &secrets, &FakeWorker::new(3, 3), false).0;
        let mut worker = FakeWorker::new(3, 3);
        worker.layouts = Some((2, 1));
        let with_layout = run(&one_plan(3), &secrets, &worker, false).0;
        assert_eq!(plain[0].complete(), with_layout[0].complete());
        assert_eq!(plain[0].oldest_after, with_layout[0].oldest_after);
        assert_eq!(plain[0].current, with_layout[0].current);
    }

    #[test]
    fn a_worker_without_the_route_is_reported_as_needing_a_redeploy() {
        let secrets = FakeSecrets::default();
        let worker = FakeWorker::new(3, 2);
        *worker.not_ready.borrow_mut() = 10;
        let (results, _) = run(&one_plan(1), &secrets, &worker, false);
        let error = results[0].error.as_deref().unwrap();
        assert!(
            error.contains("no wake route for `Cart`: redeploy the `default` environment first"),
            "{error}"
        );
        assert_eq!(secrets.log.borrow().len(), 2, "the key is still deleted");
    }

    fn result(env: &str, current: i64, oldest: Option<i64>, complete: bool) -> ClassResult {
        ClassResult {
            target: Target {
                class: "shop.Cart".into(),
                agent: "Cart".into(),
                worker: "shop".into(),
                environment: env.into(),
                script: crate::deploy::deployed_worker_name(env, "shop"),
                account: None,
            },
            listed: 1,
            woke: 1,
            failed: if complete {
                Vec::new()
            } else {
                vec![("x".into(), "Unreachable".into())]
            },
            current: Some(current),
            oldest_after: oldest,
            layout: None,
            layout_moved: 0,
            layout_already: 0,
            duplicates: Default::default(),
            pending_instances: 0,
            pending_rows: 0,
            error: None,
        }
    }

    #[test]
    fn existing_unique_duplicates_are_reported_without_failing_or_holding_the_sweep() {
        let secrets = FakeSecrets::default();
        let mut worker = FakeWorker::new(3, 3);
        worker.answers = vec![(
            "id0".to_string(),
            serde_json::json!({
                "id": "id0", "before": 3, "after": 3,
                "unique": [{ "map": "people", "by": "email", "holders": [2, 2, 4] }]
            }),
        )];
        let (results, out) = run(&one_plan(2), &secrets, &worker, false);
        assert!(results[0].complete(), "duplicates never fail a sweep");
        assert_eq!(results[0].woke, 2);
        assert!(
            out.contains(
                "@unique(by: email) on `people`: 3 values are held by more than one key: \
                 2, 2 and 4 holders (in 1 instance)"
            ),
            "{out}"
        );
        let (clean, out) = run(&one_plan(2), &secrets, &FakeWorker::new(3, 3), false);
        assert!(clean[0].duplicates.lines().is_empty());
        assert!(!out.contains("@unique"), "{out}");
    }

    #[test]
    fn undelivered_outbox_rows_are_reported_per_class_without_failing_or_holding_the_sweep() {
        let secrets = FakeSecrets::default();
        let mut worker = FakeWorker::new(3, 3);
        worker.answers = vec![
            (
                "id0".to_string(),
                serde_json::json!({ "id": "id0", "before": 3, "after": 3, "pending": 2 }),
            ),
            // An erased instance (no record) can still hold rows.
            (
                "id1".to_string(),
                serde_json::json!({ "id": "id1", "before": null, "after": null, "pending": 1 }),
            ),
        ];
        let (results, out) = run(&one_plan(2), &secrets, &worker, false);
        assert!(
            results[0].complete(),
            "a queue that is down never fails a sweep"
        );
        assert_eq!(
            (results[0].pending_instances, results[0].pending_rows),
            (2, 3)
        );
        assert!(
            out.contains("pending: 3 events undelivered in 2 instances"),
            "{out}"
        );
        let (clean, out) = run(&one_plan(2), &secrets, &FakeWorker::new(3, 3), false);
        assert_eq!(clean[0].pending_rows, 0);
        assert!(!out.contains("pending:"), "{out}");
    }

    #[test]
    fn the_floor_rises_only_on_a_complete_run_over_every_environment() {
        let lock = lock_with(&[("shop.Cart", 4, 1)]);
        let both = select(
            &lock,
            &deployed(&[("shop", &["default", "staging"])]),
            &WorkerLayout::identity(),
            None,
            &[],
            &unrecorded(),
        )
        .unwrap();
        // Staging holds no instances but runs version 3: the floor stops at 3.
        let results = vec![
            result("default", 4, Some(4), true),
            result("staging", 3, None, true),
        ];
        assert_eq!(
            floor_raises(&lock, &both, &results, &BTreeMap::new()),
            vec![("shop.Cart".to_string(), 1, 3)]
        );
        // One failed wake anywhere holds it.
        let results = vec![
            result("default", 4, Some(4), false),
            result("staging", 4, None, true),
        ];
        assert!(floor_raises(&lock, &both, &results, &BTreeMap::new()).is_empty());
        assert_eq!(
            floor_held_reason("shop.Cart", &both, &results, &BTreeMap::new(), true).as_deref(),
            Some("the sweep was incomplete")
        );
        // A run narrowed to one environment never raises it.
        let one = select(
            &lock,
            &deployed(&[("shop", &["default", "staging"])]),
            &WorkerLayout::identity(),
            None,
            &["default".to_string()],
            &unrecorded(),
        )
        .unwrap();
        let results = vec![result("default", 4, Some(4), true)];
        assert!(floor_raises(&lock, &one, &results, &BTreeMap::new()).is_empty());
        // A Worker deployed ahead of the local lock never pushes the floor
        // past the lock's own version.
        let results = vec![
            result("default", 5, Some(5), true),
            result("staging", 5, Some(5), true),
        ];
        assert_eq!(
            floor_raises(&lock, &both, &results, &BTreeMap::new()),
            vec![("shop.Cart".to_string(), 1, 4)]
        );
    }

    #[test]
    fn the_floor_waits_until_every_swept_worker_has_settled() {
        use std::time::{Duration, UNIX_EPOCH};
        let lock = lock_with(&[("shop.Cart", 4, 1)]);
        let both = select(
            &lock,
            &deployed(&[("shop", &["default", "staging"])]),
            &WorkerLayout::identity(),
            None,
            &[],
            &unrecorded(),
        )
        .unwrap();
        let results = vec![
            result("default", 4, Some(4), true),
            result("staging", 4, None, true),
        ];
        let plan = |at: Result<std::time::SystemTime, String>, env: &str| ScriptPlan {
            account: "acct".into(),
            url: String::new(),
            classes: vec![(result(env, 4, None, true).target, Vec::new())],
            deployed_at: at,
        };
        let now = UNIX_EPOCH + Duration::from_secs(10_000);
        let plans = BTreeMap::from([
            (
                site("shop", "default"),
                plan(Ok(now - Duration::from_secs(31 * 60)), "default"),
            ),
            (
                site("shop-staging", "staging"),
                plan(Ok(now - Duration::from_secs(4 * 60)), "staging"),
            ),
        ]);
        let waiting = unsettled(&plans, now, SETTLING_MARGIN);
        assert_eq!(
            waiting.keys().collect::<Vec<_>>(),
            vec![&site("shop-staging", "staging")]
        );
        assert!(floor_raises(&lock, &both, &results, &waiting).is_empty());
        let why = floor_held_reason("shop.Cart", &both, &results, &waiting, true).unwrap();
        // A floor that would not have risen anyway is not blamed on the margin.
        assert_eq!(
            floor_held_reason("shop.Cart", &both, &results, &waiting, false),
            None
        );
        assert!(
            why.contains("`shop-staging` (staging) was deployed 4 minute(s) ago")
                && why.contains("sweep again in 26 minute(s)"),
            "{why}"
        );
        // Settled everywhere: the floor rises.
        let settled = unsettled(
            &BTreeMap::from([(
                site("shop", "default"),
                plan(Ok(now - Duration::from_secs(3600)), "default"),
            )]),
            now,
            SETTLING_MARGIN,
        );
        assert!(settled.is_empty());
        assert_eq!(
            floor_raises(&lock, &both, &results, &settled),
            vec![("shop.Cart".to_string(), 1, 4)]
        );
        // An unreadable deployment, or one ahead of the local clock, holds it.
        let held = unsettled(
            &BTreeMap::from([
                (site("shop", "default"), plan(Err("403".into()), "default")),
                (
                    site("shop-staging", "staging"),
                    plan(Ok(now + Duration::from_secs(60)), "staging"),
                ),
            ]),
            now,
            SETTLING_MARGIN,
        );
        assert!(
            held[&site("shop", "default")]
                .contains("could not read when `shop` (default) was last deployed: 403")
        );
        assert!(held[&site("shop-staging", "staging")].contains("deployed 0 minute(s) ago"));
    }

    #[test]
    fn prepare_reads_each_workers_last_deployment_without_failing_on_it() {
        let lock = lock_with(&[("shop.Cart", 2, 1)]);
        let sel = select(
            &lock,
            &deployed(&[("shop", &["default", "staging"])]),
            &WorkerLayout::identity(),
            None,
            &[],
            &unrecorded(),
        )
        .unwrap();
        let urls = BTreeMap::from([(
            "shop-staging".to_string(),
            "https://s.example.com".to_string(),
        )]);
        let plans = prepare(&sel, |_| FakeCloudflare, "acct", &urls).unwrap();
        assert_eq!(
            plans[&site("shop", "default")].deployed_at,
            Ok(std::time::UNIX_EPOCH)
        );
        assert_eq!(
            plans[&site("shop-staging", "staging")].deployed_at,
            Err("no permission".to_string())
        );
    }

    /// #5575: staging is on account `sss` and production on `ppp`. `sss` may also hold an old
    /// `shop-production`, from before production had an account of its own.
    struct TwoAccounts<'a> {
        account: String,
        stale_production: bool,
        log: &'a RefCell<Vec<String>>,
    }

    impl TwoAccounts<'_> {
        fn has(&self, script: &str) -> bool {
            match self.account.as_str() {
                "ppp" => script == "shop-production",
                _ => script == "shop-staging" || self.stale_production,
            }
        }
    }

    impl Cloudflare for TwoAccounts<'_> {
        fn namespaces(&self) -> Result<Vec<Namespace>, CloudflareError> {
            Ok(["shop-production", "shop-staging"]
                .into_iter()
                .filter(|s| self.has(s))
                .map(|script| Namespace {
                    id: format!("{}/{script}", self.account),
                    script: script.into(),
                    class: "Cart".into(),
                })
                .collect())
        }
        fn stored_objects(&self, namespace: &str) -> Result<Vec<String>, CloudflareError> {
            Ok(match namespace {
                "ppp/shop-production" => vec!["order1".into(), "order2".into()],
                _ => Vec::new(),
            })
        }
        fn workers_dev_url(&self, script: &str) -> Result<Option<String>, CloudflareError> {
            Ok(Some(format!(
                "https://{script}.{}.workers.dev",
                self.account
            )))
        }
        fn last_code_deployment(
            &self,
            script: &str,
        ) -> Result<std::time::SystemTime, CloudflareError> {
            if self.has(script) {
                return Ok(std::time::UNIX_EPOCH);
            }
            Err(crate::cloudflare::rest::RestError::answered(
                "GET",
                "/deployments",
                404,
                r#"[{"code":10007,"message":"This Worker does not exist on your account."}]"#,
            )
            .into())
        }
    }

    impl Secrets for TwoAccounts<'_> {
        fn put(&self, script: &str, _: &str, _: &str) -> Result<(), CloudflareError> {
            self.log
                .borrow_mut()
                .push(format!("{} {script}", self.account));
            Ok(())
        }
        fn delete(&self, _: &str, _: &str) -> Result<(), CloudflareError> {
            Ok(())
        }
    }

    /// What a run over both environments did: the accounts and Workers it set a key on, the
    /// floors it raised, and why `shop.Cart`'s was held.
    type Ran = (Vec<String>, Vec<(String, i64, i64)>, Option<String>);

    /// A run under `CLOUDFLARE_ACCOUNT_ID=sss`, as `sweep_run` puts it together.
    fn sweep_both(accounts: &Accounts, stale_production: bool) -> Result<Ran, String> {
        let lock = lock_with(&[("shop.Cart", 3, 1)]);
        let sel = select(
            &lock,
            &deployed(&[("shop", &["production", "staging"])]),
            &WorkerLayout::identity(),
            None,
            &[],
            accounts,
        )?;
        let log = RefCell::new(Vec::new());
        let on = |account: &str| TwoAccounts {
            account: account.to_string(),
            stale_production,
            log: &log,
        };
        // `--url` is how a Worker on a custom domain is swept: its `workers.dev` lookup,
        // which would fail for a missing Worker, is never made.
        let urls = BTreeMap::from([(
            "shop-production".to_string(),
            "https://shop.example.com".to_string(),
        )]);
        let plans = prepare(&sel, on, "sss", &urls)?;
        let results = execute(
            &plans,
            on,
            &FakeWorker::new(3, 1),
            40,
            &NOW,
            &|| Ok("key".to_string()),
            &|| false,
            &mut Vec::new(),
        );
        let mut held = unsettled(&plans, std::time::SystemTime::now(), SETTLING_MARGIN);
        held.extend(unplaced(&sel, "sss"));
        let raises = floor_raises(&lock, &sel, &results, &held);
        let would = !floor_raises(&lock, &sel, &results, &BTreeMap::new()).is_empty();
        let why = floor_held_reason("shop.Cart", &sel, &results, &held, would);
        Ok((log.into_inner(), raises, why))
    }

    fn recorded(entries: &[(&str, &str)]) -> BTreeMap<(String, String), String> {
        entries
            .iter()
            .map(|(env, id)| ((env.to_string(), "shop".to_string()), id.to_string()))
            .collect()
    }

    /// #5575: a Worker the account does not have refuses the run before any key is set, which
    /// would create a Worker there.
    #[test]
    fn a_worker_missing_from_the_account_refuses_the_run() {
        let err = sweep_both(&unrecorded(), false).unwrap_err();
        assert!(
            err.contains("account sss (CLOUDFLARE_ACCOUNT_ID) has no Worker `shop-production`")
                && err.contains("`production` may be on another Cloudflare account")
                && err.contains("--account production=<account id>"),
            "{err}"
        );
        // The same, for an account the ledger names.
        let wrong = Accounts::new(recorded(&[("staging", "ppp"), ("production", "ppp")]), &[]);
        let err = sweep_both(&wrong.unwrap(), false).unwrap_err();
        assert!(
            err.contains("account ppp has no Worker `shop-staging`"),
            "{err}"
        );
    }

    /// #5575, as reproduced: an old Worker of the same name on the run's account answers like the
    /// real one, and the floor rose from 1 to 3 over production's unswept instances.
    #[test]
    fn a_floor_never_rises_over_a_worker_whose_account_is_unknown() {
        let (_, raises, why) = sweep_both(&unrecorded(), true).unwrap();
        assert!(raises.is_empty(), "{raises:?}");
        let why = why.unwrap();
        assert!(
            why.contains("does not record which Cloudflare account `shop-production` (production)")
                && why.contains("--account production=sss"),
            "{why}"
        );
        // Knowing one environment's account does not vouch for the other's.
        let one = Accounts::new(recorded(&[("production", "ppp")]), &[]).unwrap();
        let (_, raises, why) = sweep_both(&one, true).unwrap();
        assert!(raises.is_empty(), "{raises:?}");
        assert!(why.unwrap().contains("`shop-staging` (staging)"));
    }

    /// #5575: each environment is swept on its own account, recorded or given, so one run can
    /// raise a multi-account project's floor.
    #[test]
    fn a_run_sweeps_each_environment_on_its_own_account() {
        let both = recorded(&[("production", "ppp"), ("staging", "sss")]);
        let given = ["production=ppp".to_string(), "staging=sss".to_string()];
        for accounts in [
            Accounts::new(both, &[]).unwrap(),
            Accounts::new(BTreeMap::new(), &given).unwrap(),
        ] {
            for stale in [false, true] {
                let (keys, raises, why) = sweep_both(&accounts, stale).unwrap();
                assert_eq!(keys, ["ppp shop-production", "sss shop-staging"]);
                assert_eq!(raises, [("shop.Cart".to_string(), 1, 3)]);
                assert_eq!(why, None);
            }
        }
    }

    #[test]
    fn an_account_option_is_checked_against_the_ledger_and_its_own_form() {
        for bad in ["production", "=ppp", "production=", "production=a/../b"] {
            let err = Accounts::new(BTreeMap::new(), &[bad.to_string()]).unwrap_err();
            assert!(
                err.contains("expected `<environment>=<account id>`"),
                "{err}"
            );
        }
        let twice = ["production=a".to_string(), "production=b".to_string()];
        assert!(Accounts::new(BTreeMap::new(), &twice).is_err());
        let contradicts = Accounts::new(
            recorded(&[("production", "ppp")]),
            &["production=sss".to_string()],
        );
        let err = sweep_both(&contradicts.unwrap(), true).unwrap_err();
        assert!(err.contains("as last deployed to account ppp"), "{err}");
        // An environment the run does not sweep is a mistake, as it is for `--env`.
        let unknown = Accounts::new(BTreeMap::new(), &["prod=ppp".to_string()]);
        let err = sweep_both(&unknown.unwrap(), true).unwrap_err();
        assert!(
            err.contains("sweeps nothing in environment `prod`"),
            "{err}"
        );
    }
}
