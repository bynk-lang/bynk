//! Back-half paydown 1D.2 (#4001): the apply, and the one place it writes the ledger.
//!
//! A kind never writes `bynk.deploy.lock`. Its provisioning and pruning read the ledger through a
//! [`StepCx`] and return what they would record or forget as [`Commit`]s, and [`LedgerWriter`]
//! writes each, in order, before the kind is asked for anything else: so a record still lands
//! before the next account call and before the push (ADR 0180). A failed step returns no commit,
//! so its changes are never written. The post-push record goes through the same writer, and so
//! `write_lock` has one caller in the deploy.
//!
//! What one write covers is what it covered before 1D.2 (the table in #4001's "What exists
//! today"): one per created or changed instance of KV, R2, D1, Hyperdrive and Vectorize (an index
//! before its metadata indexes); one per Worker for the rate limiters and each linked kind, only
//! when something changed, and for container images whenever the Worker has a container; one per
//! queue, after every queue is made, only when it changed the ledger; one per deleted orphan; and
//! one per pushed Worker.
//!
//! **What is applied is the plan (1D.2b).** `derive_plan` decides each Worker's typed steps from
//! its declarations and the ledger, beside the lines it prints, and holds them in its
//! [`ContextPlan`]. [`apply_worker`] executes them in [`for_each_apply_phase`]'s fixed order, one
//! [`ResourceKind::apply`] per step, each step's commits written before the next step. A step is
//! what one write covers today, so the timing cannot move: a Vectorize index is two steps, its
//! record written between them. The account check, which rewrites only the printed lines, never
//! reaches a step. Where the apply still asks the account on top of a step's decision, the kind
//! names the guard ([`ResourceKind::GUARDS`]).

use super::edge_slots::{apply_edge_deletes, record_edge_slots};
use super::*;
use bynk_driver::{colour, emsg};

/// The ledger and where it lives: the one place the deploy writes it (1D.2a, #4001).
pub(crate) struct LedgerWriter<'l> {
    lock: &'l mut DeployLock,
    path: &'l Path,
}

impl<'l> LedgerWriter<'l> {
    pub(crate) fn new(lock: &'l mut DeployLock, path: &'l Path) -> Self {
        LedgerWriter { lock, path }
    }

    /// The ledger as it stands.
    pub(crate) fn lock(&self) -> &DeployLock {
        self.lock
    }

    /// Where it is written.
    pub(crate) fn path(&self) -> &Path {
        self.path
    }

    /// Make `commit`'s changes in `environment`, in order, and write the ledger once if any of
    /// them asks it to be. A failed write is `commit`'s failure, " in {path}: {error}".
    pub(crate) fn commit<C: LedgerChange>(
        &mut self,
        environment: &str,
        commit: Commit<C>,
    ) -> Result<(), DeployFailure> {
        let mut write = false;
        for change in commit.changes {
            write |= change.apply(self.lock, environment);
        }
        if !write {
            return Ok(());
        }
        self.write().map_err(|e| {
            DeployFailure::driver(format!(
                "{} in {}: {e}",
                commit.failure,
                self.path.display()
            ))
        })
    }

    /// Change the ledger with `change`, then write it, whatever `change` did.
    pub(crate) fn change(&mut self, change: impl FnOnce(&mut DeployLock)) -> Result<(), String> {
        change(self.lock);
        self.write()
    }

    fn write(&mut self) -> Result<(), String> {
        write_lock(self.path, self.lock)
    }
}

/// Where a kind is provisioned: one Worker of one environment, in the whole project, through
/// the run's tools.
#[derive(Clone, Copy)]
pub(crate) struct Site<'a> {
    pub(crate) tools: Tools<'a>,
    pub(crate) environment: &'a str,
    pub(crate) worker: &'a str,
    pub(crate) project: &'a BTreeMap<String, Resources>,
}

impl<'a> Site<'a> {
    /// What a kind reads at this site, with the ledger as `lock` holds it now.
    pub(crate) fn cx<'c, 'l, K: ResourceKind>(
        &self,
        lock: &'c DeployLock,
        live: K::Live<'l>,
    ) -> StepCx<'c, 'l, K>
    where
        'a: 'c,
    {
        StepCx {
            environment: self.environment,
            worker: self.worker,
            project: self.project,
            lock,
            live,
            tools: self.tools,
        }
    }
}

