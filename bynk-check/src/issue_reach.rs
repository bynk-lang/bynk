//! #3825: which bodies issue a `SignedCookie` session, themselves or through what they call.
//!
//! A route that issues a session is the one place a cross-site request can plant the attacker's own
//! (login CSRF), so it is checked before its body runs. The route need not write `Actor.issue`: a
//! function of the context may, and a service of another context may answer the cookie it issued. So
//! the question is what a body reaches, not what it says.
//!
//! Built after type checking, from the calls the checker resolved, never by name. A call can lead to
//! a unit checked later (contexts may consume each other), so each unit only records its calls here
//! and a question walks them; ask once every unit is in.

use std::collections::{BTreeSet, HashMap, HashSet};

use bynk_syntax::ast::{Block, CommonsItem, ExprId, Handler, HandlerKind, HttpMethod};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::Span;

use crate::agent_reach::body_id;
use crate::checker::{Callee, TypedCommons};
use crate::exec_plan::visit_block;

/// A `SignedCookie` actor, and the context that declares it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct IssuedActor {
    pub unit: String,
    pub actor: String,
}

/// What a body calls that can lead to an `Actor.issue`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Target {
    /// A function or method, by its [`body_id`].
    Fn(ExprId),
    /// A context's `on call` service.
    Service { unit: String, service: String },
    /// An agent's handler.
    Agent {
        unit: String,
        agent: String,
        handler: String,
    },
    /// A capability's operation. `unit` is where the call says the capability is.
    Capability {
        unit: String,
        cap: String,
        op: String,
    },
}

#[derive(Debug, Clone, Default)]
struct Body {
    /// The unit that declares it.
    unit: String,
    issues: BTreeSet<IssuedActor>,
    calls: Vec<Target>,
}

/// Every body checked so far, and the `GET` routes the warning is about.
#[derive(Debug, Clone, Default)]
pub struct IssueReach {
    /// By [`body_id`]: a function, a service or agent handler, a provider's operation.
    bodies: HashMap<ExprId, Body>,
    /// The bodies a target that is not a function runs.
    runs: HashMap<Target, Vec<ExprId>>,
    /// The `GET` routes no `SignedCookie` actor guards.
    open_gets: Vec<(Span, ExprId)>,
}

impl IssueReach {
    /// The actors `h` issues a session for, itself or through what it calls. Empty for a handler of a
    /// file that did not check: that build has failed, and what it emits is not kept.
    pub fn issued_by(&self, h: &Handler) -> BTreeSet<IssuedActor> {
        self.issued_from(body_id(&h.body))
    }

    /// Whether `h` issues a session for any actor but `actor`, one of its own context.
    pub fn issues_other_than(&self, h: &Handler, actor: &str) -> bool {
        let unit = self.bodies.get(&body_id(&h.body)).map(|b| b.unit.as_str());
        self.issued_by(h)
            .iter()
            .any(|i| i.actor != actor || Some(i.unit.as_str()) != unit)
    }

    fn issued_from(&self, body: ExprId) -> BTreeSet<IssuedActor> {
        let mut issued = BTreeSet::new();
        let mut seen = HashSet::from([body]);
        let mut todo = vec![body];
        while let Some(at) = todo.pop() {
            let Some(body) = self.bodies.get(&at) else {
                continue;
            };
            issued.extend(body.issues.iter().cloned());
            for call in &body.calls {
                todo.extend(self.runs_of(call).into_iter().filter(|s| seen.insert(*s)));
            }
        }
        issued
    }

    fn runs_of(&self, target: &Target) -> Vec<ExprId> {
        if let Target::Fn(id) = target {
            return vec![*id];
        }
        if let Some(found) = self.runs.get(target) {
            return found.clone();
        }
        // A capability brought in by `consumes U { Cap }` is called as the context's own, and
        // provided elsewhere. Any unit's provider of that name is taken: a wrong one only makes the
        // route stricter.
        let Target::Capability { cap, op, .. } = target else {
            return Vec::new();
        };
        self.runs
            .iter()
            .filter(|(t, _)| {
                matches!(t, Target::Capability { cap: c, op: o, .. } if c == cap && o == op)
            })
            .flat_map(|(_, bodies)| bodies.iter().copied())
            .collect()
    }

