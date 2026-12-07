//! #5157: checking a `seed <instance> raw <json>` statement in a test `case`.
//!
//! A seed writes the stored record of one agent instance before the case first touches it, so a
//! test can start from a record an earlier build wrote. It is a test statement
//! (`bynk.test.seed_outside_case`), it writes into one instance, `Agent(key)`
//! (`bynk.test.seed_not_an_instance`), and what it writes is a `String` of JSON. The instance's
//! first call loads the record through the real `loadState`; nothing here loads it.

use super::calls::check_arg;
use super::*;

/// Check a statement only a test `case` has: `advance` and `seed`. Both are refused outside a case
/// (`bynk.test.advance_outside_case`, `bynk.test.seed_outside_case`).
pub(super) fn check_test_statement(stmt: &Statement, ctx: &mut Ctx) {
    match stmt {
        Statement::Advance(a) => super::check_advance(a, ctx),
        Statement::Seed(s) => check_seed(s, ctx),
        _ => {}
    }
}

/// Check one `seed` statement.
fn check_seed(s: &SeedStmt, ctx: &mut Ctx) {
    let tys = ctx.tys;
    if !ctx.in_test_body {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_outside_case",
                s.keyword,
                "`seed` is only valid inside a `case` body",
            )
            .with_note(
                "a seed prepares the storage a test case starts from; production code has no case to seed for",
            ),
        );
    }
    // The instance is `Agent(key)`: an agent class applied to its key. Checked as the expression
    // it is, so the key is typed and an unknown agent reads as an unknown name.
    let names_agent = matches!(&s.instance.kind, ExprKind::Call { name, .. }
        if ctx.input.agents.contains_key(&name.name));
    let instance = type_of(&s.instance, None, ctx);
    if !names_agent && instance.is_some() {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_not_an_instance",
                s.instance.span,
                "`seed` writes into one agent instance, written `Agent(key)`",
            )
            .with_note("name the agent class and the key of the instance to seed, as in `seed Cart(\"a\") raw \"{…}\"`"),
        );
    }
    match &s.body {
        SeedBody::Raw { json, .. } => {
            let string = tys.intern(Ty::Base(BaseType::String));
            check_arg(json, string, "the `seed … raw` record", ctx);
        }
    }
}
