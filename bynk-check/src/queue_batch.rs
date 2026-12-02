//! A queue consumer's `on batch` handler (queue-batch-handler track, #3882, slice 2).
//!
//! `on batch(items: List[Queued[T]]) -> Effect[BatchResult]` takes the whole decoded batch of a
//! `from queue` consumer and answers with the handles to retry. This module checks the handler's
//! shape ([`validate_batch_handler`]) and keeps a `Handle`, which names one message of one
//! invocation's batch, inside the invocation that received it: a `Handle` is not a wire value, so
//! it is refused where a type is stored, sent or called across a boundary
//! (`bynk.queue.handle_escapes`, [`reject_handle`]).
//!
//! `Queued`, `Handle` and `BatchResult` are the prelude's, found by their declaration's
//! first-party span as `is_std_file_type` finds `File`, so a type of the same name that the author
//! declares is not mistaken for one.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bynk_syntax::ast::{Handler, TypeBody, TypeDecl, TypeRef};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::Span;

use crate::checker::{Ty, TyId, Types};
use crate::context_checks::ts_type_ref_display;
use crate::symbols::UnitTable;

type TypeTable = HashMap<String, Arc<TypeDecl>>;

/// The temporary gate on `on batch` (the stability machinery's [`bynk_std::BUILTIN_EXPERIMENTAL`]
/// form gate, as `bynk.given.parameters` is): until the emitter generates the batch route, a
/// program using `on batch` would check clean and build a Worker that never consumes its queue,
/// so every otherwise-valid `on batch` handler is `bynk.queue.batch_unavailable`. The gate is
/// closed by default. A project opens it with `[unstable] allow = ["bynk.queue.batch"]`, which
/// exists for the compiler's own tests and is removed with the gate by the emitter slice.
pub const GATE: &str = "bynk.queue.batch";

/// Whether `name`, in the type table, is the `bynk.cloudflare` declaration called `name`.
fn is_cloudflare_decl(name: &str, types: &TypeTable) -> bool {
    types.get(name).is_some_and(|decl| {
        crate::firstparty::unit(bynk_std::CLOUDFLARE_UNIT)
            .is_some_and(|unit| decl.span.file == crate::project_model::firstparty_file_id(unit))
    })
}

/// Whether `name` is the prelude's, or no declaration of that name is in `types`. This is for the
/// shape checks, which run on a unit's own table (`UnitTable::types`): it holds the types the unit
/// declares, so there a name that is absent is one the unit consumes (the resolver has already
/// refused it if it does not exist) and a name that is present is the author's own. The
/// containment checks run on the project-wide table instead, where `Handle` is present with its
/// `bynk.cloudflare` span, and use the strict [`is_cloudflare_decl`].
fn is_prelude_or_consumed(name: &str, types: &TypeTable) -> bool {
    types.get(name).is_none() || is_cloudflare_decl(name, types)
}

/// Whether `name` is the prelude's `Handle`.
pub fn is_handle_type(name: &str, types: &TypeTable) -> bool {
    name == "Handle" && is_cloudflare_decl(name, types)
}

/// Whether `r` is the prelude's `Queued[T]`, and if so its element type `T`.
fn queued_element<'a>(r: &'a TypeRef, types: &TypeTable) -> Option<&'a TypeRef> {
    match r {
        TypeRef::App { name, args, .. }
            if name.name == "Queued"
                && args.len() == 1
                && is_prelude_or_consumed(&name.name, types) =>
        {
            Some(&args[0])
        }
        _ => None,
    }
}

/// The element type `T` of a batch handler parameter `List[Queued[T]]`, when it has that form.
pub fn batch_message_type<'a>(param: &'a TypeRef, types: &TypeTable) -> Option<&'a TypeRef> {
    match param {
        TypeRef::List(inner, _) => queued_element(inner, types),
        _ => None,
    }
}

/// Whether `r` is the prelude's `BatchResult`.
fn is_batch_result(r: &TypeRef, types: &TypeTable) -> bool {
    matches!(r, TypeRef::Named(id) if id.name == "BatchResult" && is_prelude_or_consumed(&id.name, types))
}

