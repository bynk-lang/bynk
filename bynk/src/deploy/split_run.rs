//! #5131 (gradual deployments, slice 4b): the whole-project run of `bynk deploy --percentage`,
//! `design/tracks/gradual-deployments.md` §5.2 steps 1 to 5 for every Worker, in dependency order.
//!
//! Per Worker: provision, wire and migrate as a push does (everything but the push, through
//! [`prepare_worker`]); re-read the account's secret names (§13 item 8); file the candidate's
//! contract shapes (§13 item 9); then [`apply_start`] uploads the candidate, routes it and confirms.
//! A Worker that stops the run leaves the Workers before it split and the Workers after it
//! untouched, and `bynk.split.partial` says which; nothing is undone (§5.4, decision D2).

use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;

use bynk_driver::emsg;

use crate::deploy::apply::{LedgerWriter, PlanApply, RunCx, prepare_worker};
use crate::deploy::config::read_contracts_manifest;
use crate::deploy::facts::{self, Built};
use crate::deploy::ledger::SplitRecord;
use crate::deploy::plan::{Entry, hosted_contexts, rebuild, record_accepted, secrets_missing};
use crate::deploy::secrets::Secrets;
use crate::deploy::split_apply::{
    Applied, Outcome, Recorded, Request, Step, Stopped, WriterLedger, apply_promote, apply_start,
};
use crate::deploy::split_checks::code;
use crate::deploy::{deployed_worker_name, parse_secret_list};
use crate::deploy::{split_accepts, split_pins};

/// How far a run got, for `bynk.split.partial`.
#[derive(Debug, Default)]
pub(super) struct Progress {
    /// What the run does, for the report's first list: `Split` or `Promoted`.
    done: &'static str,
    /// Split: each routed at the asked percentage (or promoted).
    pub(super) split: Vec<String>,
    /// The Worker the run stopped at, when it was already split at an earlier share and the
    /// adjustment did not finish: still split, at the share it had.
    pub(super) earlier: Vec<String>,
    /// The Worker the run stopped at, when it got as far as an upload that was not routed.
    pub(super) uploaded: Vec<String>,
    /// The Worker the run stopped at after `versions deploy` returned: the account has moved, and
    /// the record has not caught up.
    pub(super) unrecorded: Vec<String>,
    /// Not reached.
    pub(super) untouched: Vec<String>,
}

impl Progress {
    /// A run that starts splits (`Split`) or promotes them (`Promoted`).
    pub(super) fn of(done: &'static str) -> Self {
        Progress {
            done,
            ..Progress::default()
        }
    }

    fn is_partial(&self) -> bool {
        !self.split.is_empty()
            || !self.uploaded.is_empty()
            || !self.earlier.is_empty()
            || !self.unrecorded.is_empty()
    }

