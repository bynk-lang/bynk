//! #5157: checking a `seed <instance> raw <json>` statement in a test `case`.
//!
//! A seed writes the stored record of one agent instance before the case first touches it, so a
//! test can start from a record an earlier build wrote. It is a test statement
//! (`bynk.test.seed_outside_case`), it writes into one instance, `Agent(key)`
//! (`bynk.test.seed_not_an_instance`), and what it writes is a `String` of JSON. The instance's
//! first call loads the record through the real `loadState`; nothing here loads it.

use super::calls::check_arg;
use super::*;

/// Check a statement only a test `case` has: `advance`, `seed` and `fire`. All are refused outside a
/// case (`bynk.test.advance_outside_case`, `bynk.test.seed_outside_case`, `bynk.test.fire_outside_case`).
pub(super) fn check_test_statement(stmt: &Statement, ctx: &mut Ctx) {
    match stmt {
        Statement::Advance(a) => super::check_advance(a, ctx),
        Statement::Seed(s) => check_seed(s, ctx),
        Statement::Fire(f) => super::timers::check_fire(f, ctx),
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
    let target = if let Some(qualified) = check_qualified_instance(&s.instance, "seed", ctx) {
        qualified
    } else {
        let local = match &s.instance.kind {
            ExprKind::Call { name, .. } => ctx.input.agents.get(&name.name).cloned().map(|agent| {
                let locks = ctx.caps.agent_locks.clone();
                let types = ctx.input.types.clone();
                Target {
                    agent,
                    types,
                    locks,
                }
            }),
            _ => None,
        };
        let names_agent = local.is_some();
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
        local
    };
    match &s.body {
        SeedBody::Raw { json, .. } => {
            let string = tys.intern(Ty::Base(BaseType::String));
            check_arg(json, string, "the `seed … raw` record", ctx);
        }
        SeedBody::Typed {
            version, fields, ..
        } => super::seed_typed::check_typed_seed(s, version, fields, target.as_ref(), ctx),
    }
}

/// The agent a seed writes into, and the schema history the lock records for the unit that declares it
/// (`None` when the build has no lock).
pub(super) struct Target {
    pub(super) agent: Arc<AgentDecl>,
    /// The types of the unit that declares the agent: its migrate step's old type, and the types of its
    /// fields, are named there.
    pub(super) types: HashMap<String, Arc<TypeDecl>>,
    /// `None` when the build read no lock; `Some` holds what the lock records of the unit's agents.
    pub(super) locks:
        Option<Arc<std::collections::HashMap<String, bynk_project::schema_registry::AgentEntry>>>,
}

/// `seed <participant>.<Agent>(key)` in a `system` case: `None` when the instance is not written that
/// way (to let the unqualified form be checked), else the target, or `Some(None)` when it names none.
///
/// A `system` case stands up the participants' own Durable Object namespaces, so the instance is
/// reached through the named participant, not by a bare agent name.
///
/// `verb` is the statement that names it, `seed` or `fire` (#5733).
pub(super) fn check_qualified_instance(
    instance: &Expr,
    verb: &'static str,
    ctx: &mut Ctx,
) -> Option<Option<Target>> {
    let (code, done, example) = match verb {
        "fire" => ("bynk.test.fire_not_a_timer", "fired", ".<timer>(…)"),
        _ => ("bynk.test.seed_not_an_instance", "seeded", " raw \"{…}\""),
    };
    let ExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &instance.kind
    else {
        return None;
    };
    let env = ctx.caps.peek_env.clone()?;
    let participant = super::calls::flatten_ident_chain(receiver)?;
    let agents = env.agents.get(&participant)?;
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
                code,
                method.span,
                format!("`{participant}` declares no agent `{}`", method.name),
            )
            .with_note(have),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    };
    if args.len() != 1 {
        ctx.errors.push(
            CompileError::new(
                code,
                instance.span,
                format!(
                    "agent `{}` is {done} by one key argument, but {} given",
                    method.name,
                    crate::arity_text::count_given(args.len())
                ),
            )
            .with_note(format!(
                "write `{verb} {participant}.{}(<{}>){example}`",
                method.name, agent.key_name.name
            )),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    // The key's type is the participant's to name: it is resolved in the participant's own type table,
    // so a named key type means the participant's type, not a suite type of the same name.
    let key_ty = match env.types.get(&participant) {
        Some(types) => resolve_type_ref(&agent.key_type, types, tys),
        None => None,
    };
    match key_ty {
        Some(k) => check_arg(&args[0], k, "the agent's key", ctx),
        None => {
            let _ = type_of(&args[0], None, ctx);
        }
    }
    let jurisdiction = crate::agent_jurisdiction::jurisdiction_of(agent).map(str::to_string);
    let target = Target {
        agent: agent.clone(),
        types: env.types.get(&participant).cloned().unwrap_or_default(),
        locks: env.locks.get(&participant).cloned(),
    };
    ctx.callees.insert(
        instance.id,
        Callee::AgentSeed {
            participant,
            binding: crate::worker_bindings::screaming_snake(&method.name),
            jurisdiction,
        },
    );
    Some(Some(target))
}
