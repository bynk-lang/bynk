//! The `queue` entry's event-queue dispatch (#3898, slice 3b): a `from Events(E)` service's Worker
//! consumes its compiler-owned event queue (`emitter::event_queues`).
//!
//! Each message is handed to the runtime's `__bynkEventQueueDeliver` (`runtime/src/queue_admit.ts`,
//! `deliverEventMessage`), which verifies it as signed by the event's owner before anything is
//! decoded (D2), claims its `eventId` for the subscriber (D11), and acknowledges, retries or
//! dead-letters it (D5, D9). What the entry knows at compile time it passes in: the subscriber's
//! qualified name, the event, its owner, the dead-letter producer binding, the payload's
//! deserialiser and the compose surface's subscriber method. (The legacy `/_bynk/event/` route that
//! once called the same method is gone: #3898 slice 8.)

use super::wire::deserialise_call;
use crate::emitter::RuntimeUse;
use crate::emitter::event_queues::{EventQueue, event_queues};
use crate::ts_build::{
    arrow, as_expr, await_expr, block, call, const_, expr_stmt, ident, if_, member, return_,
    str_lit, strict_eq,
};
use bynk_check::symbols::UnitTable;
use bynk_ts::{TsExpr, TsParam, TsStmt, TsType};
use std::collections::BTreeMap;

/// One subscribing service the entry consumes the event queue of.
#[derive(Debug, Clone)]
pub(super) struct EventQueueRoute {
    queue: EventQueue,
    /// The qualified subscriber, `<context>.<service>`: the D11 key's consumer.
    subscriber: String,
    /// The context declaring the event, the only sender admitted.
    owner: String,
    payload: bynk_syntax::ast::TypeRef,
}

/// The event queues `context` consumes, with the owner of each event (`owners`, by service). A
/// service whose owner is unknown, or whose `on event` handler is missing, has no route.
pub(super) fn collect_event_queue_routes(
    context: &str,
    table: &UnitTable,
    owners: &BTreeMap<String, String>,
) -> Vec<EventQueueRoute> {
    event_queues(context, table)
        .into_iter()
        .filter_map(|queue| {
            let owner = owners.get(&queue.service)?.clone();
            let handler = table
                .services
                .get(&queue.service)?
                .handlers
                .iter()
                .find(|h| {
                    matches!(
                        bynk_model::lower_handler_kind_ir(&h.kind),
                        bynk_model::IrHandlerKind::Event
                    )
                })?;
            Some(EventQueueRoute {
                subscriber: format!("{context}.{}", queue.service),
                owner,
                payload: handler.params.first()?.type_ref.clone(),
                queue,
            })
        })
        .collect()
}

/// `const __ev = __bynkEventQueueRoute(["<queue>", …], batch.queue, env);` and then `if (__ev ===
/// "<queue>") { for (const msg of batch.messages) await __bynkEventQueueDeliver(…); return; }`,
/// one per route. A Worker is built once for every environment, so the route is the one whose
/// name in the environment `bynk deploy` writes into `__BYNK_ENVIRONMENT` is exactly
/// `batch.queue` (`qualify_event_queue`), never one whose name is only a prefix of it (#4662). A
/// batch no route takes falls through to the project's own queues. `batch.queue` is also the
/// name the publisher signed for, and so the one passed on.
pub(super) fn event_queue_dispatch(routes: &[EventQueueRoute], ru: &RuntimeUse) -> Vec<TsStmt> {
    if routes.is_empty() {
        return Vec::new();
    }
    let batch_queue = || member(ident("batch"), "queue");
    let names = TsExpr::array(
        routes
            .iter()
            .map(|route| str_lit(route.queue.queue.clone()))
            .collect(),
    );
    let mut out = vec![const_(
        "__ev",
        call(
            ident("__bynkEventQueueRoute"),
            vec![
                names,
                batch_queue(),
                as_expr(ident("env"), TsType::named("unknown")),
            ],
        ),
    )];
    out.extend(routes.iter().map(|route| {
        let q = &route.queue.queue;
        let ours = strict_eq(ident("__ev"), str_lit(q.clone()));
        let mut spec_entries = vec![
            ("subscriber".to_string(), str_lit(route.subscriber.clone())),
            ("event".to_string(), str_lit(route.queue.event.clone())),
            ("owner".to_string(), str_lit(route.owner.clone())),
            (
                "deadLetter".to_string(),
                str_lit(super::dead_letter_binding(q)),
            ),
        ];
        // #3898 (slice 7, D5): the subscriber's own `retries` and `retryDelay`, which the entry
        // reads in place of the defaults (3 retries, 10 seconds) when it settles a fault.
        let delivery = &route.queue.delivery;
        if let Some(retries) = delivery.retries {
            spec_entries.push(("retries".to_string(), crate::ts_build::num_lit(retries)));
        }
        if let Some(delay) = delivery.retry_delay_secs {
            spec_entries.push((
                "retryDelaySeconds".to_string(),
                crate::ts_build::num_lit(delay),
            ));
        }
        let spec = TsExpr::object(spec_entries);
        let decode = arrow(
            vec![TsParam::new("p", Some(TsType::named("__JsonValue")))],
            deserialise_call(&route.payload, &ident("p"), "$.payload", ru),
        );
        let run = arrow(
            vec![
                TsParam::new("payload", Some(TsType::named("unknown"))),
                TsParam::new("envelope", Some(TsType::named("unknown"))),
            ],
            call(
                member(ident("surface"), route.queue.service.clone()),
                vec![ident("payload"), ident("envelope")],
            ),
        );
        let report = arrow(
            vec![TsParam::new("e", Some(TsType::named("unknown")))],
            call(ident("__bynkReportFault"), vec![ident("ctx"), ident("e")]),
        );
        let deliver = expr_stmt(await_expr(call(
            ident("__bynkEventQueueDeliver"),
            vec![
                ident("msg"),
                batch_queue(),
                spec,
                as_expr(ident("env"), TsType::named("unknown")),
                report,
                decode,
                run,
            ],
        )));
        if_(
            ours,
            block(vec![
                TsStmt::for_of(
                    "msg",
                    member(ident("batch"), "messages"),
                    block(vec![deliver]),
                    None,
                ),
                return_(None),
            ]),
        )
    }));
    out
}