/// Whether `ret` is `Effect[BatchResult]`.
pub fn returns_batch_result(ret: &TypeRef, types: &TypeTable) -> bool {
    matches!(ret, TypeRef::Effect(inner, _) if is_batch_result(inner, types))
}

/// Whether the named type `name` is a `Handle`, or holds one at any depth in a record field or a
/// variant payload (the prelude's `Queued` does).
pub fn type_name_carries_handle(name: &str, types: &TypeTable) -> bool {
    fn named(name: &str, types: &TypeTable, visited: &mut HashSet<String>) -> bool {
        if is_handle_type(name, types) {
            return true;
        }
        if !visited.insert(name.to_string()) {
            return false;
        }
        let found = match types.get(name).map(|d| &d.body) {
            Some(TypeBody::Record(r)) => r.fields.iter().any(|f| walk(&f.type_ref, types, visited)),
            Some(TypeBody::Sum(s)) => s
                .variants
                .iter()
                .any(|v| v.payload.iter().any(|p| walk(&p.type_ref, types, visited))),
            _ => false,
        };
        visited.remove(name);
        found
    }
    fn walk(r: &TypeRef, types: &TypeTable, visited: &mut HashSet<String>) -> bool {
        match r {
            TypeRef::Named(id) => named(&id.name, types, visited),
            TypeRef::App { name, args, .. } => {
                named(&name.name, types, visited) || args.iter().any(|a| walk(a, types, visited))
            }
            TypeRef::Option(a, _)
            | TypeRef::List(a, _)
            | TypeRef::Set(a, _)
            | TypeRef::Effect(a, _) => walk(a, types, visited),
            TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
                walk(a, types, visited) || walk(b, types, visited)
            }
            TypeRef::HttpResult(a, b, _) => {
                walk(a, types, visited) || b.as_ref().is_some_and(|b| walk(b, types, visited))
            }
            _ => false,
        }
    }
    named(name, types, &mut HashSet::new())
}

/// Whether the written type `r` is or holds a `Handle`.
pub fn type_ref_carries_handle(r: &TypeRef, types: &TypeTable) -> bool {
    match r {
        TypeRef::Named(id) => type_name_carries_handle(&id.name, types),
        TypeRef::App { name, args, .. } => {
            type_name_carries_handle(&name.name, types)
                || args.iter().any(|a| type_ref_carries_handle(a, types))
        }
        TypeRef::Option(a, _)
        | TypeRef::List(a, _)
        | TypeRef::Set(a, _)
        | TypeRef::Effect(a, _) => type_ref_carries_handle(a, types),
        TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
            type_ref_carries_handle(a, types) || type_ref_carries_handle(b, types)
        }
        TypeRef::HttpResult(a, b, _) => {
            type_ref_carries_handle(a, types)
                || b.as_ref()
                    .is_some_and(|b| type_ref_carries_handle(b, types))
        }
        _ => false,
    }
}

/// Whether the checked type `t` is or holds a `Handle`.
pub fn ty_carries_handle(t: TyId, types: &TypeTable, tys: &Types) -> bool {
    match &*tys.get(t) {
        Ty::Named { name, args, .. } => {
            type_name_carries_handle(name, types)
                || args.iter().any(|a| ty_carries_handle(*a, types, tys))
        }
        Ty::Result(a, b) | Ty::Map(a, b) => {
            ty_carries_handle(*a, types, tys) || ty_carries_handle(*b, types, tys)
        }
        Ty::Option(a) | Ty::List(a) | Ty::Set(a) => ty_carries_handle(*a, types, tys),
        _ => false,
    }
}

/// `bynk.queue.handle_escapes`: a `Handle` where `what` would store, send or call it across.
pub fn handle_escapes(span: Span, what: &str) -> CompileError {
    CompileError::new(
        "bynk.queue.handle_escapes",
        span,
        format!(
            "a `Handle` cannot appear in {what} — it names one message of one batch and means nothing outside the invocation that received it"
        ),
    )
    .with_note(
        "a `Handle` is not a wire value: pick the handles to retry inside the `on batch` handler and return them in its `BatchResult`",
    )
}

