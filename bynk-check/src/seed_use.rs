//! #5157: `bynk.test.seed_after_use`, a `seed` of an agent instance a statement above it in the
//! same `case` already called.
//!
//! A seed writes the instance's stored record. Once the instance has served a call it holds state
//! loaded from that record, and a later write replaces the record under it without going through
//! the agent's queue, so the instance's held fields and what is stored no longer agree. The seed
//! belongs first, before the case touches the instance.
//!
//! The rule is syntactic and conservative: it fires only on an earlier `Agent(key)` of the same
//! agent whose key is written the same, in a statement above the seed at the case's top level. An
//! earlier seed's own instance is not a use (building it loads nothing), and a key that is a bare
//! name stops matching at a `let` that rebinds the name. An instance reached through another
//! route is not followed.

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
        // A key that is a bare name means what its latest binding says: a `let` that rebinds it ends
        // the uses before it.
        let from = if key.chars().all(|c| c.is_alphanumeric() || c == '_') {
            body.statements[..i]
                .iter()
                .rposition(|st| {
                    matches!(st, Statement::Let(l) | Statement::EffectLet(l) if l.name.name == key)
                })
                .map_or(0, |r| r + 1)
        } else {
            0
        };
        let used = body.statements[from..i]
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
    // An earlier `seed` writes a record and loads nothing, so its instance has served no call.
    if matches!(stmt, Statement::Seed(_)) {
        return false;
    }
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
