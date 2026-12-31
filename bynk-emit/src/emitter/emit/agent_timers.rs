//! #5733: an agent's timers (`on timer`). The class registers what its timers' payloads are read back
//! through, each handler that schedules one hands its changes to its commit, and on Workers the object's
//! `alarm()` runs what is due (`runtime/src/timers.ts`).

use super::{WsDepsRebuild, agent_wire_codec};
use crate::emit_model::EmitProjectCtx;
use crate::emitter::BuildTarget;
use crate::ts_build::{call, ident, member, str_lit};
use bynk_syntax::ast::AgentDecl;

/// What an agent's class needs to run its timers.
pub(super) struct AgentTimerPlan {
    /// The timers `bynk.schema.lock` says the agent used to have: one still pending is dropped when due.
    removed: Vec<String>,
}

/// The plan of an agent that has a timer, or had one an instance may still hold. `None` for any other,
/// whose output is unchanged.
pub(super) fn agent_timer_plan(a: &AgentDecl, ctx: &EmitProjectCtx) -> Option<AgentTimerPlan> {
    let removed = ctx
        .agent_schema_versions
        .get(&a.name.name)
        .map(|v| v.removed_timers.clone())
        .unwrap_or_default();
    (a.has_timers() || !removed.is_empty()).then_some(AgentTimerPlan { removed })
}

/// The class method a timer's handler is emitted as. It is in no wire table, so no call reaches it.
pub(crate) fn timer_method_name(timer: &str) -> String {
    ["__bynkTimer_", timer].concat()
}

/// #5739: the class method operation `op` is emitted as, which the wire table and every caller name it
/// by too. The operation keeps its own name, unless the generated class has a member of that name, or
/// the platform calls one.
pub(crate) fn operation_method_name(op: &str) -> String {
    match op {
        "constructor" | "state" | "loadState" | "commitState" | "eraseState" | "fetch"
        | "alarm" | "webSocketMessage" | "webSocketClose" | "webSocketError" => {
            ["__bynkOp_", op].concat()
        }
        _ => op.to_string(),
    }
}

/// `const __timers = __newTimers(this, deps);`: where a handler's schedule changes are held until its
/// commit. A timer's own handler also passes the entry it was run for, which its commit deletes.
pub(super) fn timers_decl(is_timer: bool) -> bynk_ts::TsStmt {
    let mut args = vec![ident("this"), ident("deps")];
    if is_timer {
        args.push(ident("__fired"));
    }
    bynk_ts::TsStmt::const_stmt(
        bynk_ts::TsBindingName::Ident("__timers".to_string()),
        None,
        call(ident("__newTimers"), args),
        None,
    )
}

/// The trailing parameter of a timer's handler: the pending entry it was run for.
pub(super) fn fired_param() -> bynk_ts::TsParam {
    bynk_ts::TsParam::optional(
        "__fired".to_string(),
        Some(bynk_ts::TsType::named("__FiredTimer")),
    )
}

/// `commitState`'s parameter for the timer changes of the handler that is committing.
pub(super) fn timers_param() -> bynk_ts::TsParam {
    bynk_ts::TsParam::optional(
        "__timers".to_string(),
        Some(bynk_ts::TsType::named("__TimerStage")),
    )
}

/// `__agentTimers(<Agent>, { agent, key, timers: { <name>: [<codec>, …] }, removed });`, beside the class.
pub(super) fn register_timers_stmt(
    a: &AgentDecl,
    plan: &AgentTimerPlan,
    ctx: &EmitProjectCtx,
) -> bynk_ts::TsStmt {
    let ru = &ctx.runtime_use;
    let timers = a
        .timers()
        .filter_map(|h| Some((h.method_name.as_ref()?.name.clone(), h)))
        .map(|(name, h)| {
            let codecs = h
                .params
                .iter()
                .map(|p| agent_wire_codec(&p.type_ref, ru))
                .collect();
            (name, bynk_ts::TsExpr::array(codecs))
        })
        .collect();
    // An agent whose timers are all gone reads no key: nothing it has pending runs.
    let key = if a.has_timers() {
        agent_wire_codec(&a.key_type, ru)
    } else {
        ident("__AGENT_WIRE_PASS")
    };
    let spec = bynk_ts::TsExpr::object(vec![
        ("agent".to_string(), str_lit(&a.name.name)),
        ("key".to_string(), key),
        ("timers".to_string(), bynk_ts::TsExpr::object(timers)),
        (
            "removed".to_string(),
            bynk_ts::TsExpr::array(plan.removed.iter().map(str_lit).collect()),
        ),
    ]);
    bynk_ts::TsStmt::expr_stmt(
        call(ident("__agentTimers"), vec![ident(&a.name.name), spec]),
        None,
    )
}

/// On Workers, the object's `alarm()` and `__bynkTimerDeps()`, which rebuilds what the timers' handlers
/// are `given` from the object's own `env`: an alarm has no caller to supply it.
pub(super) fn timer_wake_methods(
    a: &AgentDecl,
    rebuild: &WsDepsRebuild,
    ctx: &EmitProjectCtx,
) -> Vec<bynk_ts::TsClassMethod> {
    if ctx.target != BuildTarget::Workers {
        return Vec::new();
    }
    let mut deps_body = rebuild.stmts();
    deps_body.push(bynk_ts::TsStmt::return_stmt(
        Some(rebuild.deps_object(None)),
        None,
    ));
    let deps = bynk_ts::TsClassMethod {
        span: Some(a.span),
        ..bynk_ts::TsClassMethod::new(
            "__bynkTimerDeps",
            false,
            Vec::new(),
            Some(bynk_ts::TsType::named("unknown")),
            deps_body,
        )
    };
    let wake = call(
        ident("__bynkTimerAlarm"),
        vec![
            ident("this"),
            member(ident("this"), "__env"),
            bynk_ts::TsExpr::Arrow {
                params: Vec::new(),
                is_async: false,
                generics: Vec::new(),
                return_type: None,
                body: Box::new(bynk_ts::TsArrowBody::Expr(Box::new(call(
                    member(ident("this"), "__bynkTimerDeps"),
                    Vec::new(),
                )))),
            },
        ],
    );
    let alarm = bynk_ts::TsClassMethod {
        span: Some(a.span),
        ..bynk_ts::TsClassMethod::new(
            "alarm",
            true,
            Vec::new(),
            Some(bynk_ts::TsType::named_with_args(
                "globalThis.Promise",
                vec![bynk_ts::TsType::named("void")],
            )),
            vec![bynk_ts::TsStmt::expr_stmt(
                bynk_ts::TsExpr::Await(Box::new(wake)),
                None,
            )],
        )
    };
    vec![deps, alarm]
}
