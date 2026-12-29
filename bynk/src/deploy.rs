//! `bynk deploy` — provision persistent Cloudflare identity, then publish.
//!
//! The generated `wrangler.toml` is deliberately disposable. This module owns
//! the small, committed `bynk.deploy.lock` ledger and materialises its KV ids
//! into a freshly compiled worker immediately before Wrangler sees it.
//!
//! The command mints real Cloudflare resources and writes secrets, so it is
//! split by concern rather than kept as one file — following the layout
//! `bynk-emit/src/project.rs` established: this parent carries the shared
//! imports, the `mod` declarations, and the re-exports external callers see,
//! while each child opens with `use super::*;` and documents its own items.
//!
//! - `config.rs` — the generated `wrangler.toml` / build-output model. (The
//!   `[env.<name>]` block a non-default `--env` needs is `bynk-emit`'s
//!   `wrangler::environment`, which `apply.rs` calls.)
//! - `graph.rs` — the binding graph, the upload order it forces, and the
//!   deploy-time contract-skew check.
//! - `ledger.rs` — the committed `bynk.deploy.lock`: what this project has
//!   provisioned, the orphan diff against it, and `--prune`.
//! - `pins.rs` — a declared foreign caller's pin (`bynk.foreign.toml`) and the
//!   gate that refuses a build breaking it (I4, #1970).
//! - `provisioning.rs` — every call out to the `wrangler` CLI.
//! - `secrets.rs` — which secrets a run sets, and where each value comes from.
//! - `plan.rs` — the plan/apply flow that drives all of the above, in `plan/`'s five children:
//!   `run`, `model`, `keys`, `skew` and `messages`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;

use bynk_check::contract_compat::{Compatibility, ServiceShape, check_call};
use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::cloudflare::VectorizeOp;
use crate::cloudflare::{
    Account, CloudflareApi, CloudflareError, Exit, Failure, PushCall, Wrangler,
};
use crate::doctor::{self, Capability, Context, DoctorOptions};
#[cfg(test)]
use crate::probe::Provenance;
use crate::probe::{self, Toolbox};

const LOCK_FILE: &str = "bynk.deploy.lock";

/// #5049, #5052: the build identity and the sampling rate (parts per million) `bynk.deploy.lock`
/// records for `worker`'s last push in `environment`: what `bynk tail` compares its own build with.
/// Both are `None` when the ledger is absent or unreadable, has no record of the Worker, or
/// records none (a push by an older `bynk`). Reads the committed file only: no account, no credential.
pub(crate) fn recorded_build(
    project_root: &Path,
    environment: &str,
    worker: &str,
) -> (Option<String>, Option<u32>) {
    read_lock(&project_root.join(LOCK_FILE))
        .ok()
        .and_then(|lock| lock.recorded_built(environment, worker))
        .map_or((None, None), |built| (built.build, built.trace_sample))
}

/// #5700: the builds `bynk.deploy.lock` records for the Workers deployed to `environment`, by the
/// name a test target gives each; what `bynk test --deployed` expects answers from. An error says
/// why there is nothing to expect. Reads the committed file only: no account, no credential.
pub(crate) fn recorded_builds(
    project_root: &Path,
    environment: &str,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let lock = read_lock(&project_root.join(LOCK_FILE))?;
    lock.recorded_builds(environment)
        .ok_or_else(|| format!("`{LOCK_FILE}` records no deploy to `{environment}`"))
}
// P7.4 (#1305): every non-test use of the placeholder now goes through
// `bynk_emit::emitter::wrangler`'s own structural functions
// (`materialise_kv_namespace_ids`/`kv_bindings_needing_ids`) —
// this name survives only for `deploy/ledger.rs`'s own test fixtures, which
// build a minimal `wrangler.toml` containing it.
#[cfg(test)]
use bynk_emit::emitter::wrangler::KV_NAMESPACE_ID_PLACEHOLDER;

mod agent_move;
mod apply;
mod cancel_manifest;
mod commit;
mod config;
pub(crate) mod containers;
mod declared;
mod destinations;
mod edge_keyed;
mod edge_slots;
pub(crate) mod email;
mod facts;
mod first_deploy;
mod gates;
mod graph;
mod hyperdrive;
mod kind;
mod ledger;
mod linked;
mod move_apply;
mod move_run;
mod move_sets;
mod on_account;
mod pins;
mod plan;
mod provisioning;
mod revert;
mod source_keys;
mod split_accepts;
mod split_apply;
mod split_checks;
mod split_pins;
mod split_run;
pub(crate) use revert::Deployment;
mod secrets;
mod senders;
mod vectorize;
mod visible;

