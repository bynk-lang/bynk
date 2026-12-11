//! #4696: a moved context's old script keeps verifying its callers' calls through the move.
//!
//! An edge key is one secret that a caller signs with and its callee verifies: `BYNK_CALL_TO_<S>` on
//! the caller, `BYNK_CALL_FROM_<S>` (two slots, either verified) on the callee. Moving a context to
//! another Worker keys its callers against the receiver, so the plan mints a new key and puts it on
//! the receiver and on each caller. The old script (the source) was not an end of that edge, and
//! kept the key the caller used to sign with. From the moment the caller's secret is rewritten,
//! until the receiver goes live, every call the caller makes is signed with the new key: it reaches
//! the source directly (before the caller is redeployed), or through the receiver's forward
//! (verbatim, signature included, until the commit), and the source answers `401`. The caller's
//! route then faults and answers `500`. Scratch measured that as about 7 of the move's 12 seconds.
//!
//! So before the move opens, and before it takes its baselines, the source gets the new key too, in
//! the slot the live key is not in ([`plan_accept_both`]). The source then verifies both keys, as
//! the runtime already does for the two slots of a rotation ([`edge_slots`](super::edge_slots)), and
//! a call signed with either reaches the handler, directly or forwarded. Only the
//! commit-to-go-live part of the window is left.
//!
//! The old key is **not** marked retiring, unlike a rotation's. It may still serve a caller of
//! another context that stays on the source (the name `BYNK_CALL_FROM_<S>` is per caller, so it
//! covers every context of the Worker), and a cancelled move leaves the caller signing with it: a
//! marker would turn into an outage when its instant passed. A dissolved source is never called
//! again, so what it holds is inert.
//!
//! Only a **dissolved** source is written: one that keeps running would be left with a second key
//! that nothing cleans up, and its own edges' rotations would meet it. Its callers keep today's
//! window.
//!
//! Nothing here runs once a move is open: a Worker of a move under way may not set a secret (D8
//! (d)), and a resumed run (or a second run after one that stopped before the move opened, whose
//! source already holds a window) writes nothing, as the receiver's own secrets are not written
//! again either.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::apply::PlanApply;
use super::edge_slots::{SlotNames, SlotState, plan_accept_both};
use super::move_apply::MoveStop;
use super::move_sets::MoveSet;
use super::provisioning::{DeployFailure, parse_secret_list};
use super::secrets::{EdgeKey, binding_set_line, context_of};
use super::{deploy_command, deployed_worker_name};

/// The directory, under the run's build output, that the scratch directories live in.
const SCRATCH: &str = ".source-keys";

/// The scratch directory a source Worker's secrets are listed from: the Worker's account name, as
/// its one `wrangler.toml` says, so wrangler addresses the Worker whether or not the build still
/// has it. Under the run's own build output (`workers_dir`), which only this run writes to, never a
/// shared temporary path (wrangler reads a `.env` and any `wrangler.json` from its directory), and
/// named for the script, which is how the fake account in the end-to-end tests finds it.
fn scratch(workers_dir: &Path, script: &str) -> Result<PathBuf, String> {
    let dir = workers_dir.join(SCRATCH).join(script);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(
        dir.join("wrangler.toml"),
        format!("name = \"{script}\"\ncompatibility_date = \"2024-01-01\"\n"),
    )
    .map_err(|e| e.to_string())?;
    Ok(dir)
}

/// What the source holds of its edge keys: this run's listing when it asked, else a listing by the
/// Worker's name. `None` when it cannot be read (a rotation is not planned from a guess).
fn listing(apply: &PlanApply<'_>, worker: &str, script: &str) -> Option<BTreeSet<String>> {
    if let Some(listed) = apply.keys.listed.get(worker) {
        return listed.clone();
    }
    let dir = scratch(apply.workers_dir, script).ok()?;
    // The script's name already carries the environment, so no `--env`.
    parse_secret_list(&apply.tools.api.secret_list(&dir, "default").ok()?)
}

