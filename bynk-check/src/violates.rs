//! #4035: the name of an `expect <call> violates <name>` claim, resolved against the agents the
//! suite reaches.
//!
//! A claim names an invariant or a transition of an agent, or an `@unique` constraint by its
//! field and key (`customers.email`). The runtime matches the fault's own `invariant` name (or
//! `Agent.invariant`), so the compiler's job is to refuse a name nothing can ever raise
//! (`bynk.expect.unknown_invariant`) and a bare name two agents both declare
//! (`bynk.expect.ambiguous_invariant`), and to keep the claim to the tiers where a fault is a
//! throw (`bynk.test.violates_needs_in_process`).
//!
//! #5274: it may also name a function's `requires` clause. A bare name is first a `requires` of
//! the function the claim's own call is (`expect fakeCharge("o1", 0) violates a_charge_is_positive`),
//! then an agent's refusal as before, and a name that is both is ambiguous. `fn.clause` names a
//! precondition breached deeper in the call chain, as `Agent.invariant` does. An `ensures` clause is
//! never claimable (`bynk.expect.postcondition_not_claimable`): a postcondition breach is a bug in
//! the function, not behaviour a test asserts.

use bynk_syntax::ast::{
    AgentDecl, Block, Case, ExprKind, FaultsExpr, FnDecl, FnName, Ident, TestTier,
};
use bynk_syntax::error::CompileError;

use std::collections::HashMap;

use crate::symbols::UnitTable;

/// One refusal an agent can raise: the agent and the name the fault carries.
struct Refusal<'a> {
    agent: &'a str,
    name: String,
}

/// Every refusal `agent` can raise: its invariants, its transitions and its `@unique` fields.
fn refusals(agent: &AgentDecl) -> Vec<Refusal<'_>> {
    let mut out: Vec<Refusal<'_>> = Vec::new();
    out.extend(agent.invariants.iter().map(|i| Refusal {
        agent: &agent.name.name,
        name: i.name.name.clone(),
    }));
    out.extend(agent.transitions.iter().map(|t| Refusal {
        agent: &agent.name.name,
        name: t.name.name.clone(),
    }));
    for f in &agent.store_fields {
        for an in f.annotations.iter().filter(|an| an.name.name == "unique") {
            for arg in &an.args {
                if let ExprKind::Ident(by) = &arg.value.kind {
                    out.push(Refusal {
                        agent: &agent.name.name,
                        name: format!("{}.{}", f.name.name, by.name),
                    });
                }
            }
        }
    }
    out
}

/// The claims of `case` that name a refusal, at any depth.
fn violates_claims(block: &Block) -> Vec<&FaultsExpr> {
    fn collect<'a>(e: &'a bynk_syntax::ast::Expr, out: &mut Vec<&'a FaultsExpr>) {
        if let ExprKind::Faults(f) = &e.kind
            && f.violates.is_some()
        {
            out.push(f);
        }
        for c in bynk_syntax::ast::expr_children(e) {
            collect(c, out);
        }
    }
    let mut exprs = Vec::new();
    for s in &block.statements {
        bynk_syntax::ast::statement_exprs(s, &mut exprs);
    }
    exprs.push(&block.tail);
    let mut out = Vec::new();
    for e in exprs {
        collect(e, &mut out);
    }
    out
}

/// The agents the suite reaches: those of its target and participants, ordered by name.
fn reachable<'a>(tables: &[&'a UnitTable]) -> Vec<&'a AgentDecl> {
    let mut agents: Vec<&AgentDecl> = tables
        .iter()
        .flat_map(|t| t.agents.values().map(|a| a.as_ref()))
        .collect();
    agents.sort_by(|a, b| a.name.name.cmp(&b.name.name));
    agents.dedup_by(|a, b| a.name.name == b.name.name);
    agents
}