/// Apply each of `steps` of `K` at `site`, in order, writing each step's commits before the next
/// step is applied (ADR 0180: an interrupted run never makes a second). A step that failed
/// before changing the account returns no commit; one stopped part-way returns what it did, which
/// is written before its failure is returned (#3999). If that write fails too, both are reported,
/// the stopping failure first, so neither is lost. What the push binds, by binding.
pub(crate) fn apply_kind<K: ResourceKind>(
    site: Site<'_>,
    steps: &[K::Step<'_>],
    writer: &mut LedgerWriter<'_>,
    lives: Lives<'_>,
) -> Result<BTreeMap<String, K::Bound>, DeployFailure> {
    let live = K::live_in(lives);
    let mut bound = BTreeMap::new();
    for step in steps {
        let applied = K::apply(&site.cx::<K>(writer.lock(), live), step)?;
        for commit in applied.commits {
            if let Err(written) = writer.commit(site.environment, commit) {
                return Err(match applied.stopped {
                    Some(stopped) => both_failures(stopped, written),
                    None => written,
                });
            }
        }
        // Said once the step's work is on the account and recorded (#4602).
        for note in &applied.notes {
            note.print();
        }
        if let Some(failure) = applied.stopped {
            return Err(failure);
        }
        bound.extend(applied.bound);
    }
    Ok(bound)
}

/// A stopped step whose record could not be written either (#4612 review): the failure that
/// stopped it, then the write's, with the stopping failure's exit code.
fn both_failures(stopped: DeployFailure, written: DeployFailure) -> DeployFailure {
    DeployFailure {
        message: format!("{}; and then {}", stopped.message, written.message),
        code: stopped.code,
    }
}

/// `declared`'s steps of `K` at `site`, decided from the ledger as `writer` holds it, then
/// applied: what a test of one kind drives, where the deploy applies the plan's steps.
#[cfg(test)]
pub(crate) fn provision_kind<K: ResourceKind>(
    site: Site<'_>,
    declared: &Resources,
    writer: &mut LedgerWriter<'_>,
    lives: Lives<'_>,
) -> Result<BTreeMap<String, K::Bound>, DeployFailure> {
    let steps = K::steps(
        &PlanCx {
            ledger: LedgerView::of(writer.lock(), site.environment),
            worker: site.worker,
        },
        declared,
        K::live_in(lives),
    );
    apply_kind::<K>(site, &steps, writer, lives)
}

/// Delete `orphan` of `K` from the account in `environment`, and forget it, writing the ledger.
pub(crate) fn prune_one<K: ResourceKind>(
    tools: Tools<'_>,
    writer: &mut LedgerWriter<'_>,
    environment: &str,
    orphan: &K::Orphan,
    lives: Lives<'_>,
) -> Result<(), DeployFailure> {
    let project = BTreeMap::new();
    let site = Site {
        tools,
        environment,
        worker: K::orphan_worker(orphan),
        project: &project,
    };
    let commit = K::prune(&site.cx::<K>(writer.lock(), K::live_in(lives)), orphan)?;
    match commit {
        Some(commit) => writer.commit(environment, commit),
        None => Ok(()),
    }
}

/// Delete each kind's orphans `--prune` deletes, in the list's order, each forgotten and the
/// ledger written as it goes, so a prune interrupted half-way is resumed rather than repeated.
pub(crate) fn prune_kind_orphans(
    tools: Tools<'_>,
    writer: &mut LedgerWriter<'_>,
    environment: &str,
    orphans: &Orphans,
    lives: Lives<'_>,
) -> Result<(), DeployFailure> {
    struct Prune<'p, 'w, 'v> {
        tools: Tools<'p>,
        writer: &'p mut LedgerWriter<'w>,
        environment: &'p str,
        orphans: &'p Orphans,
        lives: Lives<'v>,
        result: Result<(), DeployFailure>,
    }
    impl KindVisitor for Prune<'_, '_, '_> {
        fn visit<K: ResourceKind>(&mut self) {
            for orphan in K::orphans_in(self.orphans)
                .iter()
                .filter(|o| K::prunable(o))
            {
                if self.result.is_err() {
                    return;
                }
                self.result = prune_one::<K>(
                    self.tools,
                    self.writer,
                    self.environment,
                    orphan,
                    self.lives,
                );
            }
        }
    }
    let mut prune = Prune {
        tools,
        writer,
        environment,
        orphans,
        lives,
        result: Ok(()),
    };
    for_each_kind(&mut prune);
    prune.result
}

/// A Worker whose push succeeded, as the ledger records it: its directory (for the contracts it
/// provides and expects), its group's members and script, and what it declared.
pub(crate) struct PushedWorker<'a> {
    pub(crate) worker: &'a str,
    pub(crate) dir: std::path::PathBuf,
    pub(crate) members: Vec<String>,
    pub(crate) script: String,
    pub(crate) declared: &'a Resources,
    /// #5049, #5052: how its Worker was built (its build identity, its sampling rate).
    pub(crate) built: facts::Built,
}

impl<'a> PushedWorker<'a> {
    /// This push with what its Worker was built as.
    pub(crate) fn built(mut self, built: facts::Built) -> Self {
        self.built = built;
        self
    }

    /// `worker`, built in `workers_dir`, in the project's `groups`.
    pub(crate) fn of(
        worker: &'a str,
        workers_dir: &Path,
        groups: &GroupNames,
        declared: &'a Resources,
    ) -> Self {
        PushedWorker {
            worker,
            dir: workers_dir.join(worker),
            members: groups.members(worker),
            script: groups.script(worker),
            declared,
            built: facts::Built::default(),
        }
    }
}

/// Record that `pushed` was pushed to `environment`, and write the ledger once: its contracts, its
/// class tombstones, each kind's change after a push (a dropped rate limiter's id is free again),
/// and then `moves` (the fresh agents the run accepted). The write's error, for the caller's
/// message.
pub(crate) fn record_pushed(
    writer: &mut LedgerWriter<'_>,
    environment: &str,
    pushed: &PushedWorker<'_>,
    moves: impl FnOnce(&mut DeployLock),
) -> Result<(), String> {
    writer.change(|lock| {
        record_pushed_contracts(
            lock,
            environment,
            (pushed.worker, &pushed.dir),
            (&pushed.members, &pushed.script),
        );
        lock.record_built(environment, pushed.worker, &pushed.built);
        record_pushed_tombstones(lock, environment, pushed.worker, pushed.declared);
        kinds_after_push(lock, environment, pushed.worker, pushed.declared);
        moves(lock);
    })
}

/// What `run` applies a plan with (1D.2c, #4001 Decision E): the plan and its upload order, the
/// options, the tools, the project and what the run decided before the confirmation.
pub(crate) struct PlanApply<'a> {
    pub(crate) plan: &'a Plan<'a>,
    pub(crate) order: &'a [String],
    pub(crate) opts: &'a DeployOptions,
    /// What every plain push passes to wrangler ([`super::commit::push_args`]).
    pub(crate) wrangler_args: &'a [String],
    /// #5718: the commit the run was built from, for the message of a split's upload.
    pub(crate) commit: Option<&'a str>,
    pub(crate) tools: Tools<'a>,
    pub(crate) workers_dir: &'a Path,
    pub(crate) resources: &'a BTreeMap<String, Resources>,
    pub(crate) groups: &'a GroupNames,
    pub(crate) moves: &'a [AgentMove],
    pub(crate) keys: &'a Keys,
    pub(crate) secret_source: &'a SecretSource,
    /// Whether this wrangler takes `--secrets-file` ([`secrets_file_supported`]).
    pub(crate) with_upload: bool,
    pub(crate) runner: &'static str,
    pub(crate) lives: Lives<'a>,
    /// #3565 (slice 4b): the run's move sets, when it moves agents: the apply walks their steps.
    pub(crate) placed: Option<&'a super::agent_move::Placed>,
    /// The account the moves read (D7), when the run moves agents.
    pub(crate) move_account: Option<&'a dyn super::move_apply::MoveAccount>,
    /// The account the moves push through, from several threads at once.
    pub(crate) move_api: Option<&'a crate::cloudflare::Account<'a>>,
}

