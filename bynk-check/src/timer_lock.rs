//! #5733: an agent's timers in `bynk.schema.lock`.
//!
//! A pending timer is stored under its name and its payload, as text, so a later build must read the
//! payload back and must write the same text for the same values: a timer is stopped or put off by naming
//! it with its payload again. The lock therefore keeps the shape of every timer a class has declared.

use std::collections::HashMap;
use std::sync::Arc;

use bynk_project::schema_registry::{AgentEntry, TimerParamShape, TimerShape};
use bynk_syntax::ast::{AgentDecl, Handler, TypeDecl};
use bynk_syntax::error::CompileError;

use crate::schema_registry::{BoundaryChange, ChangeClass, ChangeKind, compare_paths, path_shapes};

type Types = HashMap<String, Arc<TypeDecl>>;

/// The shape the lock records for the timer `handler` declares.
fn timer_shape(name: &str, handler: &Handler, types: &Types) -> TimerShape {
    TimerShape {
        name: name.to_string(),
        removed: false,
        params: handler
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (ty, refinement) = crate::contract::canon_storage_type(&p.type_ref, types);
                TimerParamShape {
                    ty,
                    refinement,
                    paths: path_shapes(&p.type_ref, &format!("#{i}"), types),
                }
            })
            .collect(),
    }
}

/// The timers `agent` declares, by name.
fn declared<'a>(agent: &'a AgentDecl) -> impl Iterator<Item = (&'a str, &'a Handler)> {
    agent
        .timers()
        .filter_map(|h| Some((h.method_name.as_ref()?.name.as_str(), h)))
}

/// How a timer's live payload relates to the recorded one.
enum PayloadChange {
    /// Every pending payload reads back, and the same values are written as the same text. `refined`
    /// names the parameters whose refinement alone changed.
    Same { refined: Vec<String> },
    /// What changed, a clause for each.
    Changed(Vec<String>),
}

fn compare_payload(stored: &TimerShape, live: &TimerShape, handler: &Handler) -> PayloadChange {
    if stored.params.len() != live.params.len() {
        return PayloadChange::Changed(vec![format!(
            "it takes {} parameter(s), and took {}",
            live.params.len(),
            stored.params.len()
        )]);
    }
    let mut problems = Vec::new();
    let mut refined = Vec::new();
    let pairs = stored.params.iter().zip(&live.params);
    for (i, ((old, new), param)) in pairs.zip(&handler.params).enumerate() {
        let name = &param.name.name;
        if old == new {
            continue;
        }
        let change = compare_paths(&old.paths, &new.paths);
        // A new sum variant names no pending payload. A record field that is added, or renamed, is in
        // the text of every new payload and of no pending one.
        let mut found = change.problems;
        found.extend(change.added.iter().map(|p| format!("{p} added")));
        found.extend(change.renamed.iter().map(|p| format!("{p} renamed")));
        if found.is_empty() && change.variants.is_empty() && old.ty != new.ty {
            found.push("retyped".to_string());
        }
        if found.is_empty() {
            if old.refinement != new.refinement && change.variants.is_empty() {
                refined.push(name.clone());
            }
            continue;
        }
        // The recorded paths start at the parameter's place, since its name is not stored.
        let found = found.join(", ").replace(&format!("#{i}"), name);
        problems.push(format!("`{name}` changed ({found})"));
    }
    if problems.is_empty() {
        PayloadChange::Same { refined }
    } else {
        PayloadChange::Changed(problems)
    }
}

/// The timers the lock records for `agent` after this build, given those it recorded before.
pub(crate) fn reconcile_timers(
    agent: &AgentDecl,
    types: &Types,
    recorded: &[TimerShape],
    errors: &mut Vec<CompileError>,
) -> Vec<TimerShape> {
    let class = &agent.name.name;
    let mut next = Vec::new();
    for (name, handler) in declared(agent) {
        let live = timer_shape(name, handler, types);
        let Some(stored) = recorded.iter().find(|t| t.name == name) else {
            next.push(live);
            continue;
        };
        match compare_payload(stored, &live, handler) {
            PayloadChange::Same { refined } => {
                for param in refined {
                    errors.push(
                        CompileError::new(
                            "bynk.agent.refinement_changed",
                            handler.span,
                            format!(
                                "the refinement on `{param}`, which timer `{class}.{name}` stores, \
                                 changed; a pending timer whose payload no longer satisfies it \
                                 cannot run"
                            ),
                        )
                        .with_note(
                            "widening a refinement is safe; if this narrows it, let the pending \
                             timers run first",
                        ),
                    );
                }
                next.push(live);
            }
            PayloadChange::Changed(what) => {
                errors.push(
                    CompileError::new(
                        "bynk.timer.payload_changed",
                        handler.span,
                        format!(
                            "timer `{class}.{name}` was built with another payload: {}",
                            what.join("; ")
                        ),
                    )
                    .with_note(
                        "an instance may have one pending, stored under its name and payload; \
                         declare a timer with a new name for the new payload, and keep this one \
                         until those pending have run",
                    ),
                );
                next.push(stored.clone());
            }
        }
    }
    for stored in recorded {
        if next.iter().any(|t| t.name == stored.name) {
            continue;
        }
        if !stored.removed {
            errors.push(
                CompileError::new(
                    "bynk.timer.removed",
                    agent.name.span,
                    format!(
                        "timer `{class}.{}` is no longer declared; one still pending is dropped \
                         when it falls due",
                        stored.name
                    ),
                )
                .with_note(
                    "to run those still pending, keep the timer declared until they have, and stop \
                     scheduling it",
                ),
            );
        }
        next.push(TimerShape {
            removed: true,
            ..stored.clone()
        });
    }
    next.sort_by(|a, b| a.name.cmp(&b.name));
    next
}

/// How `agent`'s timers differ from the lock's, for the list of changes since it.
pub(crate) fn timer_change(
    (unit, agent): (&str, &AgentDecl),
    types: &Types,
    entry: &AgentEntry,
) -> Option<BoundaryChange> {
    let mut class = ChangeClass::Compatible;
    let mut parts = Vec::new();
    for (name, handler) in declared(agent) {
        let live = timer_shape(name, handler, types);
        match entry.timers.iter().find(|t| t.name == name) {
            None => parts.push(format!("timer `{name}` added")),
            Some(stored) => {
                if let PayloadChange::Changed(what) = compare_payload(stored, &live, handler) {
                    class = ChangeClass::Breaking;
                    parts.push(format!("timer `{name}`: {}", what.join("; ")));
                } else if stored.removed {
                    parts.push(format!("timer `{name}` added again"));
                }
            }
        }
    }
    for stored in entry.timers.iter().filter(|t| !t.removed) {
        if !declared(agent).any(|(n, _)| n == stored.name) {
            parts.push(format!("timer `{}` removed", stored.name));
        }
    }
    (!parts.is_empty()).then(|| BoundaryChange {
        kind: ChangeKind::Agent,
        unit: unit.to_string(),
        name: agent.name.name.clone(),
        class,
        locked_version: entry.version,
        detail: parts.join("; "),
        unparsed_file: None,
    })
}
