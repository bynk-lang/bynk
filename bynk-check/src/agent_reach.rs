//! #5697 and #5698: what calling an agent asks of a caller's `deps`, through every agent handler and
//! every function between the two.
//!
//! A caller does not name an agent's capabilities (ADR 1265); the emitter widens its `deps` type
//! instead. An agent handler, or a function that names an agent in its `given`, passes its `deps`
//! on to the agents it calls, so its own caller has to supply what those need too. The summary is
//! a fixed point over a unit's bodies, so two agents or functions that call each other need no
//! order.
//!
//! Built after type checking, from the calls the checker resolved (`Callee::Agent`, `Callee::Fn`
//! and `Callee::FnValue`), never by name. An agent, and a function that calls one, is called only
//! from its own context, so a unit's files are all it takes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use bynk_syntax::ast::{Block, CapRef, CommonsItem, ExprId, FnDecl, FnName, Handler, ProviderDecl};
use bynk_syntax::error::{Applicability, CompileError};
use bynk_syntax::span::Span;

use crate::checker::timers::TimerOp;
use crate::checker::{Callee, TypedCommons};
use crate::exec_plan::visit_block;
use crate::symbols::UnitTable;

/// The `[unstable] allow` entry that lets a function name an agent in its `given` (#5698). Built in:
/// no unit exports it.
pub const GATE: &str = "bynk.given.agents";

/// What every agent handler and every agent-calling function checked so far asks of its caller, by
/// `body_id`.
#[derive(Debug, Clone, Default)]
pub struct AgentReach {
    bodies: HashMap<ExprId, Reach>,
    /// The agents each function names in its `given`; the rest of the clause is capabilities.
    named: HashMap<ExprId, BTreeSet<String>>,
}

/// What one body asks of its `deps` for the agents it reaches.
#[derive(Debug, Clone, Default)]
struct Reach {
    /// The capabilities, by `deps` key. An agent handler's own `given` is among them.
    needs: BTreeMap<String, CapRef>,
    /// It constructs an agent, or calls a function that does.
    constructs: bool,
    /// An agent handler it calls may call another context's service, so `deps` carries the means:
    /// for a handler itself, that it does, or that it constructs an agent.
    crosses: bool,
}

/// A body's identity: its tail expression's id, which the parser allots once in a build.
pub(crate) fn body_id(body: &Block) -> ExprId {
    body.tail.id
}

impl AgentReach {
    /// What calling agent handler `h` needs in `deps`: what `h` declares, in its order, then
    /// what only the agents it reaches declare, by name.
    pub fn call_needs(&self, h: &Handler) -> Vec<CapRef> {
        let mut out = h.given.clone();
        for (key, cap) in self.needs(&h.body) {
            if !h.given.iter().any(|g| g.key() == key) {
                out.push(cap.clone());
            }
        }
        out
    }

    /// The capabilities the agents `f` reaches need, which its callers hand on in `deps`.
    pub fn fn_agent_needs(&self, f: &FnDecl) -> impl Iterator<Item = &CapRef> {
        self.needs(&f.body).map(|(_, cap)| cap)
    }

    /// Whether `f` constructs one of its context's agents, itself or through a function it calls.
    pub fn fn_constructs_agent(&self, f: &FnDecl) -> bool {
        self.bodies
            .get(&body_id(&f.body))
            .is_some_and(|r| r.constructs)
    }

    /// Whether an agent that `f` reaches may call another context's service through `f`'s `deps`.
    pub fn fn_crosses(&self, f: &FnDecl) -> bool {
        self.bodies
            .get(&body_id(&f.body))
            .is_some_and(|r| r.crosses)
    }