use agent_move::*;
use apply::*;
use config::*;
use containers::*;
use declared::*;
use gates::*;
use graph::*;
use kind::*;
use ledger::*;
use linked::*;
use pins::*;
use plan::*;
use provisioning::*;
use secrets::*;
use senders::*;
use vectorize::*;

// External facade: the paths `main.rs` and `dev.rs` already use must keep
// resolving exactly as they did before the split.
pub use ledger::{materialise_deploy_state, materialise_mtls_for_dev};
pub use plan::{DeployFormat, DeployOptions, run};
pub(crate) use plan::{FREE_PLAN_EVENT_LIMIT, conflicting_env_passthrough};
pub use revert::{ForgetSplitOptions, RevertOptions, forget_split, revert};
// State-migrations S4 (#2259): `bynk migrate sweep` names deployed Workers as
// `deploy` does, and mints its run's key as an edge key is minted.
pub(crate) use config::deployed_worker_name;
pub(crate) use config::{VectorizeDecl, project_resources};

/// The Cloudflare script name of each Worker directory: what a Service Binding to it
/// names (`name` in its `wrangler.toml`, else the directory).
pub(crate) fn script_names_of(workers_dir: &Path, workers: &[String]) -> Vec<String> {
    config::script_names(workers_dir, workers)
        .into_keys()
        .collect()
}
pub(crate) use secrets::mint_edge_key as mint_key;

/// State-migrations S4 (#2259): for each Worker directory in `workers`, the
/// environments `bynk.deploy.lock` at `project_root` records it as pushed in.
/// A missing ledger records none.
pub(crate) fn deployed_environments(
    project_root: &Path,
    workers: &[String],
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let lock = read_lock(&project_root.join(LOCK_FILE))?;
    Ok(workers
        .iter()
        .map(|w| (w.clone(), lock.deployed_environments(w)))
        .collect())
}

/// #5575: the Cloudflare account each Worker `bynk.deploy.lock` at `project_root` records was
/// last pushed to, by environment and Worker directory, where a push recorded one.
pub(crate) fn recorded_accounts(
    project_root: &Path,
) -> Result<BTreeMap<(String, String), String>, String> {
    Ok(read_lock(&project_root.join(LOCK_FILE))?.recorded_accounts())
}

/// I2 (#1971): for `bynk dev`, the names of the edge keys each built Worker
/// holds, and (I3) its foreign callers' secrets (a Worker with none is absent), read from the build's own
/// configurations as `bynk deploy` reads them. An edge between contexts whose
/// names no key can be derived from is an error, as it is at deploy.
pub(crate) fn local_edge_keys(
    workers_dir: &Path,
    workers: &[String],
    model: &bynk_emit::emit_model::WorkersBuild,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let resources = project_resources(workers_dir, workers, model)?;
    let edges = project_edges(&resources);
    for edge in &edges {
        edge.ends()?;
    }
    // I3 (#1971): and the secret of each foreign caller a Worker admits, so a
    // local foreign caller signing under the local key is admitted too.
    Ok(workers
        .iter()
        .map(|w| {
            let mut keys = edge_keys_of(w, &edges);
            keys.extend(
                resources[w]
                    .foreign_callers
                    .iter()
                    .map(|f| f.binding.clone()),
            );
            (w.clone(), keys)
        })
        .filter(|(_, keys)| !keys.is_empty())
        .collect())
}

/// #3386: for `bynk dev`, the env binding of each `SignedCookie` actor's signing key, by built
/// Worker (a Worker with none is absent), read from the build's own manifests as `bynk deploy`
/// reads them. `dev` gives every one a local key derived from its name, so no operator invents a weak one locally.
pub(crate) fn local_session_keys(
    workers_dir: &Path,
    workers: &[String],
    model: &bynk_emit::emit_model::WorkersBuild,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let resources = project_resources(workers_dir, workers, model)?;
    Ok(workers
        .iter()
        .map(|w| {
            let names = resources[w].session_keys.iter().map(|k| k.binding.clone());
            (w.clone(), names.collect::<Vec<_>>())
        })
        .filter(|(_, names)| !names.is_empty())
        .collect())
}

/// The session key `bynk dev` uses for one binding (see [`local_session_keys`]).
pub(crate) fn local_session_key(binding: &str) -> String {
    secrets::local_session_key(binding)
}