/// The free functions the suite can reach: those of its target and participants, and of the
/// commons they `uses`, ordered by name.
fn reachable_fns<'a>(
    roots: &[String],
    unit_tables: &'a HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
) -> Vec<&'a FnDecl> {
    let mut units: Vec<&String> = Vec::new();
    for r in roots {
        units.push(r);
        units.extend(unit_uses.get(r).into_iter().flatten());
    }
    let mut fns: Vec<&FnDecl> = units
        .into_iter()
        .filter_map(|u| unit_tables.get(u))
        .flat_map(|t| t.fns.values().map(|f| f.as_ref()))
        .filter(|f| matches!(f.name, FnName::Free(_)))
        .collect();
    // Two free functions may share a name (the target's and a commons it `uses`), and each keeps
    // its clauses; only the same declaration reached twice is collapsed.
    fns.sort_by_key(|a| (a.name.display(), std::ptr::from_ref(*a) as usize));
    fns.dedup_by(|a, b| std::ptr::eq(*a, *b));
    fns
}

/// Which clauses of the functions in `fns` a claim path names, as `(function, clause)`: a bare
/// `clause` of the function `direct` (the claim's own call), or `fn.clause` of any of them.
fn clause_matches<'a>(
    path: &[Ident],
    direct: Option<&str>,
    fns: &[&'a FnDecl],
    clauses: impl Fn(&FnDecl) -> &[bynk_syntax::ast::Contract],
) -> Vec<(&'a str, &'a str)> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    let named = |f: &'a FnDecl, clause: &str| -> Option<(&'a str, &'a str)> {
        let FnName::Free(n) = &f.name else {
            return None;
        };
        clauses(f)
            .iter()
            .find(|c| c.name.name == clause)
            .map(|c| (n.name.as_str(), c.name.name.as_str()))
    };
    match path {
        [clause] => {
            if let Some(d) = direct {
                out.extend(
                    fns.iter()
                        .filter(|f| matches!(&f.name, FnName::Free(n) if n.name == d))
                        .filter_map(|f| named(f, &clause.name)),
                );
            }
        }
        [func, clause] => out.extend(
            fns.iter()
                .filter(|f| matches!(&f.name, FnName::Free(n) if n.name == func.name))
                .filter_map(|f| named(f, &clause.name)),
        ),
        _ => {}
    }
    out
}

/// The function the claim's own call is, when it is a call to a plain function by name.
fn direct_callee(claim: &FaultsExpr) -> Option<&str> {
    match &claim.call.kind {
        ExprKind::Call { name, .. } => Some(name.name.as_str()),
        _ => None,
    }
}

/// Resolve `path` against `known`: the agents that declare it, by bare name (`name`,
/// `field.index`) or qualified (`Agent.name`, `Agent.field.index`).
fn declaring_agents<'a>(path: &[Ident], known: &[Refusal<'a>]) -> Vec<&'a str> {
    let full = path
        .iter()
        .map(|i| i.name.as_str())
        .collect::<Vec<_>>()
        .join(".");
    let mut agents: Vec<&str> = known
        .iter()
        .filter(|r| r.name == full || format!("{}.{}", r.agent, r.name) == full)
        .map(|r| r.agent)
        .collect();
    agents.sort_unstable();
    agents.dedup();
    agents
}

