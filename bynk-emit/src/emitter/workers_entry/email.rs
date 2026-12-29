//! The Worker's `email()` export (#3328, slice 2, ADR 0805).
//!
//! Cloudflare delivers inbound mail to `email(message, env, ctx)`. The export is
//! a short call into the runtime's `handleEmail` (`runtime/src/email.ts`), which
//! does the security-bearing work (dispatch by envelope recipient, parsing, the
//! DMARC verdict, applying the handler's verdict); this module only lists the
//! routes: each `from email("…")` service's address and its compose wrapper. A
//! reply's `EmailMessage` (`cloudflare:email`) is loaded by the runtime when one
//! is built.
//!
//! One of the Worker entry's handler modules, beside `scheduled` and `queue`.

use crate::ts_build::ident;
use bynk_syntax::ast::ServiceProtocol;
use bynk_ts::{TsArrowBody, TsBindingName, TsExpr, TsLit, TsParam, TsStmt, TsType};

use bynk_check::symbols::UnitTable;
use bynk_ts::TsObjectEntry;

/// One `from email(…)` service the Worker routes to.
pub(super) struct EmailRoute {
    pub service: String,
    /// The address as declared (`support@shop.example` or `*@shop.example`).
    pub address: String,
    /// #3888: the DMARC verdicts a `Sender` refinement admits (`DmarcPass`, …),
    /// or `None` for a handler that admits any mail (`by Sender`).
    pub admits: Option<Vec<&'static str>>,
    /// #3885: the address mail the handler faulted on, or that could not be read, is forwarded to.
    pub fallback: Option<String>,
}

/// The verdicts the service's handler admits when it names a refinement over
/// the prelude `Sender`, or `None` when it admits all mail.
fn admitted_verdicts(
    table: &UnitTable,
    service: &bynk_syntax::ast::ServiceDecl,
) -> Option<Vec<&'static str>> {
    let by = service
        .handlers
        .iter()
        .find_map(|h| h.by_clause.as_ref())
        .or(service.default_by.as_ref())?;
    let decl = table.actors.get(&by.actors.first()?.name)?;
    bynk_check::actors::sender_refinement(decl, &table.actors).map(|p| p.admitted())
}

/// The routes of every `from email` service in `table`, exact addresses before
/// catch-alls and each group in address order, so the output is deterministic.
///
/// #3883: a service is also routed at each address a named environment claims in its place
/// (`[deploy.email]`), so the Worker deployed to that environment accepts mail to it. The
/// mapped address is the same service with the same admitted verdicts.
pub(super) fn collect_routes(
    table: &UnitTable,
    layout: &bynk_project::worker_layout::WorkerLayout,
) -> Vec<EmailRoute> {
    let mut routes: Vec<EmailRoute> = table
        .services
        .iter()
        .filter_map(|(name, s)| {
            let ServiceProtocol::Email { address, .. } = &s.protocol else {
                return None;
            };
            let admits = admitted_verdicts(table, s);
            let fallback = bynk_check::email_fallback::fallback_address(s).map(str::to_string);
            let route = |address: String| EmailRoute {
                service: name.clone(),
                address,
                admits: admits.clone(),
                fallback: fallback.clone(),
            };
            let mut own = vec![route(address.clone())];
            own.extend(layout.email_aliases(address).into_iter().map(route));
            Some(own)
        })
        .flatten()
        .collect();
    routes.sort_by(|a, b| {
        a.address
            .starts_with("*@")
            .cmp(&b.address.starts_with("*@"))
            .then_with(|| a.address.cmp(&b.address))
            .then_with(|| a.service.cmp(&b.service))
    });
    routes
}

/// `async email(message, env, ctx) { … }`: build the surface, then hand the
/// message to the runtime with one route per service.
pub(super) fn emit_email_handler(
    routes: &[EmailRoute],
    exec_params: &[TsParam],
    compose_args: &[TsExpr],
) -> TsObjectEntry {
    let mut params = vec![
        TsParam::new(
            "message".to_string(),
            Some(TsType::named("__InboundMessage")),
        ),
        TsParam::new("env".to_string(), Some(TsType::named("Env"))),
    ];
    params.extend(exec_params.iter().cloned());
    // The routes are built inside a thunk, so composing the surface is guarded
    // with everything else: nothing escapes `email()` as a throw.
    let route = |r: &EmailRoute| {
        let method = crate::emitter::queue_handler_method_name(&r.service, 0);
        let handle = TsExpr::Arrow {
            params: vec![TsParam::new("mail", None), TsParam::new("sender", None)],
            is_async: false,
            generics: Vec::new(),
            return_type: None,
            body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::Call {
                callee: Box::new(TsExpr::Member {
                    object: Box::new(ident("surface")),
                    property: method,
                }),
                args: vec![ident("mail"), ident("sender")],
            }))),
        };
        let mut fields = vec![(
            "address".to_string(),
            TsExpr::Lit(TsLit::Str(r.address.clone())),
        )];
        // #3888: a `Sender` refinement's admitted verdicts; the runtime refuses
        // other mail before the handler runs.
        if let Some(admits) = &r.admits {
            fields.push((
                "admits".to_string(),
                TsExpr::array(
                    admits
                        .iter()
                        .map(|v| TsExpr::Lit(TsLit::Str((*v).to_string())))
                        .collect(),
                ),
            ));
        }
        if let Some(fallback) = &r.fallback {
            fields.push((
                "fallback".to_string(),
                TsExpr::Lit(TsLit::Str(fallback.clone())),
            ));
        }
        fields.push(("handle".to_string(), handle));
        TsExpr::object(fields)
    };
    let thunk = TsExpr::Arrow {
        params: Vec::new(),
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Multiline(vec![
            TsStmt::const_stmt(
                TsBindingName::Ident("surface".to_string()),
                None,
                TsExpr::Call {
                    callee: Box::new(ident("compose")),
                    args: compose_args.to_vec(),
                },
                None,
            ),
            TsStmt::return_stmt(
                Some(TsExpr::multiline_array(routes.iter().map(route).collect())),
                None,
            ),
        ])),
    };
    // The runtime settles a fault itself, so it is reported as the other entry points
    // report theirs (#2192), or the platform would never record it.
    let report = TsExpr::Arrow {
        params: vec![TsParam::new("fault", None)],
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::Call {
            callee: Box::new(ident("__bynkReportFault")),
            args: vec![ident("ctx"), ident("fault")],
        }))),
    };
    let handled = TsExpr::Await(Box::new(TsExpr::Call {
        callee: Box::new(ident("__handleEmail")),
        // The reply factory and the log sink keep their defaults.
        args: vec![
            ident("message"),
            thunk,
            ident("undefined"),
            ident("undefined"),
            report,
        ],
    }));
    TsObjectEntry::Method {
        name: "email".to_string(),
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
