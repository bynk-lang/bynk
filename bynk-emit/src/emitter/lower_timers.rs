//! #5733: lowering `fire Agent(key).<timer>(…)` in a test `case`, and `advance Clock by` in a suite whose
//! cases can reach an agent with timers.

use bynk_check::checker::Callee;
use bynk_syntax::ast::{ExprKind, FireStmt};
use bynk_ts::{TsArrowBody, TsExpr, TsParam, TsType};

use crate::ts_build::{call, ident, member, str_lit};

use super::lower::Pre;
use super::lower_ctx::LowerCtx;
use super::lower_stmt::{Body, do_item};

/// Run the timer's handler now, as its alarm would (`runtime/src/testing/timers.ts`).
pub(super) fn lower_fire(body: &mut Body, f: &FireStmt, cx: &mut LowerCtx) {
    let ExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &f.call.kind
    else {
        unreachable!("the checker accepts `fire` on a timer of an instance only");
    };
    let mut pre = Pre::new();
    // A `system` case's `<participant>.<Agent>(key)` names no value to build, as `seed`'s does not:
    // the instance lives in the participant's own Durable Object namespace.
    let built = if let Some(Callee::AgentSeed {
        participant,
        binding,
        jurisdiction,
    }) = cx.commons().callees.get(&receiver.id).cloned()
    {
        let ExprKind::MethodCall { args: key, .. } = &receiver.kind else {
            unreachable!("the checker records `AgentSeed` on a qualified instance only");
        };
        let key = pre.lower_node(&key[0], cx);
        let payload = args.iter().map(|a| pre.lower_node(a, cx)).collect();
        let ns = super::test_scaffold_ns(&participant);
        let mut out = vec![
            member(
                member(ident("deps"), ["env_", ns.as_str()].concat()),
                &binding,
            ),
            key,
            str_lit(&method.name),
            TsExpr::array(payload),
        ];
        out.extend(jurisdiction.map(|j| str_lit(&j)));
        call(ident("__bynkFireTimerIn"), out)
    } else {
        let instance = pre.lower_node(receiver, cx);
        let payload = args.iter().map(|a| pre.lower_node(a, cx)).collect();
        super::lower::settle_built(
            call(
                ident("__bynkFireTimer"),
                vec![
                    instance,
                    str_lit(&method.name),
                    TsExpr::array(payload),
                    ident("deps"),
                ],
            ),
            cx,
        )
    };
    body.extend(pre.items());
    cx.emitted_await = true;
    body.push(do_item(built));
}

/// `__bynkAdvanceTimers(<amount>, { now, advance, settle? })`: move the clock, stopping at each timer due.
pub(super) fn advance(amount: TsExpr, cx: &LowerCtx) -> TsExpr {
    let arrow = |params: Vec<TsParam>, body: TsExpr| TsExpr::Arrow {
        params,
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(body))),
    };
    let mut clock = vec![
        (
            "now".to_string(),
            arrow(Vec::new(), ident("__bynkClockNow")),
        ),
        ("advance".to_string(), ident("__bynkAdvanceClock")),
    ];
    if let Some(helper) = super::lower::settle_helper(cx) {
        let param = TsParam::new(
            "__wake".to_string(),
            Some(TsType::named_with_args(
                "globalThis.Promise",
                vec![TsType::named("void")],
            )),
        );
        let settled = super::lower::settle_with(Some(helper), ident("__wake"));
        clock.push(("settle".to_string(), arrow(vec![param], settled)));
    }
    call(
        ident("__bynkAdvanceTimers"),
        vec![amount, TsExpr::object(clock)],
    )
}