/// Report a `violates` claim naming nothing the suite reaches, naming two things, or naming a
/// postcondition.
pub(crate) fn check_violates_names(
    case: &Case,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    roots: &[String],
    errors: &mut Vec<CompileError>,
) {
    let tables: Vec<&UnitTable> = roots.iter().filter_map(|r| unit_tables.get(r)).collect();
    let claims = violates_claims(&case.body);
    if claims.is_empty() {
        return;
    }
    let agents = reachable(&tables);
    let known: Vec<Refusal<'_>> = agents.iter().flat_map(|a| refusals(a)).collect();
    let fns = reachable_fns(roots, unit_tables, unit_uses);
    for claim in claims {
        let Some(path) = &claim.violates else {
            continue;
        };
        let (Some(first), Some(last)) = (path.first(), path.last()) else {
            continue;
        };
        let span = first.span.merge(last.span);
        let shown = path
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>()
            .join(".");
        let direct = direct_callee(claim);
        let by_agent = declaring_agents(path, &known);
        let by_precondition = clause_matches(path, direct, &fns, |f| &f.requires);
        let mut matches: Vec<String> = by_agent.iter().map(|a| format!("agent {a}")).collect();
        matches.extend(
            by_precondition
                .iter()
                .map(|(f, c)| format!("`requires {c}` of function {f}")),
        );
        // A pure call can only raise a precondition: an agent's refusal needs an effectful call,
        // as `faults` always did, so the claim could never hold.
        if let (true, true, Some(callee)) =
            (by_precondition.is_empty(), by_agent.len() == 1, direct)
        {
            let pure_fn = fns.iter().find(|f| {
                matches!(&f.name, FnName::Free(n) if n.name == callee)
                    && !matches!(f.return_type, bynk_syntax::ast::TypeRef::Effect(..))
            });
            if pure_fn.is_some() {
                errors.push(
                    CompileError::new(
                        "bynk.expect.faults_not_effect",
                        claim.call.span,
                        format!("`{shown}` is an agent's refusal, which only an effectful call can raise, but `{callee}` is a pure function"),
                    )
                    .with_note("a pure call can only violate one of its own `requires` clauses; `violates` on an agent rule needs a call to the agent or a service that commits"),
                );
                continue;
            }
        }
        match matches.len() {
            1 => {}
            0 => {
                let post = clause_matches(path, direct, &fns, |f| &f.ensures);
                if let Some((f, c)) = post.first() {
                    errors.push(
                        CompileError::new(
                            "bynk.expect.postcondition_not_claimable",
                            span,
                            format!("`{shown}` is the postcondition `ensures {c}` of function {f}, and a postcondition cannot be claimed"),
                        )
                        .with_note("an `ensures` breach is a bug in the function, never behaviour a test asserts: claim a `requires` clause instead, or call the function with arguments that satisfy it and `expect` its result"),
                    );
                    continue;
                }
                let mut names: Vec<String> = known
                    .iter()
                    .map(|r| format!("{}.{}", r.agent, r.name))
                    .collect();
                names.dedup();
                names.extend(fns.iter().filter_map(|f| {
                    let FnName::Free(n) = &f.name else {
                        return None;
                    };
                    (!f.requires.is_empty()).then(|| {
                        f.requires
                            .iter()
                            .map(|c| format!("{}.{}", n.name, c.name.name))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                }));
                let listing = if names.is_empty() {
                    "the agents and functions this suite reaches declare no invariant, transition, `@unique` constraint or `requires` clause".to_string()
                } else {
                    format!("reachable: {}", names.join(", "))
                };
                errors.push(
                    CompileError::new(
                        "bynk.expect.unknown_invariant",
                        span,
                        format!("`{shown}` is not a `requires` clause of a function, nor an invariant, transition or `@unique` constraint of an agent, this suite reaches"),
                    )
                    .with_note(listing)
                    .with_note("a bare name is a `requires` of the function the claim calls directly or a refusal of an agent; `fn.clause` names a precondition breached deeper in the call chain"),
                );
            }
            _ => errors.push(
                CompileError::new(
                    "bynk.expect.ambiguous_invariant",
                    span,
                    format!("`{shown}` is declared more than once: {}", matches.join(", ")),
                )
                .with_note(match (by_agent.first(), by_precondition.first()) {
                    (Some(a), _) if by_agent.len() > 1 || by_precondition.is_empty() => {
                        format!("qualify it with its agent: `violates {a}.{shown}`")
                    }
                    (_, Some((f, _))) => format!(
                        "qualify the precondition with its function: `violates {f}.{shown}`, or the agent refusal with its agent"
                    ),
                    _ => "qualify it".to_string(),
                }),
            ),
        }
    }
}

/// `violates` observes a call throwing, which only an in-process call does.
pub(crate) fn check_violates_tier(case: &Case, tier: TestTier, errors: &mut Vec<CompileError>) {
    if tier != TestTier::System {
        return;
    }
    if let Some(path) = violates_claims(&case.body)
        .iter()
        .find_map(|c| c.violates.as_ref())
    {
        let span = path.first().map_or(case.name_span, |i| i.span);
        errors.push(
            CompileError::new(
                "bynk.test.violates_needs_in_process",
                span,
                format!(
                    "case `\"{}\"` claims a refusal with `violates`, but is a `system`-tier case",
                    case.name
                ),
            )
            .with_note(
                "at `system` a refused commit reaches the case as a `500` with no payload, not a throw; claim it at `unit` or `integration`",
            ),
        );
    }
}
