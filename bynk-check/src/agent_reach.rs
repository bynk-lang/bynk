//! #5697: the capabilities each agent handler needs in the `deps` it is handed: its own `given`,
//! and those of every agent handler it calls, however many calls away.
//!
//! A caller does not name an agent's capabilities (ADR 1265); the emitter widens its `deps` type
//! instead. An agent handler passes its `deps` on to the agents it calls, so its caller has to
//! supply what those need too. The summary is a fixed point over a unit's agent handlers, so two
//! agents that call each other need no order.
//!
//! Built after type checking, from the calls the checker resolved (`Callee::Agent`), never by
//! name. An agent is called only from its own context, so a unit's files are all it takes.

use std::collections::{BTreeMap, HashMap};

use bynk_syntax::ast::{Block, CapRef, CommonsItem, ExprId, Handler};

use crate::checker::{Callee, TypedCommons};
use crate::exec_plan::visit_block;

/// The capabilities of every agent handler checked so far, by [`body_id`] and then by the
/// capability's `deps` key.
#[derive(Debug, Clone, Default)]
pub struct AgentReach {
    handlers: HashMap<ExprId, BTreeMap<String, CapRef>>,
}

/// A body's identity: its tail expression's id, which the parser allots once in a build.
fn body_id(body: &Block) -> ExprId {
    body.tail.id
}

impl AgentReach {
    /// What calling agent handler `h` needs in `deps`: what `h` declares, in its order, then
    /// what only the agents it calls declare, by name.
    pub fn handler_needs(&self, h: &Handler) -> Vec<CapRef> {
        let mut out = h.given.clone();
        for (key, cap) in self.handlers.get(&body_id(&h.body)).into_iter().flatten() {
            if !h.given.iter().any(|g| g.key() == key) {
                out.push(cap.clone());
            }
        }
        out
    }

    /// Add one unit's agents. `files` are all of the unit's checked files, and `callees` their
    /// resolved calls: an agent may call one that a sibling file declares.
    pub(crate) fn extend(&mut self, files: &[&TypedCommons], callees: &HashMap<ExprId, &Callee>) {
        let handlers: Vec<(&str, &Handler)> = files
            .iter()
            .flat_map(|f| &f.commons.items)
            .filter_map(CommonsItem::as_agent)
            .flat_map(|a| a.handlers.iter().map(|h| (a.name.name.as_str(), h)))
            .collect();
        let by_name: HashMap<(&str, &str), ExprId> = handlers
            .iter()
            .filter_map(|(agent, h)| {
                Some((
                    (*agent, h.method_name.as_ref()?.name.as_str()),
                    body_id(&h.body),
                ))
            })
            .collect();
        let mut calls: Vec<(ExprId, Vec<ExprId>)> = Vec::new();
        for (_, h) in &handlers {
            self.handlers.insert(
                body_id(&h.body),
                h.given
                    .iter()
                    .map(|c| (c.key().to_string(), c.clone()))
                    .collect(),
            );
            let mut called = Vec::new();
            visit_block(&h.body, &mut |e| {
                if let Some(Callee::Agent { agent, handler }) = callees.get(&e.id)
                    && let Some(id) = by_name.get(&(agent.as_str(), handler.as_str()))
                {
                    called.push(*id);
                }
            });
            calls.push((body_id(&h.body), called));
        }
        // Each round only adds, from a finite set of capabilities, so this ends.
        loop {
            let mut grew = false;
            for (caller, called) in &calls {
                for callee in called {
                    let needs = self.handlers[callee].clone();
                    let own = self.handlers.entry(*caller).or_default();
                    for (key, cap) in needs {
                        own.entry(key).or_insert_with(|| {
                            grew = true;
                            cap
                        });
                    }
                }
            }
            if !grew {
                break;
            }
        }
    }
}