/// Provision → wire → push, per context of the plan, in dependency order, each pushed Worker
/// recorded (moved from `run` unchanged). `Err` is the code the run exits with.
pub(crate) fn apply_plan(
    apply: &PlanApply<'_>,
    writer: &mut LedgerWriter<'_>,
) -> Result<(), ExitCode> {
    let PlanApply { order, placed, .. } = *apply;
    // Shared across the loop so two contexts wanting the same secret prompt
    // once. Dropped with the run — nothing here is ever written (ADR 0195 D1).
    let mut resolved_secrets = BTreeMap::new();
    if let Some(placed) = placed {
        return super::move_run::apply_placed(apply, writer, placed, &mut resolved_secrets);
    }
    for i in 0..order.len() {
        apply_one(apply, writer, i, &mut resolved_secrets)?;
    }
    Ok(())
}

/// [`apply_plan`]'s step for the `i`th Worker of the order: provision → wire → push, then record
/// it. `Err` is the code the run exits with.
pub(crate) fn apply_one(
    apply: &PlanApply<'_>,
    writer: &mut LedgerWriter<'_>,
    i: usize,
    resolved_secrets: &mut BTreeMap<String, String>,
) -> Result<(), ExitCode> {
    let PlanApply {
        plan,
        order,
        opts,
        tools,
        workers_dir,
        resources,
        groups,
        moves,
        keys,
        secret_source,
        with_upload,
        runner,
        lives,
        ..
    } = *apply;
    let env = opts.environment.as_str();
    let (worker, context) = (&order[i], &plan.contexts[i]);
    if order.len() > 1 {
        eprint!(
            "{}",
            deploying_notice(&opts.environment, worker, i + 1, order.len())
        );
    }
    // 1D.2b (#4001): each context's plan is what is applied, for the Worker the run records.
    debug_assert_eq!(
        context.steps().worker.map(|(w, _)| w),
        Some(worker.as_str()),
        "a plan's contexts follow its order"
    );
    // Once, before the push: the identity of the sources and the rate the plan's build used.
    let built = facts::Built::of(
        tools.project_root,
        &workers_dir.join(worker),
        plan.trace_sample_ppm(),
    );
    let run = &mut RunCx {
        tools,
        workers_dir,
        project: resources,
        writer,
        secrets: &mut Secrets {
            source: secret_source,
            force: opts.force,
            edge_keys: &keys.edge_keys,
            expired: &keys.expired,
            cleaned: &keys.cleaned,
            foreign_keys: &keys.foreign_keys,
            foreign_secrets: &keys.foreign_secrets,
            listed: &keys.listed,
            resolved: resolved_secrets,
            with_upload,
        },
        wrangler_args: apply.wrangler_args,
        environment: &opts.environment,
        lives,
        built: &built,
    };
    match apply_worker(run, context) {
        Ok(Pushed::Ok) => {
            // P3 (#2342): e.g. a rate limiter's id the source dropped is free again.
            let pushed = PushedWorker::of(worker, workers_dir, groups, &resources[worker])
                .built(built.clone());
            let recorded = record_pushed(writer, &opts.environment, &pushed, |lock| {
                record_fresh_moves(lock, opts, worker, moves);
                // #4526: what its rotations left retiring, and what was cleaned up.
                record_edge_slots(
                    lock,
                    &opts.environment,
                    worker,
                    (&keys.edge_keys, &keys.cleaned.borrow()),
                );
            });
            // I3 (#1971): the secrets just minted for this context's
            // foreign callers, handed to their operators.
            for caller in &resources[worker].foreign_callers {
                if let Some(ForeignKey::Set {
                    value,
                    minted: true,
                }) = keys
                    .foreign_keys
                    .get(&(worker.clone(), caller.binding.clone()))
                {
                    colour::eprint(&foreign_hand_off(env, worker, caller, value, runner));
                }
            }
            if let Err(e) = recorded {
                colour::eprint(&unrecorded_deploy_failure(
                    &opts.environment,
                    worker,
                    &writer.path().display().to_string(),
                    &e,
                ));
                return Err(ExitCode::FAILURE);
            }
        }
        // A shared Ctrl-C. Stop, but report nothing and exit cleanly: the
        // user asked for this, and the terminal signalled us too. `worker`
        // is deliberately *not* recorded as deployed — the push was cut
        // short, so whether it landed is unknown, and the ledger only ever
        // claims what it watched succeed.
        Ok(Pushed::Interrupted) => return Err(ExitCode::SUCCESS),
        Err(f) => {
            emsg!("bynk: error: {}", f.message);
            // Stop rather than push on: everything left in the order either
            // binds to what just failed or would be uploaded into a
            // topology that is not what the plan described. `worker` itself
            // is excluded — the line above already named it as the failure,
            // and listing it here again as "not deployed" would double-count
            // it against the number.
            colour::eprint(&stopped_report(&opts.environment, &order[i + 1..]));
            // #2004 review: a run that re-keyed an edge and stopped between
            // its two ends leaves them refusing each other. The next plain
            // run sees a key on each end and keeps both, so say how to
            // repair it.
            if let Some(hint) =
                interrupted_rotation_hint(&opts.environment, &keys.edge_keys, &order[..i])
            {
                colour::eprint(&hint);
            }
            // I3 (#1971): a secret minted for this context's foreign
            // caller may already be set, and the next run would keep it
            // without ever showing it, so hand it off now.
            for caller in &resources[worker].foreign_callers {
                if let Some(ForeignKey::Set {
                    value,
                    minted: true,
                }) = keys
                    .foreign_keys
                    .get(&(worker.clone(), caller.binding.clone()))
                {
                    colour::eprint(&foreign_binding_maybe_set_notice(env, worker, caller));
                    colour::eprint(&foreign_hand_off(env, worker, caller, value, runner));
                }
            }
            // Wrangler's own code, not a flat 1 (slice 0's contract).
            return Err(ExitCode::from(f.code));
        }
    }
    Ok(())
}

