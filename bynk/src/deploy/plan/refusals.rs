//! #3797: the entries of the refusals `deploy` makes before it reads the account, built in one
//! place so each is a plain function a test can call. The codes are in [`super::code`].

use std::path::Path;

use serde_json::Value;

use super::{Entry, code};

/// `--accept-compatible-skew` could not write the older contracts it records.
pub(crate) fn lock_unwritable(path: &Path, cause: &dyn std::fmt::Display) -> Entry {
    Entry::new(
        code::CONTRACTS_LOCK_UNWRITABLE,
        format!(
            "could not record the older contracts in {}: {cause}",
            path.display()
        ),
    )
    .with("path", path.display().to_string())
}

/// The rebuild that should carry the recorded contracts failed.
pub(crate) fn rebuild_failed(path: &Path) -> Entry {
    Entry::new(
        code::REBUILD_FAILED,
        format!(
            "the older contracts were recorded in {}, but the rebuild failed; nothing was deployed. The entries are safe to keep (every build re-checks them), or revert the file.",
            path.display()
        ),
    )
    .with("path", path.display().to_string())
}

/// What each built Worker declares could not be read.
pub(crate) fn workers_unreadable(cause: &dyn std::fmt::Display) -> Entry {
    Entry::new(code::WORKERS_UNREADABLE, cause.to_string())
}

/// `[deploy.email]` could not be applied to the named environment.
pub(crate) fn email_claim_refused(environment: &str, cause: &dyn std::fmt::Display) -> Entry {
    Entry::new(code::EMAIL_CLAIM_REFUSED, cause.to_string()).with("environment", environment)
}

/// A Worker's contracts manifest could not be read.
pub(crate) fn manifest_unreadable(worker: &str, cause: &dyn std::fmt::Display) -> Entry {
    Entry::new(
        code::CONTRACTS_MANIFEST_UNREADABLE,
        format!(
            "could not read `{worker}`'s {}: {cause}",
            bynk_emit::emitter::contracts::CONTRACTS_MANIFEST
        ),
    )
    .with("worker", worker)
}

/// `bynk.foreign.toml` did not read.
pub(crate) fn pins_unreadable(path: &str, cause: &dyn std::fmt::Display) -> Entry {
    Entry::new(code::PINS_UNREADABLE, cause.to_string()).with("path", path)
}

/// Two instances would share a name in the account.
pub(crate) fn account_name_conflict(message: String) -> Entry {
    Entry::new(code::ACCOUNT_NAME_CONFLICT, message)
}

/// A passthrough `--secrets-file` would be a second one on a first deploy.
pub(crate) fn secrets_file_passthrough(printed: &str) -> Entry {
    Entry::from_printed(code::SECRETS_FILE_PASSTHROUGH, printed)
}

/// `--strict-environments`: the environment shares values with `default`.
pub(crate) fn strict_environments_shared(
    printed: &str,
    environment: &str,
    shared: &[String],
) -> Entry {
    Entry::from_printed(code::STRICT_ENVIRONMENTS_SHARED, printed)
        .with("environment", environment)
        .with("shared", shared)
}

/// `--strict-environments`: `default` could not be built, so nothing was compared.
pub(crate) fn strict_environments_unchecked(printed: &str, environment: &str) -> Entry {
    Entry::from_printed(code::STRICT_ENVIRONMENTS_UNCHECKED, printed)
        .with("environment", environment)
}

/// `[deploy.vectorize]` or `[deploy.containers]` in `bynk.toml` did not read.
pub(crate) fn adoption_unreadable(table: &str, cause: &dyn std::fmt::Display) -> Entry {
    Entry::new(code::ADOPTION_UNREADABLE, cause.to_string()).with("table", table)
}

/// An adoption entry that names no capability of the project.
pub(crate) fn adoption_unmatched(table: &str, capability: &str, printed: &str) -> Entry {
    Entry::from_printed(code::ADOPTION_UNMATCHED, printed)
        .with("table", table)
        .with("capability", capability)
}