/// Refuse a type that is or holds a `Handle` at a position that would store it, send it or hand it
/// across a boundary. One error for the whole written type.
pub fn reject_handle(r: &TypeRef, what: &str, types: &TypeTable, errors: &mut Vec<CompileError>) {
    if type_ref_carries_handle(r, types) {
        errors.push(handle_escapes(r.span(), what));
    }
}

/// Validate an `on batch(items: List[Queued[T]]) -> Effect[BatchResult]` handler of a
/// `from queue("name")` service (§3.3 and §3.5 of the track): a queue name Cloudflare accepts,
/// exactly one parameter of the form `List[Queued[T]]`, the `Effect[BatchResult]` return and no
/// `by` sum. The wire-deserialisable check on `T` is the boundary pass's, as for `on message`.
pub fn validate_batch_handler(
    handler: &Handler,
    name: &str,
    table: &UnitTable,
    policy: &crate::stability::StabilityPolicy,
    errors: &mut Vec<CompileError>,
) {
    let before = errors.len();
    crate::context_checks::validate_queue_name(handler, name, errors);
    let types = &table.types;
    // A `Queued`, `Handle` or `BatchResult` of the author's own is not the platform's.
    for own in ["Queued", "Handle", "BatchResult"] {
        if types.contains_key(own) && !is_cloudflare_decl(own, types) {
            errors.push(
                CompileError::new(
                    "bynk.queue.bad_params",
                    handler.span,
                    format!(
                        "this context declares its own `{own}`, which is not the one in `bynk.cloudflare` that an `on batch` handler uses"
                    ),
                )
                .with_note(format!(
                    "rename your type, or `consumes bynk.cloudflare {{ {own} }}` and use that one"
                )),
            );
        }
    }
    let shape_ok = handler.params.len() == 1
        && batch_message_type(&handler.params[0].type_ref, types).is_some();
    if !shape_ok {
        let why = if handler.params.len() != 1 {
            format!(
                "`on batch` takes one parameter, the whole batch as `List[Queued[T]]`, got {}",
                handler.params.len()
            )
        } else {
            format!(
                "`on batch` takes the whole batch as `List[Queued[T]]`, but this parameter is `{}`",
                ts_type_ref_display(&handler.params[0].type_ref)
            )
        };
        errors.push(
            CompileError::new("bynk.queue.bad_params", handler.span, why).with_note(
                "a batch handler takes the whole list, each element carrying its `message`, its `delivery` metadata and the `handle` to retry it by (`consumes bynk.cloudflare { Queued, BatchResult }`); a separate `QueueDelivery` parameter is not taken",
            ),
        );
    }
    if !returns_batch_result(&handler.return_type, types) {
        errors.push(
            CompileError::new(
                "bynk.queue.return_not_batch_result",
                handler.return_type.span(),
                format!(
                    "`on batch` handler must return `Effect[BatchResult]`, but got `{}`",
                    ts_type_ref_display(&handler.return_type),
                ),
            )
            .with_note(
                "`BatchResult {}` acknowledges the whole batch; `BatchResult { retry: … }` names the messages to retry by their `handle`",
            ),
        );
    }
    if let Some(by) = &handler.by_clause
        && by.is_sum()
    {
        errors.push(
            CompileError::new(
                "bynk.queue.batch_by_sum",
                by.span,
                "an `on batch` handler cannot take a `by` sum: each message of a batch would have its own signer, which a list cannot carry",
            )
            .with_note(
                "name one actor: `by Producer`, a refinement of it, or a lone `Foreign` actor; or use `on message`, which handles one message at a time",
            ),
        );
    }
    // The gate comes last, so a handler with a fault of its own reports that and not this.
    if errors.len() == before && policy.blocks(GATE) {
        errors.push(batch_unavailable(handler));
    }
}

/// `bynk.queue.batch_unavailable`: a valid `on batch` handler while the gate is closed.
fn batch_unavailable(handler: &Handler) -> CompileError {
    CompileError::new(
        "bynk.queue.batch_unavailable",
        handler.span,
        "`on batch` is not available yet: it lands with the emitter",
    )
    .with_note(
        "the handler is checked, but no batch route is generated yet, so the Worker would never consume this queue; use `on message` until `on batch` is released (the queue-batch-handler track, #3882)",
    )
}