    /// The `bynk.split.partial` entry: what is split, what is uploaded and not routed, and what
    /// was not touched, and how to go on.
    fn entry(&self) -> Entry {
        let list = |names: &[String]| {
            if names.is_empty() {
                "none".to_string()
            } else {
                names
                    .iter()
                    .map(|n| format!("`{n}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        };
        let earlier = if self.earlier.is_empty() {
            String::new()
        } else {
            format!(
                " Still split at the share they had: {}.",
                list(&self.earlier)
            )
        };
        let landed = if self.unrecorded.is_empty() {
            String::new()
        } else {
            format!(
                " Already changed on the account, not yet recorded: {} (a re-run records it from the account).",
                list(&self.unrecorded)
            )
        };
        Entry::new(
            code::PARTIAL,
            format!(
                "the gradual deployment stopped part-way. {}: {}.{earlier}{landed} Uploaded, not routed: {}. Untouched: {}. Nothing is undone: run the same command again to carry on, or `bynk revert` to put each Worker back",
                self.done,
                list(&self.split),
                list(&self.uploaded),
                list(&self.untouched),
            ),
        )
        .with("split", self.split.clone())
        .with("earlier", self.earlier.clone())
        .with("unrecorded", self.unrecorded.clone())
        .with("uploaded", self.uploaded.clone())
        .with("untouched", self.untouched.clone())
    }
}

/// The tag a candidate's version is uploaded under: its build identity, so the dashboard can tell
/// the two versions apart (`versions upload --tag`, at most 25 characters).
fn tag_of(build: Option<&str>) -> String {
    let id: String = build
        .unwrap_or("split")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(16)
        .collect();
    format!("bynk-{id}")
}

/// Print `line` as an error, and keep it for a test to read.
pub(super) fn say(line: &str) {
    emsg!("bynk: error: {line}");
    #[cfg(test)]
    PRINTED.with(|p| p.borrow_mut().push(line.to_string()));
}

#[cfg(test)]
thread_local! {
    /// What a run printed as errors, for a test.
    pub(super) static PRINTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// The entries (code and facts) a stopped Worker was refused with, for a test.
    pub(super) static ENTRIES: std::cell::RefCell<Vec<serde_json::Value>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Apply `--percentage` to every Worker of the plan, in order. `Err` is the code the run exits
/// with; every message has been printed.
pub(crate) fn apply_splits(
    apply: &PlanApply<'_>,
    writer: &mut LedgerWriter<'_>,
    percentage: u8,
) -> Result<(), ExitCode> {
    let order = apply.order;
    let environment = apply.opts.environment.as_str();
    let mut resolved_secrets = BTreeMap::new();
    let mut progress = Progress::of("Split");
    // #4682: a Ctrl-C (which reaches wrangler too) stops the run at a Worker boundary with its
    // report, rather than ending `bynk` between an upload and its record.
    let _held = crate::stop::defer();
    for (i, worker) in order.iter().enumerate() {
        let script = deployed_worker_name(environment, worker);
        let Some(stable) = apply.plan.split_stable(&script) else {
            // §5.3: its build is the one already live; the plan said so.
            continue;
        };
        if crate::stop::received().is_some() {
            progress.untouched = untouched(apply, i);
            say("interrupted: no further Worker was started");
            return Err(stopped(&progress));
        }
        eprintln!("bynk: splitting `{script}` ({}/{})…", i + 1, order.len());
        let outcome = one(
            apply,
            writer,
            (i, worker, stable),
            percentage,
            &mut resolved_secrets,
        );
        match outcome {
            Ok(applied) => {
                eprintln!("bynk: {}", said(&script, percentage, &applied));
                progress.split.push(script);
            }
            Err(failed) => {
                return Err(halt(apply, writer, progress, (i, worker, &script), &failed));
            }
        }
    }
    Ok(())
}

/// A Worker stopped the run: say what it was refused or failed with, and where the run stands.
pub(super) fn halt(
    apply: &PlanApply<'_>,
    writer: &LedgerWriter<'_>,
    mut progress: Progress,
    (i, worker, script): (usize, &String, &String),
    failed: &Failed,
) -> ExitCode {
    progress.untouched = untouched(apply, i + 1);
    if failed.2 {
        // `versions deploy` returned, so the account has moved whatever the record says.
        progress.unrecorded.push(script.clone());
    } else {
        match writer
            .lock()
            .splits(&apply.opts.environment)
            .get(worker.as_str())
            .map(|r| r.percentage)
        {
            Some(0) => progress.uploaded.push(script.clone()),
            Some(_) => progress.earlier.push(script.clone()),
            None => {}
        }
    }
    #[cfg(test)]
    ENTRIES.with(|e| {
        e.borrow_mut()
            .extend(failed.0.iter().filter_map(|x| serde_json::to_value(x).ok()))
    });
    say(&failed.line());
    stopped(&progress)
}

/// The Workers of the plan from `from` on, which a stopped run did not touch.
pub(super) fn untouched(apply: &PlanApply<'_>, from: usize) -> Vec<String> {
    apply.order[from..]
        .iter()
        .map(|w| deployed_worker_name(&apply.opts.environment, w))
        .filter(|s| apply.plan.split_stable(s).is_some())
        .collect()
}

/// Report a run that stopped, with `bynk.split.partial` when it left anything changed, and the
/// code it exits with: an interruption is never a success (`130` for Ctrl-C, `128 + signal`).
pub(super) fn stopped(progress: &Progress) -> ExitCode {
    if progress.is_partial() {
        say(&progress.entry().line());
    }
    match crate::stop::received() {
        Some(_) => ExitCode::from(crate::deploy::move_run::interrupted_exit()),
        None => ExitCode::FAILURE,
    }
}

/// Apply `--promote` to every open split of the plan, in order (§8.1): each candidate becomes
/// its Worker's only version, without a build, provisioning or migrations. `Err` is the code the
/// run exits with; every message has been printed.
pub(crate) fn apply_promotions(
    apply: &PlanApply<'_>,
    writer: &mut LedgerWriter<'_>,
) -> Result<(), ExitCode> {
    let order = apply.order;
    let environment = apply.opts.environment.as_str();
    let mut progress = Progress::of("Promoted");
    let _held = crate::stop::defer();
    for (i, worker) in order.iter().enumerate() {
        let script = deployed_worker_name(environment, worker);
        if apply.plan.split_stable(&script).is_none() {
            continue;
        }
        if crate::stop::received().is_some() {
            progress.untouched = untouched(apply, i);
            say("interrupted: no further Worker was started");
            return Err(stopped(&progress));
        }
        eprintln!("bynk: promoting `{script}` ({}/{})…", i + 1, order.len());
        // D11(a): a promote leaves the lock alone; read what the split recorded before its entry goes.
        let added = writer
            .lock()
            .splits(environment)
            .get(worker.as_str())
            .map(|record| record.accepts.clone())
            .unwrap_or_default();
        let mut ledger = WriterLedger::new(writer, environment);
        match apply_promote(apply.tools.api, &mut ledger, (worker, &script)) {
            Ok(promoted) => {
                let how = if promoted.already {
                    "was already the only version; the record is made"
                } else {
                    "is now the only version"
                };
                eprintln!("bynk: `{script}`: `{}` {how}", promoted.candidate);
                match split_accepts::missing_from_lock(apply.tools.project_root, &added) {
                    Ok(missing) if !missing.is_empty() => {
                        eprintln!(
                            "bynk: {}",
                            split_accepts::missing_line(&script, missing.len())
                        );
                    }
                    Ok(_) => {}
                    // An unreadable lock is the time to say it may lack them, not to say nothing.
                    Err(why) if !added.is_empty() => eprintln!(
                        "bynk: warning: {}: bynk.contracts.lock could not be read ({why}), so it may lack the accepted contracts the split of {script} added",
                        code::LOCK_UNREADABLE
                    ),
                    Err(_) => {}
                }
                progress.split.push(script);
            }
            Err(stop) => {
                let failed = Failed::of(stop);
                return Err(halt(apply, writer, progress, (i, worker, &script), &failed));
            }
        }
    }
    Ok(())
}

/// One line for a Worker that was split.
fn said(script: &str, percentage: u8, applied: &Applied) -> String {
    match applied.outcome {
        Outcome::Started { percentage } => {
            format!(
                "`{script}` is split: `{}` takes {percentage}%",
                applied.candidate
            )
        }
        Outcome::Adjusted { from, to } => {
            format!(
                "`{script}` went from {from}% to {to}% on `{}`",
                applied.candidate
            )
        }
        Outcome::Unchanged => format!(
            "`{script}` is already split at {percentage}% on `{}`",
            applied.candidate
        ),
    }
}

/// What stopped a Worker: a refusal or failure of the split itself, or of what comes before it.
/// Its entries (when it was refused), its text (when it failed), and whether the account already
/// moved: `versions deploy` returned, so what the record says is behind the account.
pub(super) struct Failed(Vec<Entry>, String, bool);

impl Failed {
    /// What a stopped Worker says: its refusals, or its failure's text.
    pub(super) fn of(stopped: Stopped) -> Self {
        match stopped {
            Stopped::Refused(entries) => Failed(entries, String::new(), false),
            Stopped::Unconfirmed(entry) => Failed(vec![entry], String::new(), false),
            Stopped::Failed {
                step: Step::Confirm | Step::RecordRouted,
                ..
            } => Failed(Vec::new(), stopped.to_string(), true),
            other @ Stopped::Failed { .. } => Failed::message(other.to_string()),
        }
    }

    fn line(&self) -> String {
        if self.0.is_empty() {
            return self.1.clone();
        }
        self.0
            .iter()
            .map(Entry::line)
            .collect::<Vec<_>>()
            .join("\nbynk: error: ")
    }

    fn message(message: impl Into<String>) -> Self {
        Failed(Vec::new(), message.into(), false)
    }
}

/// One Worker: prepare, re-read its secrets, file its shapes, split it.
fn one(
    apply: &PlanApply<'_>,
    writer: &mut LedgerWriter<'_>,
    (i, worker, stable): (usize, &String, &str),
    percentage: u8,
    resolved_secrets: &mut BTreeMap<String, String>,
) -> Result<Applied, Failed> {
    let environment = apply.opts.environment.as_str();
    let worker_dir = apply.workers_dir.join(worker);
    // D11(a): the candidate answers its stable callers' older contracts, so it is built with them:
    // this changes the build, and so comes before anything reads it.
    accept_older_contracts(apply, writer, (worker, stable))?;
    let built = Built::of(
        apply.tools.project_root,
        &worker_dir,
        apply.plan.trace_sample_ppm(),
    );
    let keys = apply.keys;
    let prepared = {
        let run = &mut RunCx {
            tools: apply.tools,
            workers_dir: apply.workers_dir,
            project: apply.resources,
            writer,
            secrets: &mut Secrets {
                source: apply.secret_source,
                force: apply.opts.force,
                edge_keys: &keys.edge_keys,
                expired: &keys.expired,
                cleaned: &keys.cleaned,
                foreign_keys: &keys.foreign_keys,
                foreign_secrets: &keys.foreign_secrets,
                listed: &keys.listed,
                resolved: resolved_secrets,
                with_upload: apply.with_upload,
            },
            wrangler_args: apply.wrangler_args,
            environment,
            lives: apply.lives,
            built: &built,
        };
        prepare_worker(run, &apply.plan.contexts[i], &[], true)
            .map_err(|f| Failed::message(f.message))?
    };
    let script = deployed_worker_name(environment, worker);
    // §13 item 8: the plan judged the secrets from a read made before the migrations and the
    // provisioning; a secret deleted since is found here, before the upload, not after it.
    if !prepared.secrets.is_empty() {
        return Err(secrets_refusal(
            &script,
            prepared.secrets.iter().map(|(n, _)| n.clone()).collect(),
        ));
    }
    let held = match apply.tools.api.secret_list(&worker_dir, environment) {
        Ok(text) => parse_secret_list(&text)
            .ok_or_else(|| "its output is not a list of secrets".to_string()),
        Err(e) => Err(e.to_string()),
    };
    let missing = match held {
        Ok(held) => secrets_missing(apply.resources, worker, &held),
        Err(why) if secrets_wanted(apply, worker) => {
            return Err(Failed(
                vec![
                    Entry::new(
                        code::SECRETS,
                        format!("`{script}`'s secrets could not be listed ({why}), so none can be vouched for: nothing was uploaded"),
                    )
                    .with("worker", script.as_str())
                    .with("phase", "apply"),
                ],
                String::new(),
                false,
            ));
        }
        Err(_) => BTreeSet::new(),
    };
    if !missing.is_empty() {
        return Err(secrets_refusal(&script, missing));
    }
    // §13 item 9: the shapes of the contracts the candidate provides and expects are filed with
    // the upload, so a later check of the pair finds both sides.
    let manifest = read_contracts_manifest(&worker_dir).unwrap_or_default();
    let (provides, expects) = (
        manifest.provides_shapes.clone(),
        manifest.expects_shapes.clone(),
    );
    writer
        .change(move |lock| lock.record_shapes(provides, expects))
        .map_err(|e| {
            Failed::message(format!(
                "could not record `{script}`'s contract shapes: {e}"
            ))
        })?;
    let recorded = Recorded {
        build: prepared.facts.build.clone(),
        contracts: manifest.provides,
        expects: manifest.expects,
        foreign: manifest.foreign,
        contract_owners: manifest.provides_owners,
        trace_sample: prepared.facts.trace_sample,
    };
    let mut upload_args = vec![
        "--tag".to_string(),
        tag_of(recorded.build.as_deref()),
        "--message".to_string(),
        super::commit::message("bynk split", apply.commit),
    ];
    upload_args.extend(facts::var_args(&prepared.facts));
    // D11(b): a candidate caller is pinned to each split callee's candidate on a changed edge.
    let mut pins = split_pins::needed(
        worker,
        apply.resources,
        &recorded.expects,
        writer.lock(),
        environment,
    )
    .map_err(|entry| Failed(vec![entry], String::new(), false))?;
    keep_pins_of_promoted_callees(
        apply,
        writer.lock().splits(environment).get(worker),
        &mut pins,
    );
    upload_args.extend(
        split_pins::var_args(worker, environment, &pins)
            .map_err(|entry| Failed(vec![entry], String::new(), false))?,
    );
    let mut ledger = WriterLedger::new(writer, environment);
    apply_start(
        apply.tools.api,
        &mut ledger,
        &Request {
            worker,
            script: &script,
            worker_dir: &worker_dir,
            environment,
            percentage,
            stable,
            upload_args: &upload_args,
            candidate: &recorded,
            pins: &pins,
        },
    )
    .map_err(Failed::of)
}

/// D11(a): add to `bynk.contracts.lock` the older contracts `worker`'s stable callers were compiled
/// against, and rebuild so the candidate carries them. The order is the point: the ledger's record
/// of what is added is written **first** (an entry with no candidate yet), then the lock, then the
/// rebuild, so a run that stops anywhere leaves a record a re-run and a revert can act on.
fn accept_older_contracts(
    apply: &PlanApply<'_>,
    writer: &mut LedgerWriter<'_>,
    (worker, stable): (&String, &str),
) -> Result<(), Failed> {
    let environment = apply.opts.environment.as_str();
    let worker_dir = apply.workers_dir.join(worker);
    let script = deployed_worker_name(environment, worker);
    let manifest = read_contracts_manifest(&worker_dir).map_err(|e| {
        Failed::message(format!(
            "could not read `{script}`'s contracts manifest: {e}"
        ))
    })?;
    let members = apply
        .resources
        .get(worker)
        .map(|declared| hosted_contexts(declared, worker))
        .unwrap_or_default();
    let wanted = split_accepts::wanted(worker, &members, &manifest, writer.lock(), environment);
    if wanted.is_empty() {
        return Ok(());
    }
    let added = split_accepts::recorded(&wanted);
    let (key, stable) = (worker.clone(), stable.to_string());
    let env = environment.to_string();
    writer
        .change(move |lock| {
            let mut record = lock
                .splits(&env)
                .get(&key)
                .cloned()
                .unwrap_or_else(|| SplitRecord {
                    stable,
                    ..SplitRecord::default()
                });
            record.accepts = split_accepts::merged(&record.accepts, &added);
            lock.record_split(&env, &key, record);
        })
        .map_err(|e| {
            Failed::message(format!(
                "could not record what the split of `{script}` adds to the contracts lock: {e}"
            ))
        })?;
    let project_root = apply.tools.project_root;
    record_accepted(project_root, &wanted).map_err(|e| {
        let path = bynk_driver::contracts_lock::lock_path(project_root);
        Failed(
            vec![crate::deploy::plan::refusals::lock_unwritable(&path, &e)],
            String::new(),
            false,
        )
    })?;
    let build_dir = project_root.join(".bynk").join("deploy");
    if !rebuild(project_root, &build_dir, apply.opts) {
        let path = bynk_driver::contracts_lock::lock_path(project_root);
        return Err(Failed(
            vec![crate::deploy::plan::refusals::rebuild_failed(&path)],
            String::new(),
            false,
        ));
    }
    eprintln!(
        "bynk: {}",
        split_accepts::added_line(
            &script,
            split_accepts::count(&split_accepts::recorded(&wanted))
        )
    );
    Ok(())
}

/// D11(b): a candidate caller recorded as pinned to a callee's candidate whose callee has since been
/// **promoted** is not stale: the version it names is now the callee's only version, so its calls are
/// answered correctly. Keep such a pin, so a resume or an adjustment of the caller goes on. Only a pin
/// whose callee has no split now and whose newest deployment is that version alone is kept; any other
/// difference (the callee reverted, or split again at another candidate) stays `bynk.split.pin_stale`.
fn keep_pins_of_promoted_callees(
    apply: &PlanApply<'_>,
    record: Option<&SplitRecord>,
    pins: &mut BTreeMap<String, String>,
) {
    let Some(record) = record else {
        return;
    };
    let environment = apply.opts.environment.as_str();
    for (callee, version) in &record.pins {
        if pins.contains_key(callee) {
            continue;
        }
        let script = deployed_worker_name(environment, callee);
        let alone = apply
            .tools
            .api
            .deployments_status(&script)
            .is_ok_and(|deployment| deployment.sole_version() == Some(version.as_str()));
        if alone {
            pins.insert(callee.clone(), version.clone());
        }
    }
}

fn secrets_wanted(apply: &PlanApply<'_>, worker: &str) -> bool {
    !secrets_missing(apply.resources, worker, &BTreeSet::new()).is_empty()
}

/// `bynk.split.secrets` found at the apply: the plan was made from an earlier read.
fn secrets_refusal(script: &str, names: BTreeSet<String>) -> Failed {
    Failed(
        vec![
            Entry::new(
                code::SECRETS,
                format!(
                    "`{script}` lacks {}, which a split does not set: nothing was uploaded; set them with `bynk deploy --secret` first",
                    names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
                ),
            )
            .with("worker", script)
            .with("phase", "apply"),
        ],
        String::new(),
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Worker whose adjustment did not finish is still split, at the share it had: the report
    /// names it, so it is not missing from every list.
    #[test]
    fn a_worker_left_at_its_earlier_share_is_named_in_the_partial_report() {
        let progress = Progress {
            earlier: vec!["shop-orders".to_string()],
            untouched: vec!["shop-web".to_string()],
            ..Progress::default()
        };
        assert!(progress.is_partial());
        let line = progress.entry().message;
        assert!(
            line.contains("Still split at the share they had: `shop-orders`"),
            "{line}"
        );
        assert!(line.contains("Untouched: `shop-web`"), "{line}");
    }

    /// A Worker stopped after `versions deploy` returned has moved on the account: the report
    /// names it as not yet recorded. One stopped before, or whose deployment was something else,
    /// has not.
    #[test]
    fn only_a_stop_after_the_deploy_returned_is_reported_as_landed() {
        let stopped_at = |step| {
            Failed::of(Stopped::Failed {
                step,
                message: "x".into(),
                candidate: None,
            })
        };
        assert!(stopped_at(Step::Confirm).2);
        assert!(stopped_at(Step::RecordRouted).2);
        for step in [Step::Read, Step::Upload, Step::RecordUploaded, Step::Route] {
            assert!(!stopped_at(step).2, "{step:?}");
        }
        assert!(!Failed::of(Stopped::Refused(Vec::new())).2);
        let unconfirmed = Entry::new(code::UNCONFIRMED, "x");
        assert!(!Failed::of(Stopped::Unconfirmed(unconfirmed)).2);
        let progress = Progress {
            unrecorded: vec!["shop-web".to_string()],
            ..Progress::of("Promoted")
        };
        let line = progress.entry().message;
        assert!(
            line.contains("Already changed on the account, not yet recorded: `shop-web`"),
            "{line}"
        );
        assert!(!line.contains("Still split"), "{line}");
    }
}
