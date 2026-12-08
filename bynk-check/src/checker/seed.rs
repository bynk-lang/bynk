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
    // it is, so the key is typed and an unknown agent reads as an unknown name. In a `system` case
    // the agent is a participant's, written `<participant>.Agent(key)`.
    if !check_qualified_instance(&s.instance, ctx) {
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
    }
    match &s.body {
        SeedBody::Raw { json, .. } => {
            let string = tys.intern(Ty::Base(BaseType::String));
            check_arg(json, string, "the `seed … raw` record", ctx);
        }
    }
}

/// `seed <participant>.<Agent>(key)` in a `system` case: `true` when the instance is written that way
/// (checked here, whether or not it is valid), `false` to let the unqualified form be checked.
///
/// A `system` case stands up the participants' own Durable Object namespaces, so the instance is
/// reached through the named participant, not by a bare agent name.
fn check_qualified_instance(instance: &Expr, ctx: &mut Ctx) -> bool {
    let ExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &instance.kind
    else {
        return false;
    };
    let Some(env) = ctx.caps.peek_env.clone() else {
        return false;
    };
    let Some(participant) = super::calls::flatten_ident_chain(receiver) else {
        return false;
    };
    let Some(agents) = env.agents.get(&participant) else {
        return false;
    };
    let tys = ctx.tys;
    let Some(agent) = agents.get(&method.name) else {
        let names: Vec<&str> = agents.keys().map(String::as_str).collect();
        let have = if names.is_empty() {
            format!("`{participant}` declares no agent")
        } else {
            format!("the agents of `{participant}` are: {}", names.join(", "))
        };
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_not_an_instance",
                method.span,
                format!("`{participant}` declares no agent `{}`", method.name),
            )
            .with_note(have),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return true;
    };
    if args.len() != 1 {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_not_an_instance",
                instance.span,
                format!(
                    "agent `{}` is seeded by one key argument, but {} given",
                    method.name,
                    crate::arity_text::count_given(args.len())
                ),
            )
            .with_note(format!(
                "write `seed {participant}.{}(<{}>) raw \"{{…}}\"`",
                method.name, agent.key_name.name
            )),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return true;
    }
    // The key's type is the participant's to name: only a base type reads the same here, so a named key
    // type is typed as written but not compared (this suite's own type of that name would be another).
    let key_ty = match &agent.key_type {
        TypeRef::Base(..) => resolve_type_ref(&agent.key_type, &ctx.input.types, tys),
        _ => None,
    };
    match key_ty {
        Some(k) => check_arg(&args[0], k, "the agent's key", ctx),
        None => {
            let _ = type_of(&args[0], None, ctx);
        }
    }
    ctx.callees.insert(
        instance.id,
        Callee::AgentSeed {
            participant,
            binding: crate::worker_bindings::screaming_snake(&method.name),
            jurisdiction: crate::agent_jurisdiction::jurisdiction_of(agent).map(str::to_string),
        },
    );
    true
}
