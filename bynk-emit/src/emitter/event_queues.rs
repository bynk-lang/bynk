//! Durable event delivery, slice 3b (#3898): each `from Events(E)` service's compiler-owned
//! event queue, as its Worker consumes it.
//!
//! One place answers "which event queues does this context consume", so the Worker's
//! `[[queues.consumers]]` (`workers_emit`), its bindings (the dead-letter producer and
//! `D1_IDEMPOTENCY`, `bindings.rs`) and its `queue` entry (`workers_entry/event_queue.rs`) agree by
//! construction. The names are the default environment's (`bynk_project::environment`); a named
//! environment's `[env.<name>]` block qualifies both queues as it qualifies any consumer's
//! (`wrangler/environment.rs`, `QualifiedQueues`).

use bynk_check::symbols::{QueueDelivery, UnitTable};
use bynk_check::worker_bindings::WorkerBinding;
use bynk_project::environment::{event_dead_letter_queue_name, event_queue_name};

/// D5: the retries an event queue's consumer is configured with (Cloudflare's default). The
/// runtime's `EVENT_QUEUE_RETRIES` must agree: the entry logs the last attempt as dead-lettered.
pub(crate) const EVENT_QUEUE_RETRIES: i64 = 3;

/// One subscribing service's event queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventQueue {
    /// The subscribing service.
    pub(crate) service: String,
    /// The event it subscribes to.
    pub(crate) event: String,
    /// Its event queue, in the default environment.
    pub(crate) queue: String,
    /// Its event dead-letter queue, in the default environment.
    pub(crate) dead_letter: String,
    /// #3898 (slice 7, D5): the service's `delivery { }` settings; `deadLetter` is refused on an
    /// events service, so `dead_letter` here is always empty. An unset key keeps its default.
    pub(crate) delivery: QueueDelivery,
}

/// Every `from Events` service of `context` with its queues, sorted by queue name.
pub(crate) fn event_queues(context: &str, table: &UnitTable) -> Vec<EventQueue> {
    let mut out: Vec<EventQueue> = table
        .services
        .iter()
        .filter_map(|(service, decl)| {
            let bynk_syntax::ast::ServiceProtocol::Events { event_type, .. } = &decl.protocol
            else {
                return None;
            };
            let bynk_syntax::ast::TypeRef::Named(event) = event_type else {
                return None;
            };
            let queue = event_queue_name("default", context, service)?;
            let policy = decl.delivery.as_ref();
            Some(EventQueue {
                service: service.clone(),
                event: event.name.clone(),
                dead_letter: event_dead_letter_queue_name("default", context, service)?,
                delivery: QueueDelivery {
                    queue: queue.clone(),
                    retries: policy.and_then(|p| p.retries()),
                    retry_delay_secs: policy.and_then(|p| p.retry_delay_secs()),
                    dead_letter: None,
                    batch_size: policy.and_then(|p| p.batch_size()),
                    batch_wait_secs: policy.and_then(|p| p.batch_wait_secs()),
                    concurrency: policy.and_then(|p| p.concurrency()),
                },
                queue,
            })
        })
        .collect();
    out.sort_by(|a, b| a.queue.cmp(&b.queue));
    out
}

/// #3898 (slice 4a): the binding a publisher's send reads for one subscriber's event queue. Keyed
/// by the queue's name, so two subscribers never share a name that means two queues, and a Worker
/// group's members never collide.
pub(crate) fn event_producer_binding(queue: &str) -> String {
    // A queue name is lowercase letters, digits and `-`, so mapping `-` to `_` is one-to-one.
    format!(
        "{}{}",
        bynk_project::env_protocol::EVENT_QUEUE_BINDING_PREFIX,
        queue.to_uppercase().replace('-', "_")
    )
}

