---
level: patch
probes: ts_writes, diagnostic_coverage, explained_codes
raises: ts_writes — the publisher's producer binding adds one `__QueueProducer` entry to the generated `Env` interface, written as a typed member by the existing binding table
changelog: A publisher's Worker declares a producer binding and an edge key for each subscriber's event queue, and a --context deploy of a queue-sending publisher is refused while a subscriber has no recorded consumer
---

## ADR: event-publisher-queue-bindings
title: A publisher binds each subscriber's event queue before it sends to it
summary: Slice 4a of durable event delivery: producer bindings, edge keys, the environment variable, and the ledger-backed deploy refusal, with nothing sent yet

**Context.** #3898 slice 4 cuts publishers over from the fan-out Durable Object to signed sends to each subscriber's event queue. Two things a send needs are not provided by the fan-out's bindings and would fail silently if the switch were made first: the edge key between a publisher and a subscriber (minted from Service Bindings and queue producers that sign for a consumer, so removing the fan-out's Service Binding removes the key), and the deployment environment the publisher qualifies queue names with at run time (written today only for Workers that consume a queue). A message sent before its subscriber's consumer exists waits only as long as the queue's retention (14 days on Workers Paid, 24 hours on Free) and is then deleted without trace.

**Decision.** (A) A publisher's Worker declares a `[[queues.producers]]` binding to each subscribing service's event queue, as a new binding kind (`EventQueueProducer`, named from the queue) that names the subscriber's context as the one it signs for, so `bynk deploy` mints the edge key through the same path a signed queue producer uses and provisions the queue before the push. (B) A Worker with a producer binding to a reserved event queue is told its environment (`__BYNK_ENVIRONMENT`), as a consumer is. (C) The ledger records, per environment, each Worker whose last push consumed an event queue. A `--context` deploy of a publisher that no longer delivers through the fan-out is refused (`bynk.deploy.event_subscriber_not_ready`) when a subscriber outside the run has no such record; `--force` sends anyway and the plan names the retention deadline. A publisher that still fans out needs no consumer first, so the refusal is inert until the cut-over removes the fan-out. (D) Nothing is sent to the new queues in this slice.

**Consequences.** Publishers gain producer bindings and, in a named environment, `__BYNK_ENVIRONMENT`; their emitted `wrangler.toml` and `env` types change, and a `--context` deploy of a publisher provisions its subscribers' event queues if they are absent. Behaviour of delivery is unchanged. The refusal gives the cut-over (slice 4b) its safety net before it lands, and an older ledger still reads (a Worker it does not list is treated as having no consumer).