/// An adoption entry with nothing for this environment, so the deploy creates (or builds) one.
pub(crate) fn adoption_partial(
    table: &str,
    capability: &str,
    environment: &str,
    printed: &str,
) -> Entry {
    Entry::from_printed(code::ADOPTION_PARTIAL, printed)
        .with("table", table)
        .with("capability", capability)
        .with("environment", environment)
}

/// What checking the plan against the account found, as the plan printed it.
pub(crate) fn account_note(printed: &str) -> Entry {
    Entry::from_printed(code::ACCOUNT_NOTE, printed)
}

/// A `Forward` destination Cloudflare would refuse, or that could not be checked.
pub(crate) fn email_forward_destination(printed: &str) -> Entry {
    Entry::from_printed(code::EMAIL_FORWARD_DESTINATION, printed)
}

/// `[deploy.hyperdrive]` in `bynk.toml` did not read.
pub(crate) fn hyperdrive_settings_unreadable(cause: &dyn std::fmt::Display) -> Entry {
    Entry::new(code::HYPERDRIVE_SETTINGS_UNREADABLE, cause.to_string())
}

/// A Hyperdrive binding's connection string or settings did not resolve.
pub(crate) fn hyperdrive_unresolved(problem: &dyn std::fmt::Display) -> Entry {
    Entry::new(code::HYPERDRIVE_UNRESOLVED, problem.to_string())
}

/// A changed `@jurisdiction` would make a new R2 bucket without `--yes`.
pub(crate) fn recreate_needs_yes(message: &str) -> Entry {
    Entry::new(code::RECREATE_NEEDS_YES, message)
}

/// The doctor found the environment not ready for a deploy. The entry carries the doctor's own
/// pinned JSON (`capabilities`, each with its `rows`: `label`, `level`, `detail`, `remedy`), so a
/// client reads which check failed without parsing the table in the message.
pub(crate) fn preflight_failed(printed: &str, report: &crate::doctor::Report) -> Entry {
    let message = printed
        .strip_prefix("bynk: error: ")
        .unwrap_or(printed)
        .trim_end();
    let mut entry = Entry::new(code::PREFLIGHT_FAILED, message);
    if let Ok(Value::Object(doc)) =
        serde_json::from_str(&crate::report::render(report, crate::report::Format::Json))
        && let Some(capabilities) = doc.get("capabilities")
    {
        entry = entry.with("capabilities", capabilities.clone());
    }
    entry
}

/// #5133 (§8.4, D5): an ordinary deploy of `worker`, which has an open split, would replace the
/// split with 100% of the new build. `dry_run` says it as what a run would do.
pub(crate) fn split_open(environment: &str, worker: &str, dry_run: bool) -> Entry {
    let name = crate::deploy::config::deployed_worker_name(environment, worker);
    let would = if dry_run {
        "a plain deploy would be refused: it would"
    } else {
        "a plain deploy would"
    };
    Entry::new(
        crate::deploy::split_checks::code::OPEN,
        format!(
            "a gradual deployment is open for `{name}`: {would} replace it with 100% of the new build. `--promote` it, `bynk revert` it, or `--percentage` again for the same build. A split that stopped before it uploaded anything (its ledger entry records only what it adds to `bynk.contracts.lock`) is settled by `bynk revert`, which drops the record and those lock entries and changes nothing on the account, or carried on by `--percentage` again"
        ),
    )
    .with("worker", name.as_str())
}