/// `--prune`, once every context has pushed (moved from `run` unchanged).
pub(crate) fn prune_plan(
    apply: &PlanApply<'_>,
    writer: &mut LedgerWriter<'_>,
) -> Result<(), ExitCode> {
    let PlanApply {
        plan,
        opts,
        tools,
        lives,
        ..
    } = *apply;
    // Slice 5: pruning is project-wide, independent of `--context` — the
    // orphan report already is (DECISION A), so pruning follows it. Runs
    // only after every selected context has pushed cleanly: a failed deploy
    // above already returned, so a mid-flight ledger never reaches this.
    if opts.prune && plan.orphans.has_prunable() {
        prune_vetted(
            tools,
            writer,
            &opts.environment,
            &plan.orphans,
            PruneAsk {
                yes: opts.yes,
                force: opts.force,
                backlog: opts.prune_backlog,
            },
            lives,
        )?;
    }
    Ok(())
}

/// What the run's flags say about a prune: `--yes`, `--force` and `--prune-backlog` (#4680).
#[derive(Clone, Copy)]
pub(crate) struct PruneAsk {
    pub(crate) yes: bool,
    pub(crate) force: bool,
    pub(crate) backlog: bool,
}

/// #4601: read each orphaned queue's consumers before asking. A queue someone else reads is
/// refused (nothing deleted for it, and the run fails once the rest are pruned); the other
/// orphans are confirmed and pruned as before.
pub(crate) fn prune_vetted(
    tools: Tools<'_>,
    writer: &mut LedgerWriter<'_>,
    environment: &str,
    orphans: &Orphans,
    ask: PruneAsk,
    lives: Lives<'_>,
) -> Result<(), ExitCode> {
    let PruneAsk {
        yes,
        force,
        backlog: prune_backlog,
    } = ask;
    // #3898 (3c): an orphaned event queue is kept unless `--force` asks for it, with why.
    let (orphans, kept) = super::kind::vet_orphan_event_queues(orphans, environment, force);
    for why in &kept {
        emsg!("bynk: warning: not pruned: {why}");
    }
    let (orphans, mut refused) =
        super::kind::vet_orphan_queues(tools.api, writer.lock(), environment, &orphans);
    let (orphans, refused_events) =
        super::kind::vet_event_queue_consumers(tools.api, writer.lock(), environment, &orphans);
    refused.extend(refused_events);
    // #4680: an event queue holding (or maybe holding) events is kept unless `--prune-backlog`.
    let (orphans, refused_backlog, mut backlog_notes) =
        super::kind::vet_event_queue_backlog(tools.api, environment, &orphans, prune_backlog);
    refused.extend(refused_backlog);
    // The same for a user-declared queue (L6.4 applies to any queue).
    let (orphans, refused_user, user_notes) =
        super::kind::vet_orphan_queue_backlog(tools.api, environment, &orphans, prune_backlog);
    refused.extend(refused_user);
    backlog_notes.extend(user_notes);
    for note in &backlog_notes {
        emsg!("bynk: {note}");
    }
    for why in &refused {
        emsg!("bynk: error: not pruned: {why}");
    }
    if orphans.has_prunable() {
        if !confirm_prune(yes, &orphans, environment) {
            return Err(ExitCode::FAILURE);
        }
        if let Err(e) = prune_orphans(tools, writer, environment, &orphans, lives) {
            emsg!("bynk: error: {}", e.message);
            return Err(ExitCode::from(e.code));
        }
    }
    if refused.is_empty() {
        Ok(())
    } else {
        Err(ExitCode::FAILURE)
    }
}

/// What a run applies every Worker with (1D.2b, #4001 Decision D): the tools, the ledger's one
/// writer, the secrets, the push's arguments, the environment, the whole project (for the check
/// across it a KV create re-runs) and what the run read of the account.
pub(crate) struct RunCx<'a, 'w, 's> {
    pub(crate) tools: Tools<'a>,
    pub(crate) workers_dir: &'a Path,
    pub(crate) project: &'a BTreeMap<String, Resources>,
    pub(crate) writer: &'a mut LedgerWriter<'w>,
    pub(crate) secrets: &'a mut Secrets<'s>,
    pub(crate) wrangler_args: &'a [String],
    pub(crate) environment: &'a str,
    pub(crate) lives: Lives<'a>,
    /// #5049, #5052: what the Worker being pushed was built as, worked out once before the push so
    /// that its version's facts and its ledger record say the same.
    pub(crate) built: &'a facts::Built,
}