#[cfg(test)]
mod apply_tests;
// Unix: it runs each call through the real adapter with `sh -c`, and pins the OS's own text for a
// wrangler that cannot start.
#[cfg(all(test, unix))]
mod messages_tests;
#[cfg(test)]
mod move_e2e_tests;
#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod split_e2e_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use config::tests::project;
    use ledger::tests::{lock_with_deployed, with_kv, with_kv_instance, with_queue};
    use plan::tests::plan_of;
    use secrets::tests::source;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// The guide's worked example: `commerce-orders` binds to
    /// `commerce-payment`, which is the one with the KV namespace.
    fn chain() -> BTreeMap<String, Resources> {
        project(vec![
            (
                "commerce-orders",
                Resources::default().binds(&["commerce-payment"]),
            ),
            ("commerce-payment", Resources::default().needs_kv()),
        ])
    }

    /// The goldens live beside the integration ones (`tests/golden/`) and bless
    /// identically — `BYNK_BLESS=1 cargo test -p bynk`. They are driven from
    /// here rather than from `tests/` because `derive_plan` reads the ledger and
    /// the binding graph, which are this module's private types: goldening the
    /// output must not force them into the crate's public API.
    fn bless_or_assert(name: &str, actual: &str) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(name);
        if std::env::var_os("BYNK_BLESS").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, actual).unwrap();
            return;
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!(
                "missing golden {}; regenerate with BYNK_BLESS=1 cargo test -p bynk",
                path.display()
            )
        });
        assert_eq!(
            actual, expected,
            "golden {name} drifted; re-bless with BYNK_BLESS=1 cargo test -p bynk"
        );
    }

    /// #601/#600: the plan is what `--dry-run` shows and the deploy guide
    /// quotes, so it is pinned exactly — the `order` line (slice 2's
    /// load-bearing claim), the queue and Durable Object lines (slice 1's, the
    /// latter reshaped by #1796), and the
    /// JSON shape, which is a documented machine-readable surface.
    #[test]
    fn golden_deploy_plan() {
        let chain_order = names(&["commerce-payment", "commerce-orders"]);

        let mut out = String::new();

        // Slice 0's shape: one context, nothing recorded. No `order` line —
        // there is no ordering claim to make about a single worker.
        out.push_str("# one context, first deploy\n");
        out.push_str(&plan_report(
            &plan_of(
                &names(&["api"]),
                &project(vec![("api", Resources::default().needs_kv())]),
                &DeployLock::default(),
            ),
            DeployFormat::Short,
        ));

        // The guide's worked example: payment first, because orders binds to it.
        out.push_str("\n# several contexts, first deploy\n");
        out.push_str(&plan_report(
            &plan_of(&chain_order, &chain(), &DeployLock::default()),
            DeployFormat::Short,
        ));

        // I3 (#1971): a context admitting two foreign callers lists each
        // one's secret as managed, beside its edge keys.
        out.push_str("\n# I3: foreign callers' secrets\n");
        let mut foreign = chain();
        foreign
            .get_mut("commerce-payment")
            .expect("the chain's callee")
            .foreign_callers = vec![
            ForeignCaller {
                actor: "Ledger".into(),
                binding: "LEDGER_CALL_KEY".into(),
                worker: Some("ledger-svc".into()),
                queue: false,
            },
            ForeignCaller {
                actor: "Legacy".into(),
                binding: "LEGACY_CALL_KEY".into(),
                worker: None,
                queue: false,
            },
        ];
        out.push_str(&plan_report(
            &plan_of(&chain_order, &foreign, &DeployLock::default()),
            DeployFormat::Short,
        ));

        // A re-run re-pushes rather than skipping, so the word is `redeploy`
        // and the namespace is reused. The ledger records the KV *before* the
        // push (ADR 0180), so a deployed context always has its namespace
        // recorded too — depict that state, not an unreachable one.
        out.push_str("\n# several contexts, already live — a re-run re-pushes\n");
        out.push_str(&plan_report(
            &plan_of(
                &chain_order,
                &chain(),
                &with_kv(
                    lock_with_deployed(&["commerce-payment", "commerce-orders"]),
                    "commerce-payment",
                ),
            ),
            DeployFormat::Short,
        ));

        // Slice 1's kinds. The Durable Object line is advisory in both states, so it
        // reads the same before and after — that sameness is the point, and the
        // golden is where it is visible.
        out.push_str("\n# slice 1: an agent and a queue, first deploy\n");
        out.push_str(&plan_report(
            &plan_of(
                &names(&["jobs"]),
                &project(vec![(
                    "jobs",
                    Resources::default()
                        .needs_kv()
                        .consumes(&["job-intake"])
                        .exports(&["JobLedger"]),
                )]),
                &DeployLock::default(),
            ),
            DeployFormat::Short,
        ));

        out.push_str("\n# slice 1: the same context, already provisioned\n");
        out.push_str(&plan_report(
            &plan_of(
                &names(&["jobs"]),
                &project(vec![(
                    "jobs",
                    Resources::default()
                        .needs_kv()
                        .consumes(&["job-intake"])
                        .exports(&["JobLedger"]),
                )]),
                &with_queue(with_kv(lock_with_deployed(&["jobs"]), "jobs"), "job-intake"),
            ),
            DeployFormat::Short,
        ));

        // Slice 3. The origin mark is the load-bearing part: `declared` is the
        // compiler's word, `supplied` is the user's, and a reader must not take
        // the absence of a `declared` line for "this context needs no secret".
        out.push_str("\n# slice 3: a declared auth secret, and one the user supplied\n");
        out.push_str(&plan_report(
            &derive_plan(
                &names(&["api"]),
                &project(vec![(
                    "api",
                    Resources::default().declares(&["AUTH_JWT_SECRET"]),
                )]),
                &DeployLock::default(),
                &source(&[("STRIPE_KEY", "sk_live_x")], &[]),
                false,
                "default",
            ),
            DeployFormat::Short,
        ));

        // `--force`: the action is `overwrite` rather than `set`. Presence is
        // absent from the plan by design — it is a live question, and the plan
        // is derived before auth so `--dry-run` stays offline.
        out.push_str("\n# slice 3: --force overwrites rather than setting if absent\n");
        out.push_str(&plan_report(
            &derive_plan(
                &names(&["api"]),
                &project(vec![(
                    "api",
                    Resources::default().declares(&["AUTH_JWT_SECRET"]),
                )]),
                &lock_with_deployed(&["api"]),
                &source(&[], &["PROBE_TOKEN"]),
                true,
                "default",
            ),
            DeployFormat::Short,
        ));

        // A supplied name goes to *every* context in the run: nothing says which
        // contexts read a `bynk.Secrets` name. The plan lists it per context so
        // that spread is visible rather than implied.
        out.push_str("\n# slice 3: a supplied secret reaches every context\n");
        out.push_str(&plan_report(
            &derive_plan(
                &chain_order,
                &chain(),
                &DeployLock::default(),
                &source(&[("SHARED_KEY", "v")], &[]),
                false,
                "default",
            ),
            DeployFormat::Short,
        ));

        // The three classes side by side — the increment's whole surface. A
        // reader must be able to tell the compiler's *required* knowledge
        // (`declared`) from its *advisory* knowledge (`read`) from the user's
        // word (`supplied`), because they fail differently.
        out.push_str("\n# all three classes: declared (required), read (advisory), supplied\n");
        out.push_str(&plan_report(
            &derive_plan(
                &names(&["api"]),
                &project(vec![(
                    "api",
                    Resources::default()
                        .declares(&["AUTH_JWT_SECRET"])
                        .reads(&["STRIPE_KEY"]),
                )]),
                &DeployLock::default(),
                &source(&[], &["PROBE_TOKEN"]),
                false,
                "default",
            ),
            DeployFormat::Short,
        ));

        out.push_str("\n# --format json\n");
        out.push_str(&plan_report(
            &plan_of(&chain_order, &chain(), &DeployLock::default()),
            DeployFormat::Json,
        ));

        // A computed name: the list is not a census, and the JSON is where a CI
        // job learns that rather than trusting a short list.
        out.push_str("\n# --format json, a context that computes a secret name\n");
        out.push_str(&plan_report(
            &derive_plan(
                &names(&["api"]),
                &project(vec![(
                    "api",
                    Resources::default()
                        .reads(&["WELL_KNOWN"])
                        .reads_incompletely(),
                )]),
                &DeployLock::default(),
                &SecretSource::default(),
                false,
                "default",
            ),
            DeployFormat::Json,
        ));

        // The JSON shape of slice 3's kinds — the surface a CI job reads to
        // learn which names it must supply, and which the compiler already knows.
        out.push_str("\n# --format json, with declared and supplied secrets\n");
        out.push_str(&plan_report(
            &derive_plan(
                &names(&["api"]),
                &project(vec![(
                    "api",
                    Resources::default().declares(&["AUTH_JWT_SECRET", "WH_SECRET"]),
                )]),
                &DeployLock::default(),
                &source(&[("STRIPE_KEY", "sk_live_x")], &["PROBE_TOKEN"]),
                false,
                "default",
            ),
            DeployFormat::Json,
        ));

        // The JSON shape of slice 1's kinds — the surface a CI job reads to
        // learn that the Durable Object namespaces are not ours to claim.
        out.push_str("\n# --format json, with a queue and a durable object\n");
        out.push_str(&plan_report(
            &plan_of(
                &names(&["jobs"]),
                &project(vec![(
                    "jobs",
                    Resources::default()
                        .consumes(&["job-intake"])
                        .exports(&["JobLedger"]),
                )]),
                &DeployLock::default(),
            ),
            DeployFormat::Json,
        ));

        // S4b (#1967): derived KV instances. Each is its own namespace, titled
        // `<worker>-<capability>`; the bare `KV` keeps its line as it was.
        let cart = || {
            project(vec![(
                "shop-cart",
                Resources::default()
                    .needs_kv()
                    .kv_instances(&["KV_PRICE_CACHE", "KV_SESSIONS"]),
            )])
        };
        out.push_str("\n# S4b: the bare namespace and two derived instances, first deploy\n");
        out.push_str(&plan_report(
            &plan_of(&names(&["shop-cart"]), &cart(), &DeployLock::default()),
            DeployFormat::Short,
        ));

        // A renamed capability (`Carts` → `PriceCache`) is a new binding: a
        // create beside the reuse, and the old instance an orphan, never
        // pruned without `--prune`'s confirmation. Under `--env staging` every
        // title is qualified, the bare one's too (#2037); the recorded ids are
        // reused, whatever their namespaces were titled when made.
        out.push_str("\n# S4b: an instance renamed, under --env staging\n");
        let mut staged = DeployLock::default();
        staged.record_deployed("staging", "shop-cart", Some(Default::default()));
        staged.record::<Kv>("staging", "shop-cart", "KV", KvNamespace::of("bare-id"));
        staged.record::<Kv>(
            "staging",
            "shop-cart",
            "KV_SESSIONS",
            KvNamespace::of("sessions-id"),
        );
        staged.record::<Kv>(
            "staging",
            "shop-cart",
            "KV_CARTS",
            KvNamespace::of("carts-id"),
        );
        let cart_order = names(&["shop-cart"]);
        let cart_resources = cart();
        let renamed = derive_plan(
            &cart_order,
            &cart_resources,
            &staged,
            &SecretSource::default(),
            false,
            "staging",
        );
        out.push_str(&plan_report(&renamed, DeployFormat::Short));

        out.push_str("\n# --format json, the same rename\n");
        out.push_str(&plan_report(&renamed, DeployFormat::Json));

        // #2028: under `--env staging` every Worker, binding target and queue
        // is named as the push creates it, `-staging`, and so is the bare
        // `KV`'s namespace title (#2037).
        out.push_str("\n# --env staging: several contexts and a queue, first deploy\n");
        let staging_resources = project(vec![
            (
                "commerce-orders",
                Resources::default()
                    .binds(&["commerce-payment"])
                    .consumes(&["job-intake"]),
            ),
            ("commerce-payment", Resources::default().needs_kv()),
        ]);
        let staging = derive_plan(
            &chain_order,
            &staging_resources,
            &DeployLock::default(),
            &SecretSource::default(),
            false,
            "staging",
        );
        out.push_str(&plan_report(&staging, DeployFormat::Short));
        out.push_str("\n# --format json, the same plan under --env staging\n");
        out.push_str(&plan_report(&staging, DeployFormat::Json));

        // #3898 (3c): a two-context project whose `shop-ledger` subscribes to `shop-order`'s
        // event: its event queue and event dead-letter queue are event delivery's lines, made in
        // `default` under their own names and in `staging` with the hash kept and the slug cut
        // to fit. The publisher sends nothing to them before slice 4.
        let ev = bynk_project::environment::event_queue_name("default", "shop.ledger", "OnPlaced")
            .expect("fits");
        let dl = bynk_project::environment::event_dead_letter_queue_name(
            "default",
            "shop.ledger",
            "OnPlaced",
        )
        .expect("fits");
        let subscribed = project(vec![
            (
                "shop-ledger",
                Resources::default().event_queues(&[&dl, &ev]),
            ),
            ("shop-order", Resources::default()),
        ]);
        let subscribed_order = names(&["shop-ledger", "shop-order"]);
        for environment in ["default", "staging"] {
            out.push_str(&format!(
                "\n# #3898: a subscriber's event queues, first deploy, --env {environment}\n"
            ));
            let plan = derive_plan(
                &subscribed_order,
                &subscribed,
                &DeployLock::default(),
                &SecretSource::default(),
                false,
                environment,
            );
            out.push_str(&plan_report(&plan, DeployFormat::Short));
            out.push_str(&format!(
                "\n# --format json, the same plan under --env {environment}\n"
            ));
            out.push_str(&plan_report(&plan, DeployFormat::Json));
        }

        // #2037: the bare `KV`'s title, first deploy, default and staging. An
        // account holds one namespace per title, so staging's is qualified
        // and the default's is the title it has always had.
        let bare = project(vec![("api", Resources::default().needs_kv())]);
        let bare_order = names(&["api"]);
        for environment in ["default", "staging"] {
            out.push_str(&format!(
                "\n# #2037: the bare namespace, first deploy, --env {environment}\n"
            ));
            out.push_str(&plan_report(
                &derive_plan(
                    &bare_order,
                    &bare,
                    &DeployLock::default(),
                    &SecretSource::default(),
                    false,
                    environment,
                ),
                DeployFormat::Short,
            ));
        }

        out.push_str("\n# S4b: a removed context's bare namespace and instance, both orphans\n");
        out.push_str(&plan_report(
            &plan_of(
                &names(&["api"]),
                &project(vec![("api", Resources::default())]),
                &with_kv_instance(
                    with_kv(DeployLock::default(), "gone"),
                    "gone",
                    "KV_SESSIONS",
                ),
            ),
            DeployFormat::Short,
        ));

        // Interop I5 (#1972): Service Bindings to Workers outside the
        // project, bound and never provisioned or ordered against.
        out.push_str("\n# interop I5: a foreign Worker beside a project context\n");
        let foreign = project(vec![
            (
                "shop-checkout",
                Resources::default()
                    .binds(&["shop-payment"])
                    .foreign(&[("SERVICE_BILLING", "legacy-billing")]),
            ),
            ("shop-payment", Resources::default()),
        ]);
        let order = names(&["shop-payment", "shop-checkout"]);
        out.push_str(&plan_report(
            &plan_of(&order, &foreign, &DeployLock::default()),
            DeployFormat::Short,
        ));

        bless_or_assert("deploy-plan.txt", &out);
    }

    /// #601 D4: a failure stops the run and names what did not land. The count
    /// and the list must agree, and the context that just failed — already
    /// reported on its own line — must not be listed again here.
    #[test]
    fn golden_deploy_stopped() {
        let mut out = String::new();
        out.push_str("# the last context failed: nothing was left to withhold\n");
        out.push_str(&stopped_report("default", &[]));
        out.push_str("# one context was left\n");
        out.push_str(&stopped_report("default", &names(&["commerce-orders"])));
        out.push_str("# several were left\n");
        out.push_str(&stopped_report(
            "default",
            &names(&["commerce-orders", "commerce-shipping"]),
        ));
        // #2038: under `--env staging` each context is named as the plan's
        // `order` line names it, `-staging`.
        out.push_str("# --env staging: one context was left\n");
        out.push_str(&stopped_report("staging", &names(&["commerce-orders"])));
        out.push_str("# --env staging: several were left\n");
        out.push_str(&stopped_report(
            "staging",
            &names(&["commerce-orders", "commerce-shipping"]),
        ));
        bless_or_assert("deploy-stopped.txt", &out);
    }

    /// D4 / #2038: `--context` refuses a Worker whose binding target has never
    /// been deployed, naming both by their deployed name in the environment.
    #[test]
    fn golden_deploy_context_refusal() {
        let mut out = String::new();
        out.push_str("# one target never deployed\n");
        out.push_str(&absent_dependencies_refusal(
            "default",
            "commerce-orders",
            &names(&["commerce-payment"]),
        ));
        out.push_str("# two targets never deployed\n");
        out.push_str(&absent_dependencies_refusal(
            "default",
            "commerce-orders",
            &names(&["commerce-payment", "commerce-shipping"]),
        ));
        out.push_str("# --env staging: one target never deployed\n");
        out.push_str(&absent_dependencies_refusal(
            "staging",
            "commerce-orders",
            &names(&["commerce-payment"]),
        ));
        out.push_str("# --env staging: two targets never deployed\n");
        out.push_str(&absent_dependencies_refusal(
            "staging",
            "commerce-orders",
            &names(&["commerce-payment", "commerce-shipping"]),
        ));
        bless_or_assert("deploy-context-refusal.txt", &out);
    }

    /// #2077: `--context` refuses a callee whose new build no longer provides
    /// what its live callers were compiled against, naming each caller, the
    /// contract and both hashes; and warns of a caller it cannot check.
    #[test]
    fn golden_deploy_callee_contract_skew() {
        fn skew(caller: &str, service: &str, expected: &str, provided: &str) -> CalleeSkew {
            CalleeSkew {
                caller: caller.into(),
                dependency: "shop.payment".into(),
                service: service.into(),
                expected: expected.into(),
                provided: provided.into(),
                compat: None,
            }
        }
        let one = [skew(
            "shop-orders",
            "authorise",
            "febd15c2757b72e1",
            "da0d725f3a004040",
        )];
        let several = [
            skew(
                "shop-orders",
                "authorise",
                "febd15c2757b72e1",
                "da0d725f3a004040",
            ),
            skew("shop-refunds", "refund", "317bdd3de84d2176", "<absent>"),
        ];
        let mut out = String::new();
        out.push_str("# one live caller on the old hash\n");
        out.push_str(&callee_contract_skew_refusal(
            "default",
            "shop-payment",
            &one,
        ));
        out.push_str("# two live callers, one service removed\n");
        out.push_str(&callee_contract_skew_refusal(
            "default",
            "shop-payment",
            &several,
        ));
        out.push_str("# --env staging: one live caller on the old hash\n");
        out.push_str(&callee_contract_skew_refusal(
            "staging",
            "shop-payment",
            &one,
        ));
        let orphaned = [skew(
            "shop-legacy",
            "authorise",
            "febd15c2757b72e1",
            "da0d725f3a004040",
        )];
        out.push_str("# a live caller of a context removed from the project\n");
        out.push_str(&orphaned_caller_skew_refusal(
            "default",
            "shop-payment",
            &orphaned,
            ("npx", &|c: &str| c.to_string()),
        ));
        out.push_str("# --env staging: a live caller of a context removed from the project\n");
        out.push_str(&orphaned_caller_skew_refusal(
            "staging",
            "shop-payment",
            &orphaned,
            ("npx", &|c: &str| c.to_string()),
        ));
        out.push_str("# a live caller recorded before expectations were\n");
        out.push_str(&unrecorded_caller_warning(
            "default",
            "shop-payment",
            "shop-orders",
        ));
        out.push_str("# --env staging: a live caller recorded before expectations were\n");
        out.push_str(&unrecorded_caller_warning(
            "staging",
            "shop-payment",
            "shop-orders",
        ));
        bless_or_assert("deploy-callee-contract-skew.txt", &out);
    }

    /// #2047: every other deploy message that names a Worker or suggests a
    /// command, under the default environment and `--env staging`. A Worker
    /// is named by its deployed name, and a suggested `bynk deploy` repeats
    /// the run's `--env`.
    #[test]
    fn golden_deploy_env_messages() {
        let edge = Edge {
            caller: "commerce-orders".into(),
            callee: "commerce-payment".into(),
            caller_contexts: Vec::new(),
            callee_contexts: Vec::new(),
        };
        let skews = vec![ContractSkew {
            dependency: "commerce.payment".into(),
            service: "authorise".into(),
            expected: "aaaa".into(),
            live: "bbbb".into(),
            compat: None,
        }];
        let caller = ForeignCaller {
            actor: "Ledger".into(),
            binding: "LEDGER_CALL_KEY".into(),
            worker: Some("ledger-svc".into()),
            queue: false,
        };
        let rotating: BTreeMap<Edge, EdgeKey> = [(
            edge.clone(),
            EdgeKey::Set {
                value: "minted-value".into(),
                rotating: true,
                callee: Vec::new(),
            },
        )]
        .into_iter()
        .collect();
        let mut out = String::new();
        for environment in ["default", "staging"] {
            let section = |out: &mut String, title: &str| {
                out.push_str(&format!("# {title}, environment {environment}\n"));
            };
            section(&mut out, "contract skew refusal");
            out.push_str(&contract_skew_refusal(
                environment,
                "commerce-orders",
                &skews,
            ));
            section(&mut out, "edge key presence unknown");
            out.push_str(&unknown_edge_key_notice(
                environment,
                "commerce-payment",
                "BYNK_CALL_FROM_COMMERCE__ORDERS",
                &edge,
            ));
            section(&mut out, "edge needs a key a --context run cannot copy");
            out.push_str(
                &decide_edge_key(
                    &edge,
                    Presence::Present,
                    Presence::Absent,
                    false,
                    false,
                    &mut || panic!("a refused edge mints nothing"),
                    &Rotation {
                        callee_slots: &[],
                        mode: crate::deploy::edge_slots::Mode::Grace,
                        now: 0,
                        environment,
                    },
                )
                .expect_err("refused"),
            );
            out.push('\n');
            section(&mut out, "interrupted rotation");
            out.push_str(
                &interrupted_rotation_hint(environment, &rotating, &names(&["commerce-payment"]))
                    .expect("a rotation was interrupted"),
            );
            section(&mut out, "progress");
            out.push_str(&deploying_notice(environment, "commerce-orders", 2, 2));
            section(&mut out, "deployed but not recorded");
            out.push_str(&unrecorded_deploy_failure(
                environment,
                "commerce-orders",
                "bynk.deploy.lock",
                "permission denied",
            ));
            section(&mut out, "foreign caller's secret may be set");
            out.push_str(&foreign_binding_maybe_set_notice(
                environment,
                "commerce-orders",
                &caller,
            ));
            section(&mut out, "foreign caller's binding refused");
            out.push_str(&foreign_binding_refusal(
                environment,
                "commerce-orders",
                &caller,
                "the supplied value is empty — every call from it would be refused",
            ));
            section(&mut out, "foreign caller hand-off");
            out.push_str(&foreign_hand_off(
                environment,
                "commerce-orders",
                &caller,
                "abc123",
                "npx",
            ));
            section(&mut out, "unseen secret reads");
            out.push_str(&unseen_reads_notice(environment, "commerce-orders"));
            section(&mut out, "secret already set");
            out.push_str(&kept_binding_notice(
                environment,
                "commerce-orders",
                "API_KEY",
            ));
            section(&mut out, "optional read unsupplied");
            out.push_str(&unsupplied_read_notice(
                environment,
                "commerce-orders",
                "API_KEY",
            ));
            section(&mut out, "secret presence unknown");
            out.push_str(&unknown_presence_notice(
                environment,
                "commerce-orders",
                "AUTH_SECRET",
            ));
            section(&mut out, "secret put failed");
            out.push_str(&binding_put_failure(
                environment,
                "commerce-orders",
                "API_KEY",
                "exit 1",
            ));
            out.push('\n');
            section(&mut out, "declared secret missing");
            out.push_str(&missing_binding_message(
                environment,
                "AUTH_SECRET",
                Origin::Declared,
                "commerce-orders",
            ));
            out.push('\n');
        }
        // Platform-independent by construction: the failed-push message needs
        // a Unix `ExitStatus`, so it is pinned by
        // `a_failed_push_names_the_deployed_worker` in provisioning.rs instead.
        bless_or_assert("deploy-env-messages.txt", &out);
    }

    #[test]
    fn the_stop_report_counts_only_what_is_left_and_agrees_with_its_list() {
        // The regression: the slice reported `order[i..]`, which included the
        // context that had just failed — so a 3-context run failing at the 2nd
        // said "1 more context was not deployed: b, c", naming two.
        for environment in ["default", "staging"] {
            assert_eq!(
                stopped_report(environment, &[]),
                "",
                "the failure itself is already reported"
            );
        }
        for (environment, n) in ["default", "staging"]
            .into_iter()
            .flat_map(|environment| (1..5usize).map(move |n| (environment, n)))
        {
            let rest = names(&["c0", "c1", "c2", "c3"][..n]);
            let report = stopped_report(environment, &rest);
            let listed = report
                .split(" not deployed: ")
                .nth(1)
                .and_then(|tail| tail.split(". Re-run").next())
                .expect("the list sits between the count and the remedy");
            assert_eq!(
                listed.split(", ").count(),
                n,
                "the list names every withheld context: {report}"
            );
            let count = if n == 1 {
                "1 more context was".to_string()
            } else {
                format!("{n} further contexts were")
            };
            assert!(
                report.contains(&count),
                "the count states the number it lists: {report}"
            );
        }
    }
}
