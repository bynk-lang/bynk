//! #5157: `bynk.test.seed_after_use`, a `seed` of an agent instance a statement above it in the
//! same `case` already called.
//!
//! A seed writes the instance's stored record. Once the instance has served a call it holds state
//! loaded from that record, and a later write replaces the record under it without going through
//! the agent's queue, so the instance's held fields and what is stored no longer agree. The seed
//! belongs first, before the case touches the instance.
//!
//! The rule is syntactic and conservative: it fires only on an earlier `Agent(key)` of the same
//! agent whose key is written the same, in a statement above the seed at the case's top level. A
//! key held in a variable the case reassigns, or an instance reached through another route, is
//! not followed.

use bynk_syntax::ast::{
    Block, Expr, ExprKind, SeedStmt, Statement, expr_children, statement_exprs,
};

use bynk_syntax::error::CompileError;

/// Check one case body, pushing `bynk.test.seed_after_use` for each seed after a use.
pub(crate) fn check_seed_after_use(body: &Block, source: &str, errors: &mut Vec<CompileError>) {
    for (i, stmt) in body.statements.iter().enumerate() {
        let Statement::Seed(seed) = stmt else {
            continue;
        };
        let Some((agent, key)) = instance_of(seed, source) else {
            continue;
        };
        let used = body.statements[..i]
            .iter()
            .any(|earlier| statement_touches(earlier, &agent, &key, source));
        if used {
            errors.push(
                CompileError::new(
                    "bynk.test.seed_after_use",
                    seed.instance.span,
                    format!("`{agent}({key})` has already served a call in this case"),
                )
                .with_note(
                    "a seed replaces the stored record under an instance that has loaded its state; move the `seed` above the first use of the instance",
                ),
            );
        }
    }
}

/// The agent name and the written key of an unqualified `Agent(key)` instance.
fn instance_of(seed: &SeedStmt, source: &str) -> Option<(String, String)> {
    let ExprKind::Call { name, args, .. } = &seed.instance.kind else {
        return None;
    };
    let [key] = args.as_slice() else {
        return None;
    };
    Some((name.name.clone(), text(key, source)?.to_string()))
}

fn text<'a>(e: &Expr, source: &'a str) -> Option<&'a str> {
    source.get(e.span.start..e.span.end)
}

/// Whether a statement builds `agent(key)`: any expression in it is that instance.
fn statement_touches(stmt: &Statement, agent: &str, key: &str, source: &str) -> bool {
    let mut exprs = Vec::new();
    statement_exprs(stmt, &mut exprs);
    exprs.into_iter().any(|e| builds(e, agent, key, source))
}

fn builds(e: &Expr, agent: &str, key: &str, source: &str) -> bool {
    if let ExprKind::Call { name, args, .. } = &e.kind
        && name.name == agent
        && let [arg] = args.as_slice()
        && text(arg, source) == Some(key)
    {
        return true;
    }
    expr_children(e)
        .into_iter()
        .any(|c| builds(c, agent, key, source))
}
