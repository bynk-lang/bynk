//! #5130: the checks a gradual deployment (a split) runs before it uploads anything, as pure
//! functions from what the ledger, the deploy facts, the candidate build and the account say
//! to `bynk.split.*` entries (`design/tracks/gradual-deployments.md` §6, §7.3, §8.1 step 3).
//!
//! `bynk deploy --percentage` and `--promote` call this for the plan, `--dry-run` and
//! `--format json`, and a real run applies what it passed. The rule is Decision C's, as for
//! `bynk revert`: an unknown is a refusal, every refusal is applied before anything is uploaded,
//! `--dry-run` included, and no `--yes` clears one.
// The seam lands before its callers (slice 3b).
#![allow(dead_code, unused_imports)]

mod contracts;
mod facts;
mod reconcile;
mod surface;
#[cfg(test)]
mod tests;

pub(crate) use contracts::{ContractCheck, Version, check_foreign, check_pair};
pub(crate) use facts::{check_facts, check_promotion_facts};
pub(crate) use reconcile::{Reconciled, reconcile};
pub(crate) use surface::{AUDITED_SURFACE, check_surface};

use std::collections::{BTreeMap, BTreeSet};

use crate::deploy::Deployment;
use crate::deploy::config::Resources;
use crate::deploy::facts::Facts;
use crate::deploy::ledger::SplitRecord;
use crate::deploy::plan::Entry;

/// The registered `bynk.split.*` codes (`bynk explain <code>`).
pub(crate) mod code {
    pub(crate) const NONE: &str = "bynk.split.none";
    pub(crate) const PARTIAL: &str = "bynk.split.partial";
    pub(crate) const UNCONFIRMED: &str = "bynk.split.unconfirmed";
    pub(crate) const NO_STABLE: &str = "bynk.split.no_stable";
    pub(crate) const OPEN: &str = "bynk.split.open";
    pub(crate) const UNRECORDED: &str = "bynk.split.unrecorded";
    pub(crate) const LEDGER_STALE: &str = "bynk.split.ledger_stale";
    pub(crate) const FACTS_MISSING: &str = "bynk.split.facts_missing";
    pub(crate) const AGENT_SCHEMA: &str = "bynk.split.agent_schema";
    pub(crate) const AGENT_SURFACE_CHANGED: &str = "bynk.split.agent_surface_changed";
    pub(crate) const AGENT_SURFACE_UNKNOWN: &str = "bynk.split.agent_surface_unknown";
    pub(crate) const CLASSES_CHANGED: &str = "bynk.split.classes_changed";
    pub(crate) const MIGRATIONS_PENDING: &str = "bynk.split.migrations_pending";
    pub(crate) const RESOURCE_CHANGED: &str = "bynk.split.resource_changed";
    pub(crate) const SECRETS: &str = "bynk.split.secrets";
    pub(crate) const MEMBERSHIP_CHANGED: &str = "bynk.split.membership_changed";
    pub(crate) const MOVE_OPEN: &str = "bynk.split.move_open";
    pub(crate) const WRANGLER_OLD: &str = "bynk.split.wrangler_old";
    pub(crate) const CREDENTIALS_MISSING: &str = "bynk.split.credentials_missing";
    pub(crate) const UNSUPPORTED_SURFACE: &str = "bynk.split.unsupported_surface";
    pub(crate) const TRIGGER_SET_UNKNOWN: &str = "bynk.split.trigger_set_unknown";
    pub(crate) const CONTRACT_BREAKING: &str = "bynk.split.contract_breaking";
    pub(crate) const CONTRACT_CALLEE_FIXED: &str = "bynk.split.contract_callee_fixed";
    pub(crate) const CONTRACT_NOT_ACCEPTED: &str = "bynk.split.contract_not_accepted";
    pub(crate) const PIN_STALE: &str = "bynk.split.pin_stale";
    pub(crate) const PINS_TOO_LARGE: &str = "bynk.split.pins_too_large";
    pub(crate) const CONTRACT_UNKNOWN: &str = "bynk.split.contract_unknown";
    pub(crate) const LOCK_UNREADABLE: &str = "bynk.split.lock_unreadable";
    pub(crate) const CRON_BOTH_VERSIONS: &str = "bynk.split.cron_both_versions";
}

/// What the checks found: refusals stop the run and none is cleared by `--yes`; warnings do not.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Findings {
    pub(crate) refusals: Vec<Entry>,
    pub(crate) warnings: Vec<Entry>,
}

impl Findings {
    pub(crate) fn refused(&self) -> bool {
        !self.refusals.is_empty()
    }

    fn refuse(&mut self, entry: Entry) {
        self.refusals.push(entry);
    }

