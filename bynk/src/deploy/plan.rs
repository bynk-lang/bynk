//! `bynk deploy`'s plan/apply flow, as seven concerns:
//!
//! - `run.rs` — the run: the options, `run` and `deploy`, and the helpers that select and record.
//! - `model.rs` — the plan: its types and derivation, its report, and the confirmations.
//! - `keys.rs` — the managed and edge keys a run decides.
//! - `skew.rs` — the contract-skew policy and its refusals.
//! - `messages.rs` — the messages a run prints as it goes.
//! - `report.rs` — the `refusals` and `warnings` entries of the JSON plan (#3797).
//! - `splits.rs` — the gradual deployments a plan shows (#5127).
//! - `split_plan.rs` — the plan of `--percentage`: what it would do to each Worker (#5130).
//!
//! This parent only declares them and re-exports what the rest of `deploy` names.

// The moved bodies name this module as `super::on_account`, as they did before the split.
use super::on_account;

mod keys;
mod messages;
mod model;
pub(crate) mod refusals;
mod report;
mod run;
mod shared;
mod skew;
mod split_edges;
mod split_plan;
pub(crate) use split_plan::{secrets_missing, worker_secret_names};
mod split_promote;
mod splits;
pub(crate) use splits::PlanSplit;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use keys::{
    ManagedKeys, end_presence, first_deploys, foreign_worker_warnings, interrupted_rotation_hint,
    taken_name_warnings,
};
pub use messages::preflight_failure_message;
pub(crate) use messages::{
    absent_dependencies_refusal, deploying_notice, event_guard_stale_warning,
    event_publishers_pre_cutover_forced_note, event_publishers_pre_cutover_refusal,
    event_subscribers_forced_note, event_subscribers_not_ready_refusal,
    foreign_binding_maybe_set_notice, preflight_refusal, stopped_report, unrecorded_deploy_failure,
};
pub(super) use model::print_plan;
pub(crate) use model::{
    ContextPlan, FREE_PLAN_EVENT_LIMIT, GroupNames, Plan, requires_interactive_confirmation,
    unrecordable_in_ci,
};
pub(crate) use report::{Entry, Stop, code, refused_report};
// What `deploy`'s own tests and the sibling test modules reach through `use plan::*`.
#[cfg(test)]
pub(crate) use keys::unknown_edge_key_notice;
#[cfg(test)]
pub(crate) use messages::foreign_binding_refusal;
#[cfg(test)]
pub(crate) use model::kv_unchecked_note;
#[cfg(test)]
pub(crate) use model::{derive_plan, plan_report};
#[cfg(test)]
pub(crate) use run::REFUSED;
pub use run::{DeployFormat, DeployOptions, run};
pub(crate) use run::{
    conflicting_env_passthrough, rebuild, record_pushed_contracts, record_pushed_tombstones,
};
pub(crate) use skew::{
    accepted_skew_notice, contract_skew_entry, contract_skew_refusal, partition_accepted,
    record_accepted, report_callee_skews, shapes_to_accept, unrecorded_caller_warning,
    unused_accepted, unused_accepted_notice,
};
#[cfg(test)]
pub(crate) use skew::{callee_contract_skew_refusal, orphaned_caller_skew_refusal};
pub(crate) use split_plan::members as hosted_contexts;