/// Provision and push exactly one context, by executing its plan's steps (1D.2b): what
/// `deploy_one` did with the Worker's `Resources`, in [`for_each_apply_phase`]'s order.
///
/// The phase order is the contract (ADR 0194 D3): everything the upload needs
/// to already exist — the KV namespace, the queues a `[[queues.consumers]]`
/// binding would otherwise fail against — is provisioned first; Durable
/// Object namespaces are not provisioned at all, because Cloudflare creates
/// them from the `exports` declaration in the same config `wrangler deploy`
/// is pushing (#1796).
pub(crate) fn apply_worker(
    run: &mut RunCx<'_, '_, '_>,
    context: &ContextPlan<'_>,
) -> Result<Pushed, DeployFailure> {
    let steps = context.steps();
    let Some((worker, declared)) = steps.worker else {
        return Err(DeployFailure::driver(format!(
            "the plan for `{}` names no Worker to apply",
            context.worker
        )));
    };
    let worker_dir = run.workers_dir.join(worker);
    let mut apply = ApplyWorker {
        configs: vec![worker_dir.join("wrangler.toml")],
        worker_dir,
        worker,
        declared,
        steps,
        run,
        bound: BTreeMap::new(),
        outcome: Ok(None),
        prepare: None,
        migrate: true,
    };
    for_each_apply_phase(&mut apply);
    apply
        .outcome?
        .ok_or_else(|| DeployFailure::driver(format!("`{worker}` was not pushed")))
}

/// #3565 (slice 4b): what a Worker of a move set pushes with, prepared before the move takes its
/// baselines: everything [`apply_worker`] does but the push, with each of `variants` (its phase
/// configurations, beside `wrangler.toml`) materialised as `wrangler.toml` is.
pub(crate) struct PreparedPush {
    pub(crate) worker: String,
    pub(crate) worker_dir: std::path::PathBuf,
    /// Not on the account yet: its secrets ride its first push (`--secrets-file`).
    pub(crate) first_deploy: bool,
    /// The secrets the push would set: on a first deploy, the file's; otherwise those
    /// [`apply_prepared_secrets`] sets before the move's baselines.
    pub(crate) secrets: Vec<(String, String)>,
    /// The deploy facts of its normal build, which each phase adjusts.
    pub(crate) facts: facts::Facts,
}

/// [`apply_worker`] without the push: provision, materialise (`wrangler.toml` and each of
/// `variants`), migrations, and the secrets the push would need, decided but not set.
pub(crate) fn prepare_worker(
    run: &mut RunCx<'_, '_, '_>,
    context: &ContextPlan<'_>,
    variants: &[&str],
    migrate: bool,
) -> Result<PreparedPush, DeployFailure> {
    let steps = context.steps();
    let Some((worker, declared)) = steps.worker else {
        return Err(DeployFailure::driver(format!(
            "the plan for `{}` names no Worker to apply",
            context.worker
        )));
    };
    let worker_dir = run.workers_dir.join(worker);
    let mut configs = vec![worker_dir.join("wrangler.toml")];
    configs.extend(
        variants
            .iter()
            .map(|v| worker_dir.join(v))
            .filter(|p| p.is_file()),
    );
    let mut apply = ApplyWorker {
        configs,
        worker_dir,
        worker,
        declared,
        steps,
        run,
        bound: BTreeMap::new(),
        outcome: Ok(None),
        prepare: Some(None),
        migrate,
    };
    for_each_apply_phase(&mut apply);
    apply.outcome?;
    apply
        .prepare
        .flatten()
        .ok_or_else(|| DeployFailure::driver(format!("`{worker}` was not prepared")))
}

/// Set the secrets a prepared Worker that is already on the account needs, and delete the edge
/// keys its rotation retired, before the move takes its baselines (each is a deployment).
pub(crate) fn apply_prepared_secrets(
    run: &mut RunCx<'_, '_, '_>,
    prepared: &PreparedPush,
    edge_deletes: bool,
) -> Result<(), DeployFailure> {
    if prepared.first_deploy {
        return Ok(());
    }
    apply_secrets(
        run.tools.api,
        &prepared.worker_dir,
        &prepared.worker,
        &prepared.secrets,
        run.environment,
    )?;
    if !edge_deletes {
        return Ok(());
    }
    apply_edge_deletes(
        run.tools.api,
        run.secrets,
        &prepared.worker,
        run.environment,
    )
}

/// [`apply_worker`]'s pass over one Worker. Stops at the first failure: every later phase checks
/// `outcome` first.
struct ApplyWorker<'p, 'a, 'w, 's, 'r> {
    run: &'p mut RunCx<'a, 'w, 's>,
    steps: &'p WorkerSteps<'r>,
    worker: &'r str,
    declared: &'r Resources,
    worker_dir: std::path::PathBuf,
    /// The configurations it materialises: `wrangler.toml`, then (#3565) any phase variant.
    configs: Vec<std::path::PathBuf>,
    /// What each kind's steps bound, by kind, for its materialisation.
    bound: BTreeMap<KindId, Box<dyn std::any::Any>>,
    /// The push's outcome once it has run, or the failure that stopped the Worker.
    outcome: Result<Option<Pushed>, DeployFailure>,
    /// #3565: `Some` when preparing a Worker of a move set ([`prepare_worker`]): the push slot
    /// prepares instead of pushing, and leaves what it prepared here.
    prepare: Option<Option<PreparedPush>>,
    /// #3565: whether to apply D1 migrations (not for a `--cancel-move`, which changes no code).
    migrate: bool,
}