    fn warn(&mut self, entry: Entry) {
        self.warnings.push(entry);
    }

    pub(crate) fn extend(&mut self, other: Findings) {
        self.refusals.extend(other.refusals);
        self.warnings.extend(other.warnings);
    }

    /// The codes of the refusals, in order.
    #[cfg(test)]
    pub(crate) fn refusal_codes(&self) -> Vec<&str> {
        self.refusals.iter().map(|e| e.code.as_str()).collect()
    }
}

/// Facts about the run itself, not about a Worker's versions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Run<'a> {
    /// The Worker by its deployed name, as the plan's `order` names it.
    pub(crate) worker: &'a str,
    /// `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` are set: the account reads need them.
    pub(crate) credentials: bool,
    /// Wrangler is at or above `WRANGLER_MIN`.
    pub(crate) wrangler_ok: bool,
    /// The secrets the run would set, rotate or delete on this Worker (D9).
    pub(crate) secret_changes: &'a [String],
    /// The account's secret names could not be read, so whether the run would set one is not
    /// known: refused, never passed (an unknown is a refusal).
    pub(crate) secrets_unreadable: bool,
    /// The bindings whose resource the run would create or replace.
    pub(crate) would_create: &'a [String],
    /// An agent move touches this Worker.
    pub(crate) agent_move_open: bool,
    /// The bindings named with `--accept-schema-ahead`.
    pub(crate) accepted_schema_ahead: &'a BTreeSet<String>,
    /// The migration files each D1 binding's database has applied, read from the account;
    /// a binding missing here could not be read.
    pub(crate) applied: &'a BTreeMap<String, Vec<String>>,
}

/// The Worker's state on the account.
#[derive(Debug, Clone, Copy)]
pub(crate) enum AccountState<'a> {
    /// The account has no such Worker.
    NotDeployed,
    /// Its newest deployment.
    Newest(&'a Deployment),
}

/// One Worker's two sides of a split.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sides<'a> {
    /// The stable's deploy facts as read from its version; `None` when unreadable or absent.
    pub(crate) stable: Option<&'a Facts>,
    /// The candidate's deploy facts: those the build would record (a start) or those read from
    /// its version (a promote); `None` when unreadable or absent.
    pub(crate) candidate: Option<&'a Facts>,
}

/// What a start would do for one Worker once it is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Disposition {
    /// Upload a candidate and route to it.
    WouldStart,
    /// The candidate is uploaded (recorded at 0%): route to it without uploading again (§7.1).
    WouldResume,
    /// The same candidate at another percentage: route only (§7.2).
    WouldAdjust { from: u8 },
    /// Already split at the requested percentage: nothing to do.
    Unchanged,
    /// Refused; see the findings.
    Refused,
}

/// A start's verdict for one Worker.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StartVerdict {
    pub(crate) findings: Findings,
    pub(crate) disposition: Disposition,
}

/// The §6 checks for `bynk deploy --percentage <percentage>` on one Worker, in the order the
/// track lists them, against the ledger's record, the facts and the account.
pub(crate) fn check_start(
    run: &Run<'_>,
    percentage: u8,
    declared: &Resources,
    sides: Sides<'_>,
    account: AccountState<'_>,
    ledger: Option<&SplitRecord>,
) -> StartVerdict {
    let mut findings = Findings::default();
    if !run.credentials {
        findings.refuse(
            Entry::new(
                code::CREDENTIALS_MISSING,
                "a gradual deployment reads the account first: set CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID",
            )
            .with("worker", run.worker),
        );
    }
    if !run.wrangler_ok {
        findings.refuse(
            Entry::new(
                code::WRANGLER_OLD,
                "wrangler is older than the version `bynk` needs for `versions upload` and `versions deploy`; upgrade it",
            )
            .with("worker", run.worker),
        );
    }
    if findings.refused() {
        return refused(findings);
    }
    if run.agent_move_open {
        findings.refuse(
            Entry::new(
                code::MOVE_OPEN,
                "an agent move touches this Worker: finish or cancel it before a gradual deployment",
            )
            .with("worker", run.worker),
        );
    }
    let (reconciled, found) = reconcile(run.worker, account, ledger);
    findings.extend(found);
    let disposition = match reconciled {
        Reconciled::Refused => return refused(findings),
        Reconciled::Promoted => {
            findings.refuse(promoted_stale(run.worker));
            return refused(findings);
        }
        Reconciled::Clear => Disposition::WouldStart,
        Reconciled::ResumeRoute => {
            // §7.1: a Worker recorded at 0% already has a candidate, so a different build is
            // `bynk.split.open`, never a route to the candidate uploaded earlier.
            //
            // D11(a): an entry made before any candidate was uploaded (it records what the split
            // adds to `bynk.contracts.lock`) has no build to compare: the run uploads, then routes.
            if ledger.is_some_and(SplitRecord::is_pending) {
                Disposition::WouldStart
            } else {
                same_candidate(run, ledger, sides.candidate, &mut findings);
                Disposition::WouldResume
            }
        }
        Reconciled::Open { percentage: open } => {
            same_candidate(run, ledger, sides.candidate, &mut findings);
            match open {
                p if p == percentage => Disposition::Unchanged,
                from => Disposition::WouldAdjust { from },
            }
        }
    };
    findings.extend(check_surface(run, declared, sides));
    findings.extend(check_facts(run, sides));
    let disposition = if findings.refused() {
        Disposition::Refused
    } else {
        disposition
    };
    StartVerdict {
        findings,
        disposition,
    }
}