/// Write the new key of each edge into the source of each move of `set`, before the move opens.
pub(crate) fn write_sources(apply: &PlanApply<'_>, set: &MoveSet) -> Result<(), MoveStop> {
    let environment = apply.opts.environment.as_str();
    for m in &set.moves {
        // The same script keeps its own key: nothing is left behind.
        if m.from_script == m.to_script || m.from_worker == m.to_worker {
            continue;
        }
        // A source that keeps running is left as it is: the extra key would stay on it with
        // nothing to clean it up, its own edges' rotations would find a state they refuse (and
        // under `--force` overwrite the key written here), and a caller of another context of it
        // still signs with the key it has. Its callers keep today's window.
        if m.old_script_built && apply.resources.contains_key(&m.from_worker) {
            continue;
        }
        let script = deployed_worker_name(environment, &m.from_script);
        let mut listed: Option<Option<BTreeSet<String>>> = None;
        for (edge, decision) in &apply.keys.edge_keys {
            let EdgeKey::Set { value, callee, .. } = decision else {
                continue;
            };
            let serves = if edge.callee_contexts.is_empty() {
                context_of(&edge.callee) == m.context
            } else {
                edge.callee_contexts.contains(&m.context)
            };
            if edge.callee != m.to_worker || !serves {
                continue;
            }
            let held = listed.get_or_insert_with(|| listing(apply, &m.from_worker, &script));
            for (slot_one_key, _) in callee {
                let Some(names) = SlotNames::of(slot_one_key) else {
                    continue;
                };
                let Some(held) = held.as_ref() else {
                    eprintln!(
                        "bynk: note: could not list `{script}`'s secrets, so its edge key `{slot_one_key}` is not rotated ahead of the move: calls to `{}` may fail from the caller's rebind until the move goes live",
                        m.context
                    );
                    continue;
                };
                let state = SlotState::from_listed(&names, false, Some(held));
                // A source with nothing to rotate holds no key for this caller: it never verified one.
                if !state.holds_any() {
                    continue;
                }
                let write = match plan_accept_both(state) {
                    Ok(write) => write,
                    Err(refusal) => {
                        eprintln!(
                            "bynk: note: `{script}`'s edge key `{slot_one_key}` is not rotated ahead of the move: {}. Calls to `{}` may fail from the caller's rebind until the move goes live.",
                            refusal.reason(),
                            m.context
                        );
                        continue;
                    }
                };
                delete_all(apply, &script, &write.deletes(&names))?;
                put_all(apply, &script, &write.puts(&names, value))?;
            }
        }
    }
    // Nothing of it is wanted afterwards: a wrangler.toml naming a script, in the run's own output.
    let _ = std::fs::remove_dir_all(apply.workers_dir.join(SCRATCH));
    Ok(())
}

fn failed(script: &str, name: &str, why: &str, environment: &str) -> MoveStop {
    MoveStop::from_failure(DeployFailure::driver(format!(
        "could not set the edge key `{name}` on `{script}` ahead of the move: {why}.\n  Nothing has been lost: the move has not opened, and the caller still signs with the key `{script}` holds. Run `{}` again.",
        deploy_command(environment)
    )))
}

fn put_all(apply: &PlanApply<'_>, script: &str, puts: &[(String, String)]) -> Result<(), MoveStop> {
    let environment = apply.opts.environment.as_str();
    let dir =
        scratch(apply.workers_dir, script).map_err(|e| failed(script, "", &e, environment))?;
    for (name, value) in puts {
        apply
            .tools
            .api
            .named_secret(&dir, "put", script, name, value)
            .map_err(|e| failed(script, name, &e.to_string(), environment))?;
        eprintln!("{}", binding_set_line(name, script, false));
    }
    Ok(())
}

fn delete_all(apply: &PlanApply<'_>, script: &str, names: &[String]) -> Result<(), MoveStop> {
    let environment = apply.opts.environment.as_str();
    let dir =
        scratch(apply.workers_dir, script).map_err(|e| failed(script, "", &e, environment))?;
    for name in names {
        apply
            .tools
            .api
            .named_secret(&dir, "delete", script, name, "")
            .map_err(|e| failed(script, name, &e.to_string(), environment))?;
        eprintln!("bynk: deleted secret `{name}` on `{script}`");
    }
    Ok(())
}