#[cfg(test)]
mod tests {
    use crate::testkit::analyse;

    const HEADER: &str = "context t.q\n\nconsumes bynk.cloudflare { Queued, BatchResult, Handle }\n\ntype Job = { id: String, bad: Bool }\n\nfn failing(items: List[Queued[Job]]) -> List[Handle] {\n  items.filter((i) => i.message.bad).map((i) => i.handle)\n}\n\n";

    fn categories(body: &str) -> Vec<&'static str> {
        analyse(&[("t/q.bynk", &format!("{HEADER}{body}"))]).categories()
    }

    const VALID: &str = "service w from queue(\"jobs\") {\n  delivery { batchSize: 50, deadLetter: \"jobs-dlq\" }\n  on batch(items: List[Queued[Job]]) -> Effect[BatchResult] by Producer {\n    BatchResult { retry: failing(items) }\n  }\n}\n";

    #[test]
    fn a_valid_on_batch_handler_is_refused_while_the_gate_is_closed() {
        assert_eq!(categories(VALID), ["bynk.queue.batch_unavailable"]);
    }

    #[test]
    fn a_handler_with_a_fault_of_its_own_reports_that_and_not_the_gate() {
        let cats = categories(
            "service w from queue(\"jobs\") {\n  delivery { deadLetter: None }\n  on batch(j: Job) -> Effect[BatchResult] by Producer { BatchResult {} }\n}\n",
        );
        assert_eq!(cats, ["bynk.queue.bad_params"]);
    }

    #[test]
    fn an_on_batch_consumer_with_the_whole_list_and_a_verdict_is_clean() {
        // The gate is open under a policy that blocks nothing (the compiler's own tests).
        let a = crate::testkit::analyse_with(
            &[(
                "t/q.bynk",
                &format!(
                    "{HEADER}service w from queue(\"jobs\") {{\n  delivery {{ batchSize: 50, deadLetter: \"jobs-dlq\" }}\n  on batch(items: List[Queued[Job]]) -> Effect[BatchResult] by Producer {{\n    BatchResult {{ retry: failing(items) }}\n  }}\n}}\n"
                ),
            )],
            Some(crate::stability::StabilityPolicy::permissive()),
        );
        a.assert_clean();
    }

    #[test]
    fn a_handle_is_not_a_wire_value_so_it_cannot_cross_a_boundary() {
        assert_eq!(
            categories("service w {\n  on call(h: Handle) -> Effect[()] by Caller { () }\n}\n"),
            ["bynk.queue.handle_escapes"]
        );
        assert_eq!(
            categories("service w {\n  on call() -> Effect[Queued[Job]] by Caller { Effect.pure(None) }\n}\n")
                .first(),
            Some(&"bynk.queue.handle_escapes")
        );
    }

    #[test]
    fn on_batch_off_a_queue_consumer_is_refused_by_protocol() {
        let on = |header: &str| {
            categories(&format!(
                "service w {header} {{\n  on batch(items: List[Queued[Job]]) -> Effect[BatchResult] by Producer {{ BatchResult {{}} }}\n}}\n"
            ))
        };
        assert_eq!(on("from cron"), ["bynk.queue.batch_not_queue"]);
        assert_eq!(on(""), ["bynk.queue.batch_not_queue"]);
    }

    #[test]
    fn a_batch_handler_needs_the_batch_parameter_and_the_batch_result() {
        assert_eq!(
            categories(
                "service w from queue(\"jobs\") {\n  on batch(j: Job) -> Effect[BatchResult] by Producer { BatchResult {} }\n}\n"
            ),
            ["bynk.queue.bad_params", "bynk.queue.no_dead_letter"]
        );
        assert_eq!(
            categories(
                "service w from queue(\"jobs\") {\n  on batch(items: List[Queued[Job]]) -> Effect[QueueResult] by Producer { Ack }\n}\n"
            ),
            [
                "bynk.queue.return_not_batch_result",
                "bynk.queue.no_dead_letter"
            ]
        );
    }
}