/// The refusal of a start for a Worker whose candidate already serves alone (#5132).
pub(crate) fn promoted_stale(worker: &str) -> Entry {
    Entry::new(
        code::LEDGER_STALE,
        "the recorded candidate already serves alone at 100% (a promotion landed and was not recorded): nothing has changed; `bynk deploy --promote` records it",
    )
    .with("worker", worker)
}

fn refused(findings: Findings) -> StartVerdict {
    StartVerdict {
        findings,
        disposition: Disposition::Refused,
    }
}

/// §7.1: a different build for a Worker that already has a candidate is `bynk.split.open`. A
/// build identity on neither side to compare is an unknown, so refused too.
fn same_candidate(
    run: &Run<'_>,
    ledger: Option<&SplitRecord>,
    candidate: Option<&Facts>,
    findings: &mut Findings,
) {
    let recorded = ledger.and_then(|l| l.build.as_deref());
    let requested = candidate.and_then(|f| f.build.as_deref());
    if recorded.is_some() && recorded == requested {
        return;
    }
    let why = if recorded.is_none() || requested.is_none() {
        "this build cannot be told from the open candidate (a build identity is missing)"
    } else {
        "this build is not the open candidate"
    };
    findings.refuse(
        Entry::new(
            code::OPEN,
            format!(
                "a gradual deployment is open for this Worker and {why}: `--promote` it, `bynk revert` it, or `--percentage` again for the same build"
            ),
        )
        .with("worker", run.worker),
    );
}

/// A promote's verdict for one Worker.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PromoteVerdict {
    pub(crate) findings: Findings,
    /// The Worker has an open split that promoting would settle.
    pub(crate) promotes: bool,
}

/// The §8.1 step 2 and 3 checks for `bynk deploy --promote` on one Worker: there must be an open
/// split the ledger records and the account has (`bynk.split.none`, `unrecorded`, `ledger_stale`
/// otherwise), and with the stable leaving, the candidate's resource ids and its D1 migrations
/// against what the account has applied are judged again. The contract check over the project's
/// edges is the caller's (`check_pair`), since it needs the peers' versions.
pub(crate) fn check_promote(
    run: &Run<'_>,
    sides: Sides<'_>,
    account: AccountState<'_>,
    ledger: Option<&SplitRecord>,
) -> PromoteVerdict {
    let mut findings = Findings::default();
    if !run.credentials {
        findings.refuse(
            Entry::new(
                code::CREDENTIALS_MISSING,
                "promoting reads the account first: set CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID",
            )
            .with("worker", run.worker),
        );
        return PromoteVerdict {
            findings,
            promotes: false,
        };
    }
    let (reconciled, found) = reconcile(run.worker, account, ledger);
    findings.extend(found);
    let promotes = match reconciled {
        Reconciled::Refused => false,
        // Promoted already, its record lost: this run records it, with nothing left to judge.
        Reconciled::Promoted => true,
        Reconciled::Clear | Reconciled::ResumeRoute => {
            let why = if reconciled == Reconciled::ResumeRoute
                && ledger.is_some_and(SplitRecord::is_pending)
            {
                "this split stopped before it uploaded anything (its ledger entry records only what it adds to `bynk.contracts.lock`), so there is nothing to promote: carry it on with `--percentage`, or `bynk revert` it, which drops the record and those lock entries and changes nothing on the account"
            } else if reconciled == Reconciled::ResumeRoute {
                "the candidate is uploaded but not routed, so there is no gradual deployment to promote: route it with `--percentage`, or `bynk revert` it"
            } else {
                "no gradual deployment is open for this Worker: start one with `--percentage`"
            };
            findings.refuse(Entry::new(code::NONE, why).with("worker", run.worker));
            false
        }
        Reconciled::Open { .. } => {
            findings.extend(check_promotion_facts(run, sides));
            true
        }
    };
    let promotes = promotes && !findings.refused();
    PromoteVerdict { findings, promotes }
}