impl ApplyWorker<'_, '_, '_, '_, '_> {
    /// What `K`'s steps bound, by binding.
    fn bound<K: ResourceKind>(&self) -> BTreeMap<String, K::Bound>
    where
        K::Bound: Clone,
    {
        self.bound
            .get(&K::ID)
            .and_then(|bound| bound.downcast_ref::<BTreeMap<String, K::Bound>>())
            .cloned()
            .unwrap_or_default()
    }

    fn phase(&mut self, phase: impl FnOnce(&mut Self) -> Result<(), DeployFailure>) {
        if matches!(self.outcome, Ok(None))
            && let Err(e) = phase(self)
        {
            self.outcome = Err(e);
        }
    }

    /// Slice 4 (DECISION B+C): Cloudflare does not inherit bindings into a named
    /// environment, so a non-default `--env` needs its own `[env.<name>]` table —
    /// synthesised here, not by the emitter, since the environment name is a
    /// deploy-time concept the compiler never sees. The top-level stanza is left
    /// untouched; it continues to serve the plain, no-`--env` `bynk deploy`.
    fn environment_block(&mut self) -> Result<(), DeployFailure> {
        for config in self.configs.clone() {
            self.environment_block_of(&config)?;
        }
        Ok(())
    }

    fn environment_block_of(&self, config: &Path) -> Result<(), DeployFailure> {
        let (worker, environment) = (self.worker, self.run.environment);
        if environment == "default" {
            return Ok(());
        }
        let config_text = std::fs::read_to_string(config).map_err(|e| {
            DeployFailure::driver(format!(
                "could not read `{worker}`'s generated configuration: {e}"
            ))
        })?;
        // #3883: `addresses` is top-level only, so Wrangler applies the file's list to this
        // environment too. It is the environment's own claim (nothing, unless `[deploy.email]`
        // maps it), or `wrangler deploy --env` would take production's routing rules over.
        let config_text = crate::deploy::email::set_top_level_addresses(
            &config_text,
            &self.declared.email_addresses,
        )
        .map_err(|e| {
            DeployFailure::driver(format!(
                "could not set the Email Routing addresses of `{worker}` for `{environment}`: {e}"
            ))
        })?;
        let foreign: BTreeSet<String> = self
            .declared
            .foreign_services
            .iter()
            .map(|f| f.binding.clone())
            .collect();
        let foreign_tail: BTreeSet<String> = self
            .declared
            .foreign_tail_consumers
            .iter()
            .cloned()
            .collect();
        let synthesised = bynk_emit::emitter::wrangler::environment::render(
            &config_text,
            environment,
            &bynk_emit::emitter::wrangler::environment::Resolved {
                kv_ids: &self.bound::<Kv>(),
                foreign_bindings: &foreign,
                foreign_tail_consumers: &foreign_tail,
            },
        )
        .map_err(|e| {
            DeployFailure::driver(format!(
                "could not synthesise the `[env.{environment}]` configuration for `{worker}`: {e}"
            ))
        })?;
        std::fs::write(config, synthesised).map_err(|e| {
            DeployFailure::driver(format!(
                "could not write `{worker}`'s `[env.{environment}]` configuration: {e}"
            ))
        })
    }

    /// P4b (#2608): each database's pending migrations, applied once it is
    /// bound (and, for a named environment, once `[env.<name>]` binds it) and
    /// before the push, so the new code never meets the old schema. Wrangler
    /// records what it applied in the database itself, so the ledger doesn't.
    fn migrations(&mut self) -> Result<(), DeployFailure> {
        let (worker, environment) = (self.worker, self.run.environment);
        for db in self
            .declared
            .d1_databases
            .iter()
            .filter(|db| !db.migrations.is_empty())
        {
            let physical = d1_database_name(environment, &db.name);
            apply_d1_migrations(
                self.run.tools.api,
                &self.worker_dir,
                &db.binding,
                environment,
            )
            .map_err(|e| {
                DeployFailure::driver(format!(
                    "could not apply the migrations of the D1 database `{physical}` for `{worker}`'s `{}`, so nothing was pushed: {e}",
                    db.binding
                ))
            })?;
        }
        Ok(())
    }
}

impl ApplyVisitor for ApplyWorker<'_, '_, '_, '_, '_> {
    fn apply<K: ResourceKind>(&mut self) {
        self.phase(|this| {
            let site = Site {
                tools: this.run.tools,
                environment: this.run.environment,
                worker: this.worker,
                project: this.run.project,
            };
            let bound = apply_kind::<K>(
                site,
                K::steps_of(this.steps),
                this.run.writer,
                this.run.lives,
            )?;
            this.bound.insert(K::ID, Box::new(bound));
            Ok(())
        });
    }

    fn materialise<K: ResourceKind>(&mut self) {
        self.phase(|this| {
            let bound = this
                .bound
                .get(&K::ID)
                .and_then(|bound| bound.downcast_ref::<BTreeMap<String, K::Bound>>());
            let empty = BTreeMap::new();
            let bound = bound.unwrap_or(&empty);
            for config in &this.configs {
                K::materialise(config, this.worker, bound)?;
            }
            Ok(())
        });
    }

    fn slot(&mut self, slot: ApplySlot) {
        let environment = self.run.environment;
        match slot {
            ApplySlot::EnvironmentBlock => self.phase(Self::environment_block),
            // #3479: an adopted index keeps the name it has on the account.
            ApplySlot::AdoptedVectorize => self.phase(|this| {
                for config in &this.configs {
                    materialise_adopted_vectorize(config, this.worker, this.declared, environment)?;
                }
                Ok(())
            }),
            // #3477: an adopted container image replaces the Dockerfile `wrangler` would build,
            // in the configuration it is about to read, and is recorded before the push.
            ApplySlot::AdoptedContainers => self.phase(|this| {
                for config in &this.configs {
                    materialise_adopted_containers(
                        config,
                        this.worker,
                        this.declared,
                        environment,
                    )?;
                }
                Ok(())
            }),
            ApplySlot::Migrations if self.migrate => self.phase(Self::migrations),
            ApplySlot::Migrations => {}
            ApplySlot::Push if self.prepare.is_some() => self.phase(|this| {
                let prepared =
                    prepare_push(this.run, this.worker, &this.worker_dir, this.declared)?;
                this.prepare = Some(Some(prepared));
                this.outcome = Ok(Some(Pushed::Ok));
                Ok(())
            }),
            ApplySlot::Push => self.phase(|this| {
                let pushed = push_worker(this.run, this.worker, &this.worker_dir, this.declared)?;
                this.outcome = Ok(Some(pushed));
                Ok(())
            }),
        }
    }
}

