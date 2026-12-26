//! The Worker's `tail()` export (#3517, slice 1b).
//!
//! A Tail Worker receives the trace events of the Workers that name it as a consumer. The
//! export is a short call into the runtime's `handleTail` (`runtime/src/tail.ts`), which
//! decodes the platform's items leniently and runs the `from tail` handler under
//! `ctx.waitUntil`; this module only names the service's compose wrapper. One `from tail`
//! service per context (`bynk.tail.duplicate_service`), so there is one route.
//!
//! One of the Worker entry's handler modules, beside `scheduled`, `queue` and `email`.

use crate::ts_build::ident;
use bynk_check::symbols::UnitTable;
use bynk_syntax::ast::ServiceProtocol;
use bynk_ts::{TsArrowBody, TsExpr, TsObjectEntry, TsParam, TsStmt, TsType};

/// The `from tail` service of the context, if it has one.
pub(super) fn collect_service(table: &UnitTable) -> Option<String> {
    let mut names: Vec<&String> = table
        .services
        .iter()
        .filter(|(_, s)| matches!(s.protocol, ServiceProtocol::Tail))
        .map(|(name, _)| name)
        .collect();
    names.sort();
    names.first().map(|n| (*n).clone())
}

/// Whether the context's entry has a `tail()` export, which a worker group's entry calls.
pub(crate) fn has_tail(table: &UnitTable) -> bool {
    collect_service(table).is_some()
}

/// `async tail(events, env, ctx) { … }`: build the surface inside the guard and hand the
/// events to the runtime, which runs the handler under `ctx.waitUntil`.
pub(super) fn emit_tail_handler(
    service: &str,
    exec_params: &[TsParam],
    compose_args: &[TsExpr],
) -> TsObjectEntry {
    let mut params = vec![
        TsParam::new(
            "events".to_string(),
            Some(TsType::named_with_args(
                "ReadonlyArray",
                vec![TsType::named("unknown")],
            )),
        ),
        TsParam::new("env".to_string(), Some(TsType::named("Env"))),
    ];
    params.extend(exec_params.iter().cloned());
    let method = crate::emitter::queue_handler_method_name(service, 0);
    let run = TsExpr::Arrow {
        params: vec![TsParam::new("decoded", None)],
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::Call {
            callee: Box::new(TsExpr::Member {
                object: Box::new(TsExpr::Call {
                    callee: Box::new(ident("compose")),
                    args: compose_args.to_vec(),
                }),
                property: method,
            }),
            args: vec![ident("decoded")],
        }))),
    };
    let handled = TsExpr::Await(Box::new(TsExpr::Call {
        callee: Box::new(ident("__handleTail")),
        args: vec![ident("events"), run, ident("ctx")],
    }));
    TsObjectEntry::Method {
        name: "tail".to_string(),
        is_async: true,
        generics: Vec::new(),
        params,
        return_type: Some(TsType::named_with_args(
            "globalThis.Promise",
            vec![TsType::named("void")],
        )),
        doc: None,
        inline: false,
        body: vec![TsStmt::expr_stmt(handled, None)],
        span: None,
    }
}