/// #5285 (D9): a deploy that sets, rotates or deletes a secret (`--secret`, `--secrets-file`,
/// `--force`) on `worker`, which has an open split. Cloudflare refuses a plain secret write while a
/// split is open, so the run says that the secret is the problem, not only that the split is open.
pub(crate) fn split_secrets(
    environment: &str,
    worker: &str,
    supplied: &[String],
    dry_run: bool,
) -> Entry {
    let name = crate::deploy::config::deployed_worker_name(environment, worker);
    let would = if dry_run {
        "a deploy with them would be refused, since it would"
    } else {
        "this deploy would"
    };
    Entry::new(
        crate::deploy::split_checks::code::SECRETS,
        format!(
            "{} supplied for `{name}`, which has an open split: {would} set, rotate or delete one of its secrets, which Cloudflare refuses while a split is open. Finish the split first (`--promote` it, or `bynk revert` it), then deploy with the secret",
            supplied.join(", ")
        ),
    )
    .with("worker", name.as_str())
    .with("secrets", supplied.to_vec())
    .with("unreadable", false)
}

/// What a plain deploy of `worker`, which has an open split, is refused with: always
/// `bynk.split.open`, and, when the run also supplies secrets, `bynk.split.secrets` after it.
pub(crate) fn open_split_refusals(
    environment: &str,
    worker: &str,
    supplied: &[String],
    dry_run: bool,
) -> Vec<Entry> {
    let mut entries = vec![split_open(environment, worker, dry_run)];
    if !supplied.is_empty() {
        entries.push(split_secrets(environment, worker, supplied, dry_run));
    }
    entries
}

/// What the user asked a run to set: a split sets none of it (clap refuses the flags together
/// with `--percentage`; this is the check behind them).
#[derive(Debug, Default, Clone)]
pub(crate) struct Supplied {
    /// `--secret NAME`, one per name.
    names: Vec<String>,
    /// `--secrets-file`.
    secrets_file: bool,
    /// `--force`.
    force: bool,
}

impl Supplied {
    pub(crate) fn of(opts: &crate::deploy::DeployOptions) -> Self {
        Self {
            names: opts.secrets.clone(),
            secrets_file: opts.secrets_file.is_some(),
            force: opts.force,
        }
    }