/// #3565: [`push_worker`] up to the push: whether it is a first deploy, the secrets it would set,
/// and its facts.
fn prepare_push(
    run: &mut RunCx<'_, '_, '_>,
    worker: &str,
    worker_dir: &Path,
    declared: &Resources,
) -> Result<PreparedPush, DeployFailure> {
    let (api, project_root, environment) = (run.tools.api, run.tools.project_root, run.environment);
    // #4683: a Worker an agent move pushes lets go of a queue it stops consuming as well, before
    // the move reads or pushes anything: its phase pushes meet the same `11001`.
    crate::deploy::kind::detach_dropped_consumers(
        api,
        run.writer.lock(),
        environment,
        worker,
        declared,
    )?;
    let first_deploy = !run.writer.lock().is_deployed(environment, worker);
    let secrets = prepare_bindings(
        api,
        worker_dir,
        worker,
        declared,
        run.secrets,
        first_deploy,
        environment,
    )?;
    let facts = facts::build_facts(
        worker,
        environment,
        declared,
        &read_contracts_manifest(worker_dir).unwrap_or_default(),
        run.writer.lock(),
        &schema_agent_versions(project_root),
        &bynk_project::worker_layout::WorkerLayout::for_project(
            project_root,
            &std::collections::HashMap::new(),
        ),
    )
    .built(run.built)
    .attached(project_root, worker, environment);
    Ok(PreparedPush {
        worker: worker.to_string(),
        worker_dir: worker_dir.to_path_buf(),
        first_deploy,
        secrets,
        facts,
    })
}

/// #3073: the `--var` that sets the facts this version carries about itself,
/// for `bynk revert`.
fn facts_args(
    project_root: &Path,
    worker_dir: &Path,
    worker: &str,
    environment: &str,
    declared: &Resources,
    (lock, built): (&DeployLock, &facts::Built),
) -> Vec<String> {
    facts::var_args(
        &facts::build_facts(
            worker,
            environment,
            declared,
            &read_contracts_manifest(worker_dir).unwrap_or_default(),
            lock,
            &schema_agent_versions(project_root),
            // #3686: a group's Worker carries its members' agent versions.
            &bynk_project::worker_layout::WorkerLayout::for_project(
                project_root,
                &std::collections::HashMap::new(),
            ),
        )
        .built(built)
        .attached(project_root, worker, environment),
    )
}

/// The secrets and the push of `worker`, built in `worker_dir`, which declared `declared`.
fn push_worker(
    run: &mut RunCx<'_, '_, '_>,
    worker: &str,
    worker_dir: &Path,
    declared: &Resources,
) -> Result<Pushed, DeployFailure> {
    let (api, project_root, environment) = (run.tools.api, run.tools.project_root, run.environment);
    // #4683: a queue this Worker stops consuming lets go of it first, or Cloudflare refuses the
    // version (`11001`, "Queue handler is missing") while the queue still lists it.
    crate::deploy::kind::detach_dropped_consumers(
        api,
        run.writer.lock(),
        environment,
        worker,
        declared,
    )?;
    // Secrets straddle the push, and which side depends on whether the Worker
    // already exists (ADR 0195 D6).
    //
    // `wrangler secret put` against a Worker that is not on the account yet does
    // not fail — it creates a **stub draft Worker** (`export default { fetch()
    // {} }`) and puts the secret on that. Non-interactively it does so without
    // asking (its confirm falls back to yes), and interactively it prompts
    // mid-deploy — where a decline makes it exit **0** having set nothing, which
    // `deploy` would read as success and push behind. Neither is a thing to do
    // on a plan that said "deploy `api`".
    //
    // So: a Worker the ledger has pushed before exists, and its secrets are set
    // **before** the push, as the phase order intends — the running code never
    // sees a request without them.
    //
    // A first deploy uploads its secrets **with** the push (#2055):
    // `wrangler deploy --secrets-file` puts them in the new Worker's first
    // version, so it is never live without them. Setting them after the push,
    // as this did before, left a new Worker serving for a few seconds with no
    // auth secret (fail-closed, answering 401, but contrary to what the guide
    // promised). The file is the only way in for a Worker that does not exist
    // yet, and it is used only there: a value piped to `secret put` never
    // touches disk, and a file — however briefly, 0600, in a private temp
    // directory — does, so a redeploy keeps the stdin path.
    //
    // What does **not** straddle is the deciding and resolving: `prepare_bindings`
    // runs before the push on *both* paths, so a missing value is found before
    // anything is uploaded.
    let first_deploy = !run.writer.lock().is_deployed(environment, worker);
    let prepared = prepare_bindings(
        api,
        worker_dir,
        worker,
        declared,
        run.secrets,
        first_deploy,
        environment,
    )?;
    let deployed = deployed_worker_name(environment, worker);
    let facts_args = facts_args(
        project_root,
        worker_dir,
        worker,
        environment,
        declared,
        (run.writer.lock(), run.built),
    );
    let wrangler_args: Vec<String> = run
        .wrangler_args
        .iter()
        .cloned()
        .chain(facts_args)
        .collect();
    let wrangler_args = wrangler_args.as_slice();
    if !first_deploy {
        apply_secrets(api, worker_dir, worker, &prepared, environment)?;
        apply_edge_deletes(api, run.secrets, worker, environment)?;
        return push(
            run.tools,
            worker_dir,
            worker,
            wrangler_args,
            environment,
            (None, false),
        );
    }
    if prepared.is_empty() {
        return push(
            run.tools,
            worker_dir,
            worker,
            wrangler_args,
            environment,
            (None, true),
        );
    }
    if !run.secrets.with_upload {
        // An installed wrangler older than `--secrets-file`: the old order,
        // said out loud, since the guide promises otherwise.
        emsg!(
            "bynk: warning: this wrangler is older than {SECRETS_FILE_MIN}, which cannot upload secrets with a new Worker, so `{deployed}` will be live for a moment before its secrets are set. Upgrade wrangler to close that window."
        );
        let pushed = push(
            run.tools,
            worker_dir,
            worker,
            wrangler_args,
            environment,
            (None, true),
        )?;
        if pushed == Pushed::Ok {
            apply_secrets(api, worker_dir, worker, &prepared, environment)?;
        }
        return Ok(pushed);
    }
    let file = SecretsFile::write(&prepared).map_err(|e| {
        DeployFailure::driver(format!(
            "could not write the secrets for `{deployed}`'s first version to a temporary file: {e}"
        ))
    })?;
    let pushed = push(
        run.tools,
        worker_dir,
        worker,
        wrangler_args,
        environment,
        (Some(file.path()), true),
    );
    // Removed whatever the push did, before anything else can fail.
    drop(file);
    let pushed = pushed?;
    if pushed == Pushed::Ok {
        report_first_version_bindings(&prepared, &deployed);
    }
    Ok(pushed)
}
#[cfg(test)]
mod tests {
    use super::*;