/// The producer binding of every subscribing service of an event `publisher` declares, sorted by
/// queue name: through it the publisher signs for the subscriber's context and sends to the
/// subscriber's event queue. Slice 4a declares them (the queue, the edge key and the Worker's
/// environment); the sends follow in 4b.
pub(crate) fn event_producer_bindings(
    publisher: &str,
    plan: &super::compose::events::EventPlan,
) -> Vec<WorkerBinding> {
    let mut out: Vec<WorkerBinding> = plan
        .published_by(publisher)
        .flat_map(|(event, subs)| subs.iter().map(move |sub| (event, sub)))
        .filter_map(|(event, sub)| {
            let queue = event_queue_name("default", &sub.context, &sub.service)?;
            Some(super::bindings::event_queue_producer(
                event_producer_binding(&queue),
                queue,
                (
                    sub.context.clone(),
                    publisher.to_string(),
                    event.to_string(),
                ),
                sub.guard.as_ref().map(route_guard_json),
            ))
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// A JSON string literal: a pattern's `String` value may hold any character, including a control
/// one, which JSON requires escaped.
fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// #3898 (D6, slice 6): a subscriber's guard as the JSON of a route's `guard`:
/// `{"when":[["<field>","int"|"str"|"bool"|"tag",<value>],…],"schema":[lo|null,hi|null]}`, each
/// part present only when the subscription has it. The runtime's `routeAccepts` reads it.
fn route_guard_json(g: &bynk_model::EventRouteGuard) -> String {
    use bynk_model::{EventRouteGuardValue as V, SchemaVersionIr};
    let quote = json_string;
    let mut parts = Vec::new();
    if !g.fields.is_empty() {
        let tests: Vec<String> = g
            .fields
            .iter()
            .map(|(field, value)| {
                let (kind, v) = match value {
                    V::Int(n) => ("int", n.to_string()),
                    V::Str(s) => ("str", quote(s)),
                    V::Bool(b) => ("bool", b.to_string()),
                    V::Tag {
                        discriminant,
                        variant,
                    } => ("tag", format!("{},{}", quote(discriminant), quote(variant))),
                };
                format!("[{},\"{kind}\",{v}]", quote(field))
            })
            .collect();
        parts.push(format!("\"when\":[{}]", tests.join(",")));
    }
    if let Some(schema) = g.schema {
        let bound = |b: Option<i64>| b.map_or("null".to_string(), |n| n.to_string());
        let (lo, hi) = match schema {
            SchemaVersionIr::Exact(n) => (Some(n), Some(n)),
            SchemaVersionIr::Range { lo, hi } => (lo, hi),
            SchemaVersionIr::Any => (None, None),
        };
        parts.push(format!("\"schema\":[{},{}]", bound(lo), bound(hi)));
    }
    format!("{{{}}}", parts.join(","))
}

/// The name of the `[vars]` entry that carries a publisher's routing table (the runtime's
/// `EVENT_ROUTES_VAR`).
pub(crate) const EVENT_ROUTES_VAR: &str = bynk_project::env_protocol::EVENT_ROUTES;

/// #3898 (4b): the routing table of a Worker's publishers, as the JSON `[vars]` carries it to the
/// runtime's `sendEvents`: `{ "<publisher>": { "<event>": [{ binding, queue, context }, …] } }`,
/// built from the Worker's own producer bindings, so the config and the table cannot disagree. A
/// publisher is a key because a Worker group holds several, and two may declare an event of one
/// name. `None` when the Worker sends to no subscriber.
pub(crate) fn event_routes_json(bindings: &[WorkerBinding]) -> Option<String> {
    use bynk_check::worker_bindings::BindingSource;
    use std::collections::BTreeMap;
    // Every string here is a context, an event, a queue or a binding name: identifiers, `.`, `-`,
    // so quoting needs no escapes, but a stray `"` or `\` is escaped rather than left to break the JSON.
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut table: BTreeMap<&str, BTreeMap<&str, Vec<String>>> = BTreeMap::new();
    for b in bindings {
        let BindingSource::EventQueueProducer {
            queue,
            signs_to,
            publisher,
            event,
            guard,
        } = &b.source
        else {
            continue;
        };
        table
            .entry(publisher)
            .or_default()
            .entry(event)
            .or_default()
            .push(format!(
                "{{\"binding\":{},\"queue\":{},\"context\":{}{}}}",
                quote(&b.name),
                quote(queue),
                quote(signs_to),
                guard
                    .as_ref()
                    .map(|g| format!(",\"guard\":{g}"))
                    .unwrap_or_default()
            ));
    }
    if table.is_empty() {
        return None;
    }
    let publishers: Vec<String> = table
        .iter()
        .map(|(publisher, events)| {
            let events: Vec<String> = events
                .iter()
                .map(|(event, routes)| format!("{}:[{}]", quote(event), routes.join(",")))
                .collect();
            format!("{}:{{{}}}", quote(publisher), events.join(","))
        })
        .collect();
    Some(format!("{{{}}}", publishers.join(",")))
}

/// Whether `table` declares a subscribing service, and so claims each delivery's `eventId` in
/// `D1_IDEMPOTENCY` (D11).
pub(crate) fn subscribes(table: &UnitTable) -> bool {
    table
        .services
        .values()
        .any(|s| matches!(s.protocol, bynk_syntax::ast::ServiceProtocol::Events { .. }))
}

/// Each event queue's `[[queues.consumers]]` settings: its compiler-owned dead-letter queue, the
/// subscriber's `retries` (3 unset, Cloudflare's), and any `retryDelay`, `batchSize`, `batchWait`
/// and `concurrency` it wrote. The entry delays each retry itself (`retryDelay × attempts`, 10
/// seconds unset), so an unset `retryDelay` writes no `retry_delay`.
pub(crate) fn event_queue_deliveries(queues: &[EventQueue]) -> Vec<QueueDelivery> {
    queues
        .iter()
        .map(|q| QueueDelivery {
            retries: Some(q.delivery.retries.unwrap_or(EVENT_QUEUE_RETRIES)),
            dead_letter: Some(q.dead_letter.clone()),
            ..q.delivery.clone()
        })
        .collect()
}

/// Each event queue's `__BYNK_DLQ_<QUEUE>` producer binding, through which the entry dead-letters
/// a verified message it cannot decode (#3878's mechanism, D5).
pub(crate) fn event_dead_letter_bindings(queues: &[EventQueue]) -> Vec<WorkerBinding> {
    queues
        .iter()
        .map(|q| super::bindings::dead_letter_producer(&q.queue, q.dead_letter.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bynk_check::worker_bindings::BindingSource;

    /// A context with no subscriber has no event queue and needs no claim database.
    #[test]
    fn a_context_without_subscribers_has_no_event_queue() {
        let table = UnitTable::default();
        assert!(event_queues("shop.ledger", &table).is_empty());
        assert!(!subscribes(&table));
    }

    /// D5: the consumer dead-letters to its own queue after Cloudflare's three retries, and its
    /// dead-letter producer is keyed by the event queue's name.
    #[test]
    fn each_event_queue_dead_letters_to_its_own_queue() {
        let q = EventQueue {
            delivery: QueueDelivery::default(),
            service: "OnPlaced".into(),
            event: "Placed".into(),
            queue: event_queue_name("default", "shop.ledger", "OnPlaced").unwrap(),
            dead_letter: event_dead_letter_queue_name("default", "shop.ledger", "OnPlaced")
                .unwrap(),
        };
        let [d] = event_queue_deliveries(std::slice::from_ref(&q))
            .try_into()
            .unwrap();
        assert_eq!(d.retries, Some(3));
        assert_eq!(d.dead_letter.as_deref(), Some(q.dead_letter.as_str()));
        assert!(q.queue.starts_with("bynk-ev-") && q.dead_letter.starts_with("bynk-dl-"));
        let [b] = event_dead_letter_bindings(std::slice::from_ref(&q))
            .try_into()
            .unwrap();
        assert_eq!(
            b.name,
            crate::emitter::workers_entry::dead_letter_binding(&q.queue)
        );
        assert!(
            matches!(b.source, BindingSource::QueueDeadLetter { queue } if queue == q.dead_letter)
        );
    }

    /// #3898 (4a): a publisher holds one producer binding per subscribing service, named by the
    /// queue, signing for the subscriber's context; a context with no subscriber holds none.
    #[test]
    fn a_publisher_binds_each_subscribers_event_queue() {
        use super::super::compose::events::{EventPlan, EventSubscription};
        let mut plan = EventPlan::default();
        plan.subscriptions.insert(
            ("shop.orders".to_string(), "Placed".to_string()),
            vec![EventSubscription {
                context: "shop.ledger".to_string(),
                service: "OnPlaced".to_string(),
                wants_envelope: false,
                guard: None,
                retries: None,
            }],
        );
        let [b] = event_producer_bindings("shop.orders", &plan.clone())
            .try_into()
            .unwrap();
        let queue = event_queue_name("default", "shop.ledger", "OnPlaced").unwrap();
        assert_eq!(b.name, event_producer_binding(&queue));
        assert!(b.name.starts_with("__BYNK_EVQ_BYNK_EV_"));
        assert!(matches!(
            b.source,
            BindingSource::EventQueueProducer { queue: q, signs_to, .. }
                if q == queue && signs_to == "shop.ledger"
        ));
        assert!(event_producer_bindings("shop.ledger", &plan).is_empty());
    }

    /// D6 (slice 6): a route carries its subscriber's guard, in the form the runtime's
    /// `routeAccepts` reads; a subscription that filters nothing carries none.
    #[test]
    fn a_route_carries_the_subscribers_guard() {
        use bynk_model::{EventRouteGuard, EventRouteGuardValue as V, SchemaVersionIr};
        let guard = EventRouteGuard {
            fields: vec![
                ("rush".into(), V::Bool(true)),
                ("id".into(), V::Str("a\"b".into())),
                ("n".into(), V::Int(-3)),
                (
                    "kind".into(),
                    V::Tag {
                        discriminant: "type".into(),
                        variant: "paid-plan".into(),
                    },
                ),
            ],
            schema: Some(SchemaVersionIr::Range {
                lo: Some(2),
                hi: None,
            }),
        };
        assert_eq!(
            route_guard_json(&guard),
            r#"{"when":[["rush","bool",true],["id","str","a\"b"],["n","int",-3],["kind","tag","type","paid-plan"]],"schema":[2,null]}"#
        );
        let control = EventRouteGuard {
            fields: vec![("s".into(), V::Str("a\nb\\c\u{1}".into()))],
            schema: None,
        };
        assert_eq!(
            route_guard_json(&control),
            r#"{"when":[["s","str","a\nb\\c\u0001"]]}"#
        );
        let only_version = EventRouteGuard {
            fields: Vec::new(),
            schema: Some(SchemaVersionIr::Exact(4)),
        };
        assert_eq!(route_guard_json(&only_version), r#"{"schema":[4,4]}"#);

        let binding = |guard: Option<String>| {
            super::super::bindings::event_queue_producer(
                "__BYNK_EVQ_X".into(),
                "bynk-ev-x".into(),
                ("ledger".into(), "shop".into(), "Placed".into()),
                guard,
            )
        };
        let guarded = event_routes_json(&[binding(Some(route_guard_json(&only_version)))]).unwrap();
        assert!(guarded.contains(r#""guard":{"schema":[4,4]}"#), "{guarded}");
        let plain = event_routes_json(&[binding(None)]).unwrap();
        assert!(!plain.contains("guard"), "{plain}");
    }
}
