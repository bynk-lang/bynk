//! Tail Workers: the `from tail` service protocol (#3517, slice 1, PR A).
//!
//! The checker side of the protocol: the handler shape (`on trace(events: List[TraceEvent]) ->
//! Effect[()]`), exactly one handler per service, one service per context, no `by` clause, and the
//! `bynk.tail` experimental gate. `TraceEvent` and the rest are first-party types exported by
//! `bynk.cloudflare`, so the handler-shape check compares type *names*, as the email checks do; the body
//! is then type-checked against the real declarations like any other.
//!
//! This PR is the language surface only. The Worker's `tail` export that calls the handler, and the
//! `[deploy] tail_consumers` wiring that makes a producer deliver to it, are the next two. A `from tail`
//! service therefore checks and builds, and receives nothing yet.

use bynk_syntax::ast::{Handler, HandlerKind, ServiceDecl, ServiceProtocol, TypeRef};
use bynk_syntax::error::CompileError;

use crate::context_checks::ts_type_ref_display;
use crate::stability::StabilityPolicy;
use crate::symbols::UnitTable;

/// The first-party type a `from tail` handler receives a list of.
pub const TRACE_EVENT: &str = "TraceEvent";

/// The synthetic path the `from tail` service header is gated under: the gate (`bynk.tail`) covers it
/// (`bynk_std::BUILTIN_GATED`), so a project lists `"bynk.tail"` under `[unstable] allow`.
pub const SERVICE_GATE_PATH: &str = "bynk.tail.service";

/// Check every `from tail` service of one context: the experimental gate, the one-service-per-context
/// rule, and each service's handler.
pub fn check_tail_services(
    table: &UnitTable,
    policy: &StabilityPolicy,
    errors: &mut Vec<CompileError>,
) {
    // Source order, so "first declared here" is the earlier declaration.
    let mut tails: Vec<&ServiceDecl> = table
        .services
        .values()
        .filter(|s| matches!(s.protocol, ServiceProtocol::Tail))
        .collect();
    tails.sort_by_key(|s| s.name.span);
    for (i, service) in tails.iter().enumerate() {
        if let Some(e) = policy.check(SERVICE_GATE_PATH, service.name.span) {
            errors.push(e);
        }
        if let Some(first) = tails.first().filter(|_| i > 0) {
            errors.push(
                CompileError::new(
                    "bynk.tail.duplicate_service",
                    service.name.span,
                    format!(
                        "this context already has a `from tail` service, `{}`; a Worker has one `tail` export",
                        first.name.name
                    ),
                )
                .with_label(first.name.span, "the first `from tail` service")
                .with_note(
                    "to ship events two ways, put the second sink in its own context and name both under `[deploy] tail_consumers`",
                ),
            );
        }
        check_service(service, errors);
    }
}

fn check_service(service: &ServiceDecl, errors: &mut Vec<CompileError>) {
    // The platform is the origin of a tail event, as it is of a cron tick: no one is calling, so there is
    // no actor to name. The service-level default is injected into each handler, so it is reported once,
    // on the header, and a handler's own clause on the handler.
    if let Some(by) = &service.default_by {
        errors.push(by_clause_refused(by.span, "the service header"));
    }
    let own_by = |h: &Handler| match (&h.by_clause, &service.default_by) {
        (Some(by), Some(default)) if by.span == default.span => None,
        (Some(by), _) => Some(by.span),
        (None, _) => None,
    };
    let traces: Vec<&Handler> = service
        .handlers
        .iter()
        .filter(|h| h.kind == HandlerKind::Trace)
        .collect();
    for extra in traces.iter().skip(1) {
        errors.push(
            CompileError::new(
                "bynk.tail.duplicate_handler",
                extra.span,
                format!(
                    "the `from tail` service `{}` has more than one `on trace` handler; it needs exactly one",
                    service.name.name
                ),
            )
            .with_label(traces[0].span, "the service's first `on trace` handler"),
        );
    }
    for handler in traces {
        if let Some(span) = own_by(handler) {
            errors.push(by_clause_refused(span, "this `on trace` handler"));
        }
        validate_handler(handler, errors);
    }
}

fn by_clause_refused(span: bynk_syntax::span::Span, at: &str) -> CompileError {
    CompileError::new(
        "bynk.tail.by_clause",
        span,
        format!("{at} names an actor, but a `from tail` handler has none"),
    )
    .with_note(
        "the platform delivers the events, as it does a cron tick, so there is no caller to authenticate; remove the `by` clause",
    )
}

/// `on trace(events: List[TraceEvent]) -> Effect[()]`.
fn validate_handler(handler: &Handler, errors: &mut Vec<CompileError>) {
    match handler.params.as_slice() {
        [p] => {
            let is_list_of_events = matches!(
                &p.type_ref,
                TypeRef::List(inner, _) if named(inner) == Some(TRACE_EVENT)
            );
            if !is_list_of_events {
                errors.push(
                    CompileError::new(
                        "bynk.tail.bad_params",
                        p.type_ref.span(),
                        format!(
                            "an `on trace` handler takes the batch as `List[TraceEvent]`, but this parameter is `{}`",
                            ts_type_ref_display(&p.type_ref)
                        ),
                    )
                    .with_note(
                        "import it: `consumes bynk.cloudflare { TraceEvent }`; the platform delivers a list of events, one per invocation of a producer Worker",
                    ),
                );
            }
        }
        params => errors.push(
            CompileError::new(
                "bynk.tail.bad_params",
                handler.span,
                format!(
                    "an `on trace` handler takes exactly one parameter (the `List[TraceEvent]`), got {}",
                    params.len()
                ),
            )
            .with_note("write `on trace(events: List[TraceEvent]) -> Effect[()]`"),
        ),
    }
    let effect_unit = matches!(
        &handler.return_type,
        TypeRef::Effect(inner, _) if matches!(inner.as_ref(), TypeRef::Unit(_))
    );
    if !effect_unit {
        errors.push(
            CompileError::new(
                "bynk.tail.return_not_effect_unit",
                handler.return_type.span(),
                format!(
                    "an `on trace` handler must return `Effect[()]`, but got `{}`",
                    ts_type_ref_display(&handler.return_type)
                ),
            )
            .with_note(
                "the platform ignores what a tail handler returns, so there is no result to give it",
            ),
        );
    }
}

/// `on trace` is the handler of a `from tail` service only; anywhere else it is refused with its own
/// diagnostic, as `on batch` is outside a queue consumer.
pub fn trace_wrong_protocol(handler: &Handler, protocol_label: &str) -> CompileError {
    CompileError::new(
        "bynk.tail.wrong_protocol",
        handler.span,
        format!("`on trace` belongs to a `from tail` service, not a `{protocol_label}` one"),
    )
    .with_note(
        "a trace batch is what a Worker's `tail` export receives; declare `service … from tail { on trace(…) … }`",
    )
}

fn named(t: &TypeRef) -> Option<&str> {
    match t {
        TypeRef::Named(id) => Some(id.name.as_str()),
        _ => None,
    }
}
