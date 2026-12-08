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
use crate::deploy::plan::{Entry, secrets_missing};
use crate::deploy::secrets::Secrets;
use crate::deploy::split_apply::{
    Applied, Outcome, Recorded, Request, Stopped, WriterLedger, apply_start,
};
use crate::deploy::split_checks::code;
use crate::deploy::{deployed_worker_name, parse_secret_list};

/// How far a run got, for `bynk.split.partial`.
#[derive(Debug, Default)]
struct Progress {
    /// Split: each routed at the asked percentage.
    split: Vec<String>,
    /// The Worker the run stopped at, when it got as far as an upload that was not routed.
    uploaded: Vec<String>,
    /// Not reached.
    untouched: Vec<String>,
}

impl Progress {
    fn is_partial(&self) -> bool {
        !self.split.is_empty() || !self.uploaded.is_empty()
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
        Entry::new(
            code::PARTIAL,
            format!(
                "the gradual deployment stopped part-way. Split: {}. Uploaded, not routed: {}. Untouched: {}. Nothing is undone: run the same command again to carry on, or `bynk revert` to put each Worker back",
                list(&self.split),
                list(&self.uploaded),
                list(&self.untouched),
            ),
        )
        .with("split", self.split.clone())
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
    let mut progress = Progress::default();
    for (i, worker) in order.iter().enumerate() {
        let script = deployed_worker_name(environment, worker);
        let Some(stable) = apply.plan.split_stable(&script) else {
            // §5.3: its build is the one already live; the plan said so.
            continue;
        };
        eprintln!("bynk: splitting `{script}` ({}/{})…", i + 1, order.len());
        let stopped = one(
            apply,
            writer,
            (i, worker, stable),
            percentage,
            &mut resolved_secrets,
        );
        match stopped {
            Ok(applied) => {
                eprintln!("bynk: {}", said(&script, percentage, &applied));
                progress.split.push(script);
            }
            Err(failed) => {
                progress.untouched = order[i + 1..]
                    .iter()
                    .map(|w| deployed_worker_name(environment, w))
                    .filter(|s| apply.plan.split_stable(s).is_some())
                    .collect();
                if writer
                    .lock()
                    .splits(environment)
                    .get(worker.as_str())
                    .is_some_and(|r| r.percentage == 0)
                {
                    progress.uploaded.push(script.clone());
                }
                emsg!("bynk: error: {}", failed.line());
                if progress.is_partial() {
                    emsg!("bynk: error: {}", progress.entry().line());
                }
                // A Ctrl-C is an interruption, never a success: the shell's `128 + signal`.
                return Err(match crate::stop::received() {
                    Some(signal) => ExitCode::from(crate::stop::exit_byte(signal).max(1)),
                    None => ExitCode::FAILURE,
                });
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
struct Failed(Vec<Entry>, String);

impl Failed {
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
        Failed(Vec::new(), message.into())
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
            wrangler_args: &apply.opts.wrangler_args,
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
    let held = apply
        .tools
        .api
        .secret_list(&worker_dir, environment)
        .ok()
        .and_then(|text| parse_secret_list(&text));
    let missing = match held {
        Some(held) => secrets_missing(apply.resources, worker, &held),
        None if secrets_wanted(apply, worker) => {
            return Err(Failed(
                vec![
                    Entry::new(
                        code::SECRETS,
                        format!("`{script}`'s secrets could not be listed, so none can be vouched for: nothing was uploaded"),
                    )
                    .with("worker", script.as_str())
                    .with("phase", "apply"),
                ],
                String::new(),
            ));
        }
        None => BTreeSet::new(),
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
        trace_sample: prepared.facts.trace_sample,
    };
    let mut upload_args = vec![
        "--tag".to_string(),
        tag_of(recorded.build.as_deref()),
        "--message".to_string(),
        "bynk split".to_string(),
    ];
    upload_args.extend(facts::var_args(&prepared.facts));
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
        },
    )
    .map_err(|stopped| match stopped {
        Stopped::Refused(entries) => Failed(entries, String::new()),
        Stopped::Unconfirmed(entry) => Failed(vec![entry], String::new()),
        other @ Stopped::Failed { .. } => Failed::message(other.to_string()),
    })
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
    )
}