    /// The capabilities `f` names in its `given`, without the agents.
    pub fn fn_capabilities<'f>(&self, f: &'f FnDecl) -> impl Iterator<Item = &'f CapRef> {
        let agents = self.named.get(&body_id(&f.body));
        f.given.iter().filter(move |g| {
            g.prefix().is_some() || !agents.is_some_and(|agents| agents.contains(g.key()))
        })
    }

    fn needs(&self, body: &Block) -> impl Iterator<Item = (&String, &CapRef)> {
        self.bodies
            .get(&body_id(body))
            .into_iter()
            .flat_map(|r| &r.needs)
    }

    /// Add one unit's agents and functions, and report each provider that calls a function whose
    /// agents need a capability the provider does not declare. `files` are all of the unit's checked files, and
    /// `callees` their resolved calls: a body may call one that a sibling file declares.
    pub(crate) fn extend(
        &mut self,
        files: &[&TypedCommons],
        callees: &HashMap<ExprId, &Callee>,
    ) -> Vec<CompileError> {
        for file in files {
            self.named
                .extend(file.given_agents.iter().map(|(id, a)| (*id, a.clone())));
        }
        let items = || files.iter().flat_map(|f| &f.commons.items);
        let handlers: Vec<(&str, &Handler)> = items()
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
        // Only a function that names an agent reaches one, since it also names those that the
        // functions it calls do.
        let fns = items().filter_map(|i| match i {
            CommonsItem::Fn(f) if self.named.contains_key(&body_id(&f.body)) => Some(&f.body),
            _ => None,
        });
        let own_given = handlers
            .iter()
            .map(|(_, h)| (&h.body, h.given.as_slice(), true));
        let mut calls: Vec<(ExprId, bool, Vec<Edge>)> = Vec::new();
        for (body, given, is_handler) in own_given.chain(fns.map(|b| (b, [].as_slice(), false))) {
            let mut edges = Vec::new();
            let mut reach = Reach {
                needs: given
                    .iter()
                    .map(|c| (c.key().to_string(), c.clone()))
                    .collect(),
                ..Reach::default()
            };
            visit_block(body, &mut |e| match callees.get(&e.id) {
                Some(Callee::AgentInit(_)) => reach.constructs = true,
                Some(Callee::Cross { .. }) => reach.crosses = true,
                Some(Callee::Agent { agent, handler }) => {
                    if let Some(id) = by_name.get(&(agent.as_str(), handler.as_str())) {
                        edges.push(Edge {
                            to: *id,
                            is_fn: false,
                        });
                    }
                }
                // #5733: on `bundle` a timer runs on the `deps` of the call that scheduled it.
                Some(Callee::AgentTimer { agent, timer, op }) if *op != TimerOp::Cancel => {
                    if let Some(id) = by_name.get(&(agent.as_str(), timer.as_str())) {
                        edges.push(Edge {
                            to: *id,
                            is_fn: false,
                        });
                    }
                }
                Some(Callee::Fn(f, _) | Callee::FnValue(f, _)) => edges.push(Edge {
                    to: body_id(&f.body),
                    is_fn: true,
                }),
                _ => {}
            });
            reach.crosses |= is_handler && reach.constructs;
            self.bodies.insert(body_id(body), reach);
            calls.push((body_id(body), is_handler, edges));
        }
        // Each round only adds, from a finite set of capabilities, so this ends.
        loop {
            let mut grew = false;
            for (caller, is_handler, edges) in &calls {
                for edge in edges {
                    let Some(callee) = self.bodies.get(&edge.to).cloned() else {
                        continue;
                    };
                    let own = self.bodies.entry(*caller).or_default();
                    // An agent called runs its own constructions; a function runs in its caller.
                    if edge.is_fn && callee.constructs && !own.constructs {
                        own.constructs = true;
                        grew = true;
                    }
                    let crosses = callee.crosses || (*is_handler && own.constructs);
                    if crosses && !own.crosses {
                        own.crosses = true;
                        grew = true;
                    }
                    for (key, cap) in callee.needs {
                        own.needs.entry(key).or_insert_with(|| {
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
        items()
            .filter_map(|i| match i {
                CommonsItem::Provider(p) => Some(p),
                _ => None,
            })
            .flat_map(|p| self.provider_errors(p, callees))
            .collect()
    }

    /// `bynk.provider.agent_call_undeclared_capability` for each function `provider` calls whose
    /// agents need a capability the provider's `given` leaves out. The provider's own agent calls are checked with
    /// its declaration.
    fn provider_errors(
        &self,
        provider: &ProviderDecl,
        callees: &HashMap<ExprId, &Callee>,
    ) -> Vec<CompileError> {
        let mut errors = Vec::new();
        for op in &provider.ops {
            visit_block(&op.body, &mut |e| {
                let Some(Callee::Fn(f, _) | Callee::FnValue(f, _)) = callees.get(&e.id) else {
                    return;
                };
                for need in self.fn_agent_needs(f) {
                    if provider.given.iter().any(|g| g.key() == need.key()) {
                        continue;
                    }
                    let FnName::Free(name) = &f.name else {
                        continue;
                    };
                    errors.push(provider_needs(
                        provider,
                        need,
                        &format!("an agent that function `{}` calls", name.name),
                        e.span,
                        None,
                    ));
                }
            });
        }
        errors
    }
}

/// #5698: an agent's name written where a type or a capability goes fails as an unknown one; say
/// what the name is, and where it belongs. Only a context's plain functions take an agent in
/// `given` ([`check_given_fns`](crate::context_checks)), so an entry refused elsewhere is dropped.
pub(crate) fn explain_agent_names(
    errors: Vec<CompileError>,
    table: Option<&UnitTable>,
) -> Vec<CompileError> {
    let Some(table) = table.filter(|t| !t.agents.is_empty()) else {
        return errors;
    };
    errors
        .into_iter()
        .map(|e| {
            let name = e.message.split('`').nth(1).unwrap_or_default();
            if !table.agents.contains_key(name) {
                return e;
            }
            match e.category {
                "bynk.resolve.unknown_type" => {
                    let note = format!(
                        "`{name}` is an agent, not a type: a function is passed its key, names it in `given {name}`, and calls `{name}(key)`"
                    );
                    e.with_note(note)
                }
                "bynk.given.unknown_capability" => CompileError::new(
                    e.category,
                    e.span,
                    format!("`{name}` is an agent, which only a function names in `given`"),
                )
                .with_note(format!(
                    "a handler or a provider calls any agent of its context, or a function that does, without naming it: remove `{name}` from the clause"
                )),
                _ => e,
            }
        })
        .collect()
}

/// A call from one body to another.
struct Edge {
    to: ExprId,
    is_fn: bool,
}

/// `bynk.provider.agent_call_undeclared_capability`: the call at `at`, in one of `provider`'s ops,
/// reaches an agent handler that needs `need`, which the provider does not declare. `who` is what
/// needs it, and `via` says how it is reached.
pub(crate) fn provider_needs(
    provider: &ProviderDecl,
    need: &CapRef,
    who: &str,
    at: Span,
    via: Option<String>,
) -> CompileError {
    let key = need.key();
    // As the agent handler's `given` spells it: a cross-context entry keeps its prefix.
    let written = match need.prefix() {
        Some(prefix) => format!("{prefix}.{key}"),
        None => key.to_string(),
    };
    let mut err = CompileError::new(
        "bynk.provider.agent_call_undeclared_capability",
        at,
        format!(
            "{who} needs `{written}`, but provider `{}` does not list it in `given`",
            provider.provider_name.name
        ),
    );
    if let Some(via) = via {
        err = err.with_note(format!("{via} `given {written}`"));
    }
    err = err.with_note(format!(
        "a provider hands an agent handler only the capabilities in its own `given`; add `{written}` to the provider's `given` clause"
    ));
    // The clause lives on the `provides` line, so the fix is offered only when it already has
    // entries (v0.26). Not for a cross-context entry: its prefix may be an alias that only the
    // agent's own file declares.
    if let Some(last) = provider.given.last()
        && !need.is_cross_context()
    {
        err = err.with_suggestion(
            format!("add `{written}` to the `given` clause"),
            vec![(
                Span::new(last.span.end, last.span.end),
                format!(", {written}"),
            )],
            Applicability::MachineApplicable,
        );
    }
    err
}