    /// #4623 review: the combined failure keeps the stopping failure's exit code, whatever the
    /// write's, and says the stopping failure first.
    #[test]
    fn both_failures_keep_the_stopping_failures_code_and_say_it_first() {
        let both = both_failures(
            DeployFailure {
                message: "the push stopped".into(),
                code: 7,
            },
            DeployFailure::driver("the record could not be written".into()),
        );
        assert_eq!(both.code, 7);
        assert_eq!(
            both.message,
            "the push stopped; and then the record could not be written"
        );
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bynk-1d2-writer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A change that asks for no write.
    struct Unchanged;

    impl LedgerChange for Unchanged {
        fn apply(self, _lock: &mut DeployLock, _environment: &str) -> bool {
            false
        }
    }

    #[test]
    fn a_commit_whose_changes_ask_for_no_write_writes_nothing() {
        let dir = scratch("unchanged");
        let path = dir.join(LOCK_FILE);
        let mut lock = DeployLock::default();
        LedgerWriter::new(&mut lock, &path)
            .commit("default", Commit::of(vec![Unchanged], "never".to_string()))
            .unwrap();
        assert!(!path.exists(), "nothing was written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_record_is_made_in_the_environment_and_written() {
        let dir = scratch("record");
        let path = dir.join(LOCK_FILE);
        let mut lock = DeployLock::default();
        LedgerWriter::new(&mut lock, &path)
            .commit(
                "staging",
                Commit::recorded(
                    TableChange::<KvTable>::insert("api", "KV", KvNamespace::of("id-1")),
                    "created it",
                ),
            )
            .unwrap();
        assert_eq!(
            lock.recorded::<Kv>("staging", "api", "KV")
                .map(|kv| kv.id.as_str()),
            Some("id-1")
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            toml::to_string_pretty(&lock).unwrap(),
            "and written"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_says_what_was_done_and_where_it_could_not_be_recorded() {
        let dir = scratch("unwritable");
        // A directory where the ledger should be: the rename over it fails.
        let path = dir.join(LOCK_FILE);
        std::fs::create_dir_all(path.join("occupied")).unwrap();
        let mut lock = DeployLock::default();
        let e = LedgerWriter::new(&mut lock, &path)
            .commit(
                "default",
                Commit::recorded(
                    TableChange::<KvTable>::insert("api", "KV", KvNamespace::of("id-1")),
                    "created the KV namespace",
                ),
            )
            .unwrap_err();
        assert!(
            e.message.starts_with(&format!(
                "created the KV namespace but could not record it in {}: ",
                path.display()
            )),
            "{}",
            e.message
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn forgetting_in_an_environment_the_ledger_lacks_changes_nothing_but_still_writes() {
        let dir = scratch("forget");
        let path = dir.join(LOCK_FILE);
        let mut lock = DeployLock::default();
        LedgerWriter::new(&mut lock, &path)
            .commit(
                "default",
                Commit::recorded(TableChange::<KvTable>::remove("api", "KV"), "deleted it"),
            )
            .unwrap();
        assert_eq!(lock, DeployLock::default());
        assert!(path.exists(), "the ledger was written, as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #4601: a `--prune` run with two orphaned queues, one with no consumers and one a foreign
    /// Worker reads. The clean one is deleted and forgotten; the other is refused before anything
    /// is deleted for it, stays recorded (so it is reported again), and the run fails.
    #[test]
    fn a_mixed_prune_deletes_the_clean_queue_and_refuses_the_foreign_consumed_one() {
        use crate::cloudflare::Op;
        use crate::cloudflare::fake::Recording;
        let dir = scratch("mixed-prune");
        let path = dir.join(LOCK_FILE);
        let mut lock = DeployLock::default();
        let env = lock.environments.entry("default".into()).or_default();
        env.queues = BTreeSet::from(["clean".to_string(), "theirs".to_string()]);
        let api = Recording::new(|op: &Op<'_>| {
            Ok::<_, crate::cloudflare::CloudflareError>(
                if let Op::QueueConsumers { name: "theirs" } = op {
                    "c1=billing"
                } else {
                    ""
                }
                .to_string(),
            )
        });
        let orphans = Orphans {
            queues: vec!["clean".to_string(), "theirs".to_string()],
            ..Orphans::default()
        };
        let result = prune_vetted(
            Tools {
                api: &api,
                project_root: &dir,
                visibility: crate::deploy::visible::VISIBILITY_PACING,
            },
            &mut LedgerWriter::new(&mut lock, &path),
            "default",
            &orphans,
            PruneAsk {
                yes: true,
                force: false,
                backlog: false,
            },
            Lives::default(),
        );
        assert!(result.is_err(), "a refused queue fails the run");
        assert_eq!(
            api.calls(),
            [
                "queues consumers clean",
                "queues consumers theirs",
                "queues backlog clean",
                "queues delete clean",
            ],
            "nothing is deleted for the refused queue"
        );
        assert_eq!(
            lock.environments["default"].queues,
            BTreeSet::from(["theirs".to_string()]),
            "the clean queue is forgotten; the refused one stays recorded"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