    /// What of it reaches a Worker whose secrets are `wanted` (the names it declares or is minted,
    /// and, at the gate for a plain deploy, those it reads by name):
    /// `--secret NAME` only where the Worker has `NAME`; `--secrets-file` and `--force` where it has
    /// any secret, since with none they overwrite nothing there. Each as the flag the user typed.
    pub(crate) fn for_worker(&self, wanted: &std::collections::BTreeSet<String>) -> Vec<String> {
        let mut reaches: Vec<String> = self
            .names
            .iter()
            .filter(|n| wanted.contains(*n))
            .map(|n| format!("--secret {n}"))
            .collect();
        if wanted.is_empty() {
            return reaches;
        }
        if self.secrets_file {
            reaches.push("--secrets-file".to_string());
        }
        if self.force {
            reaches.push("--force".to_string());
        }
        reaches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::{Capability, CapabilityReport, Level, Report, Row};

    /// #5285 (D9): a deploy that supplies secrets and meets an open split is refused with both
    /// codes, the split first (the remedy), then the secret (what it was refused for).
    #[test]
    fn an_open_split_with_secrets_supplied_is_refused_as_open_then_secrets() {
        let supplied = vec!["--secret X".to_string(), "--secrets-file".to_string()];
        let entries = open_split_refusals("split", "orders", &supplied, false);
        let codes: Vec<&str> = entries.iter().map(|e| e.code.as_str()).collect();
        assert_eq!(codes, ["bynk.split.open", "bynk.split.secrets"]);
        let secrets = &entries[1];
        assert_eq!(secrets.subject["worker"], "orders-split");
        assert_eq!(
            secrets.subject["secrets"],
            serde_json::json!(["--secret X", "--secrets-file"])
        );
        assert!(
            secrets.message.contains("--secret X, --secrets-file")
                && secrets.message.contains("open split")
                && secrets.message.contains("Finish the split first"),
            "{}",
            secrets.message
        );
        // A dry run says it as what a run would do, on both.
        let dry = open_split_refusals("split", "orders", &supplied, true);
        assert!(
            dry.iter().all(|e| e.message.contains("would be refused")),
            "{dry:?}"
        );
    }

    /// With no secret supplied there is only the split to name.
    #[test]
    fn an_open_split_alone_is_refused_as_open() {
        let entries = open_split_refusals("split", "orders", &[], false);
        let codes: Vec<&str> = entries.iter().map(|e| e.code.as_str()).collect();
        assert_eq!(codes, ["bynk.split.open"]);
    }

    /// #5285: which of a run's secret flags reach a Worker: `--secret NAME` only where the Worker
    /// has `NAME`, `--secrets-file` and `--force` where it has any secret at all.
    #[test]
    fn a_runs_secret_flags_reach_only_the_workers_they_apply_to() {
        let mut opts = crate::deploy::DeployOptions::default();
        let names = |ns: &[&str]| -> std::collections::BTreeSet<String> {
            ns.iter().map(|n| n.to_string()).collect()
        };
        assert!(Supplied::of(&opts).for_worker(&names(&["A"])).is_empty());
        opts.secrets = vec!["A".to_string(), "B".to_string()];
        opts.secrets_file = Some(std::path::PathBuf::from("s.env"));
        opts.force = true;
        let supplied = Supplied::of(&opts);
        // A Worker with `A`: that name, and the two flags that overwrite what it has.
        assert_eq!(
            supplied.for_worker(&names(&["A", "C"])),
            ["--secret A", "--secrets-file", "--force"]
        );
        // A Worker with `B` only: `B`, not `A`.
        assert_eq!(
            supplied.for_worker(&names(&["B"])),
            ["--secret B", "--secrets-file", "--force"]
        );
        // A Worker with another secret: no name of the run's, but the flags that overwrite it.
        assert_eq!(
            supplied.for_worker(&names(&["C"])),
            ["--secrets-file", "--force"]
        );
        // A Worker with none: nothing reaches it, so nothing is refused.
        assert!(supplied.for_worker(&names(&[])).is_empty());
    }

    #[test]
    fn an_unwritable_contracts_lock_names_its_path() {
        let e = lock_unwritable(Path::new("bynk.contracts.lock"), &"read-only");
        assert_eq!(e.code, "bynk.deploy.contracts_lock_unwritable");
        assert_eq!(e.subject["path"], "bynk.contracts.lock");
        assert!(e.message.contains("read-only"), "{}", e.message);
    }

    #[test]
    fn a_failed_rebuild_names_the_lock_it_recorded_in() {
        let e = rebuild_failed(Path::new("bynk.contracts.lock"));
        assert_eq!(e.code, "bynk.deploy.rebuild_failed");
        assert_eq!(e.subject["path"], "bynk.contracts.lock");
        assert!(e.message.contains("nothing was deployed"), "{}", e.message);
    }

    #[test]
    fn unreadable_worker_declarations_carry_the_cause() {
        let e = workers_unreadable(&"no wrangler.toml in shop-orders");
        assert_eq!(e.code, "bynk.deploy.workers_unreadable");
        assert_eq!(e.message, "no wrangler.toml in shop-orders");
    }

    #[test]
    fn a_refused_email_claim_names_its_environment() {
        let e = email_claim_refused("staging", &"no mapping");
        assert_eq!(e.code, "bynk.deploy.email_claim_refused");
        assert_eq!(e.subject["environment"], "staging");
    }

    #[test]
    fn an_unreadable_manifest_names_its_worker() {
        let e = manifest_unreadable("shop-orders", &"no such file");
        assert_eq!(e.code, "bynk.deploy.contracts_manifest_unreadable");
        assert_eq!(e.subject["worker"], "shop-orders");
        assert!(
            e.message.starts_with("could not read `shop-orders`'s "),
            "{}",
            e.message
        );
    }

    #[test]
    fn the_refusals_after_the_build_have_their_codes_and_subjects() {
        let e = pins_unreadable("bynk.foreign.toml", &"bad toml");
        assert_eq!(e.code, "bynk.deploy.pins_unreadable");
        assert_eq!(e.subject["path"], "bynk.foreign.toml");
        assert_eq!(
            account_name_conflict("two instances".into()).code,
            "bynk.deploy.account_name_conflict"
        );
        let e = secrets_file_passthrough("bynk: error: a passthrough file\n");
        assert_eq!(e.code, "bynk.deploy.secrets_file_passthrough");
        assert_eq!(e.message, "a passthrough file");
        let e = strict_environments_shared(
            "bynk: error: `staging` shares X",
            "staging",
            &["X".to_string()],
        );
        assert_eq!(e.code, "bynk.deploy.strict_environments_shared");
        assert_eq!(e.subject["environment"], "staging");
        assert_eq!(e.subject["shared"], serde_json::json!(["X"]));
        let e =
            strict_environments_unchecked("bynk: error: `default` could not be built", "staging");
        assert_eq!(e.code, "bynk.deploy.strict_environments_unchecked");
        assert_eq!(
            hyperdrive_settings_unreadable(&"bad").code,
            "bynk.deploy.hyperdrive_settings_unreadable"
        );
        assert_eq!(
            hyperdrive_unresolved(&"no variable").code,
            "bynk.deploy.hyperdrive_unresolved"
        );
        let e = adoption_unreadable("vectorize", &"bad table");
        assert_eq!(e.code, "bynk.deploy.adoption_unreadable");
        assert_eq!(e.subject["table"], "vectorize");
        let e = adoption_unmatched("containers", "Web", "bynk: error: names no capability\n");
        assert_eq!(e.code, "bynk.deploy.adoption_unmatched");
        assert_eq!(e.message, "names no capability");
        assert_eq!(e.subject["capability"], "Web");
        let e = adoption_partial("vectorize", "Docs", "staging", "bynk: note: only for prod");
        assert_eq!(e.code, "bynk.deploy.adoption_partial");
        assert_eq!(e.message, "only for prod");
        assert_eq!(e.subject["environment"], "staging");
        let e = account_note("bynk: note: KV was not checked");
        assert_eq!(e.code, "bynk.deploy.account_note");
        assert_eq!(e.message, "KV was not checked");
        let e = email_forward_destination("bynk: warning: `a@b.c` is not verified");
        assert_eq!(e.code, "bynk.deploy.email_forward_destination");
        assert_eq!(e.message, "`a@b.c` is not verified");
        let e = recreate_needs_yes("move the data, then re-run with --yes");
        assert_eq!(e.code, "bynk.deploy.recreate_needs_yes");
        assert!(e.subject.is_empty());
    }

    #[test]
    fn a_failed_preflight_carries_the_doctors_failing_rows() {
        let report = Report {
            driver_version: "0.0.0".into(),
            capabilities: vec![CapabilityReport {
                capability: Capability::Deploy,
                optional: false,
                level: Level::Fail,
                rows: vec![Row {
                    label: "wrangler".into(),
                    level: Level::Fail,
                    detail: "not found".into(),
                    remedy: Some("npm install -g wrangler".into()),
                }],
            }],
        };
        let e = preflight_failed("bynk: error: environment not ready for `deploy`\n", &report);
        assert_eq!(e.code, "bynk.deploy.preflight_failed");
        assert_eq!(e.message, "environment not ready for `deploy`");
        let caps = e.subject["capabilities"].as_array().expect("capabilities");
        assert_eq!(caps[0]["capability"], "deploy");
        assert_eq!(caps[0]["rows"][0]["label"], "wrangler");
        assert_eq!(caps[0]["rows"][0]["level"], "fail");
        assert_eq!(caps[0]["rows"][0]["remedy"], "npm install -g wrangler");
    }
}
