//! #3752: the routes `bynk openapi` and `bynk client` leave out, and why. Each
//! is named on stderr, never generated wrong.

use super::{Selected, select_services};
use bynk_driver::emsg;
use bynk_ide::ProjectDiagnostics;
use bynk_model::{IrHandlerKind, lower_handler_kind_ir};
use bynk_syntax::ast::{Handler, ServiceDecl, ServiceProtocol};

/// #3752 (D6): why a route with a `*name` rest is left out. An OpenAPI path
/// parameter can't contain `/`, and a client that sent the rest as one segment
/// would encode its slashes.
pub(crate) const REST_LEFT_OUT: &str = "a `*` rest segment matches any number of segments, which an OpenAPI path parameter and a client's encoded segment can't express";

/// #3752 (D7): why an `ANY` pass-through route is left out: its methods,
/// statuses and bodies are the upstream's.
pub(crate) const PASS_THROUGH_LEFT_OUT: &str =
    "a pass-through route answers with whatever its upstream does, which no operation describes";

/// ADR 1206: why a route with a handler per kind of delivery is left out. Which body it takes
/// depends on a header, and an operation has one request body for each media type.
pub(crate) const DISCRIMINATED_LEFT_OUT: &str = "its handler is chosen by a request header, and an operation can't describe a body that depends on one";

/// Why handler `h` of `service` is left out of the document, or `None` when it is described.
fn left_out(service: &ServiceDecl, h: &Handler) -> Option<&'static str> {
    let IrHandlerKind::Http { method, path, .. } = lower_handler_kind_ir(&h.kind) else {
        return None;
    };
    left_out_because(method.as_str(), &path).or_else(|| {
        let discriminated = service.handlers.iter().any(|other| {
            matches!(
                lower_handler_kind_ir(&other.kind),
                IrHandlerKind::Http { method: m, path: p, arm: Some(_) } if m == method && p == path
            )
        });
        discriminated.then_some(DISCRIMINATED_LEFT_OUT)
    })
}

/// Why the route `method path` is left out of the document and the client, or
/// `None` when it is described.
pub(crate) fn left_out_because(method: &str, path: &str) -> Option<&'static str> {
    if method == "ANY" {
        Some(PASS_THROUGH_LEFT_OUT)
    } else {
        bynk_check::http_rest::rest_name(path).map(|_| REST_LEFT_OUT)
    }
}

/// The routes of `selected` the document leaves out, each as
/// `` `GET /x` of `service`: why ``.
fn routes_left_out(selected: &[Selected]) -> Vec<String> {
    let mut out = Vec::new();
    for sel in selected {
        for h in &sel.service.handlers {
            if let IrHandlerKind::Http { method, path, .. } = lower_handler_kind_ir(&h.kind)
                && let Some(why) = left_out(sel.service, h)
            {
                let line = format!(
                    "`{} {path}` of `{}`: {why}",
                    method.as_str(),
                    sel.service.name.name
                );
                if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
    }
    out
}

/// Whether the document skips `h`: it is not an HTTP route, or it is one the
/// document leaves out (and [`warn`] names).
pub(super) fn not_described(service: &ServiceDecl, h: &Handler) -> bool {
    match lower_handler_kind_ir(&h.kind) {
        IrHandlerKind::Http { .. } => left_out(service, h).is_some(),
        IrHandlerKind::Call
        | IrHandlerKind::Cron { .. }
        | IrHandlerKind::Message
        | IrHandlerKind::Open
        | IrHandlerKind::Close
        | IrHandlerKind::Event
        | IrHandlerKind::Rejected
        | IrHandlerKind::Batch
        | IrHandlerKind::Trace
        | IrHandlerKind::Timer => true,
    }
}

/// Names each route of the selected services the document leaves out on stderr.
pub(super) fn warn(analysis: &ProjectDiagnostics, service: Option<&str>) {
    let want: Vec<&str> = service.into_iter().collect();
    if let Ok(selected) = select_services(analysis, &want, |p| matches!(p, ServiceProtocol::Http)) {
        for s in routes_left_out(&selected) {
            emsg!("bynk: warning: skipped {s}");
        }
    }
}