    /// Record one unit's bodies. `files` are all of its checked files and `callees` their resolved
    /// calls.
    pub(crate) fn extend(&mut self, files: &[&TypedCommons], callees: &HashMap<ExprId, &Callee>) {
        let actors: HashMap<_, _> = files
            .iter()
            .flat_map(|f| &f.commons.items)
            .filter_map(|i| match i {
                CommonsItem::Actor(a) => Some((a.name.name.clone(), a.clone())),
                _ => None,
            })
            .collect();
        for file in files {
            let unit = file.commons.name.joined();
            for item in &file.commons.items {
                match item {
                    CommonsItem::Fn(f) => self.record(&unit, &f.body, callees),
                    CommonsItem::Service(s) => {
                        for h in &s.handlers {
                            self.record(&unit, &h.body, callees);
                            match h.kind {
                                HandlerKind::Call => self.run(
                                    Target::Service {
                                        unit: unit.clone(),
                                        service: s.name.name.clone(),
                                    },
                                    body_id(&h.body),
                                ),
                                // A `GET` a `SignedCookie` actor guards (a sliding session that
                                // re-issues its caller's own identity) has nothing to plant: the
                                // caller already has the session.
                                HandlerKind::Http {
                                    method: HttpMethod::Get,
                                    ..
                                } if crate::actors::signed_cookie_seam_for(h, &actors)
                                    .is_none() =>
                                {
                                    self.open_gets.push((h.span, body_id(&h.body)));
                                }
                                _ => {}
                            }
                        }
                    }
                    CommonsItem::Agent(a) => {
                        for h in &a.handlers {
                            self.record(&unit, &h.body, callees);
                            if let Some(name) = &h.method_name {
                                self.run(
                                    Target::Agent {
                                        unit: unit.clone(),
                                        agent: a.name.name.clone(),
                                        handler: name.name.clone(),
                                    },
                                    body_id(&h.body),
                                );
                            }
                        }
                    }
                    CommonsItem::Provider(p) => {
                        for op in &p.ops {
                            self.record(&unit, &op.body, callees);
                            self.run(
                                Target::Capability {
                                    unit: unit.clone(),
                                    cap: p.capability.name.clone(),
                                    op: op.name.name.clone(),
                                },
                                body_id(&op.body),
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn run(&mut self, target: Target, body: ExprId) {
        self.runs.entry(target).or_default().push(body);
    }

    fn record(&mut self, unit: &str, block: &Block, callees: &HashMap<ExprId, &Callee>) {
        let mut body = Body {
            unit: unit.to_string(),
            ..Body::default()
        };
        visit_block(block, &mut |e| match callees.get(&e.id) {
            Some(Callee::SignedCookie {
                actor, issue: true, ..
            }) => {
                body.issues.insert(IssuedActor {
                    unit: unit.to_string(),
                    actor: actor.clone(),
                });
            }
            Some(
                Callee::Fn(d, _)
                | Callee::Method(d, _)
                | Callee::Static(d, _)
                | Callee::FnValue(d, _),
            ) => body.calls.push(Target::Fn(body_id(&d.body))),
            Some(Callee::Cross { unit, service }) => body.calls.push(Target::Service {
                unit: unit.clone(),
                service: service.clone(),
            }),
            Some(Callee::Agent { agent, handler }) => body.calls.push(Target::Agent {
                unit: unit.to_string(),
                agent: agent.clone(),
                handler: handler.clone(),
            }),
            Some(Callee::Capability { cap, op, .. }) => body.calls.push(Target::Capability {
                unit: unit.to_string(),
                cap: cap.clone(),
                op: op.clone(),
            }),
            Some(Callee::CrossCap { unit, cap, op, .. }) => body.calls.push(Target::Capability {
                unit: unit.clone(),
                cap: cap.clone(),
                op: op.clone(),
            }),
            _ => {}
        });
        self.bodies.insert(body_id(block), body);
    }

    /// #3825 (`bynk.actor.signed_cookie_issue_on_safe_method`, a warning): each `GET` that issues a
    /// session. A state-changing route that issues one is checked for login CSRF by fetch metadata
    /// and the service's `cors` origins, which a `GET` is outside of (a link click, a prefetch, an
    /// `<img>` all send one), so a sign-in done as a `GET` is unprotected. Steer the author to `POST`.
    pub fn safe_method_warnings(&self) -> Vec<CompileError> {
        self.open_gets
            .iter()
            .flat_map(|(route, body)| {
                self.issued_from(*body).into_iter().map(|IssuedActor { actor, .. }| {
                    CompileError::new(
                        "bynk.actor.signed_cookie_issue_on_safe_method",
                        *route,
                        format!("this `GET` route issues a `{actor}` session, so it is not checked for login CSRF"),
                    )
                    .with_note(
                        "a route that issues a session and is not a `GET` is refused when its request is cross-site (by fetch metadata, then `Origin` against the service's `cors` origins); a `GET` is outside that check, so a hostile page can make a signed-out visitor's browser sign in as someone else. Issue the session from a `POST`",
                    )
                })
            })
            .collect()
    }
}
