---
level: minor
changelog: Tail Workers (#3517) slice 1c, behind `bynk.tail`: `[deploy] tail_consumers` (and a worker group's own list) wires a Worker's trace events to a `from tail` context or a `foreign("…")` Worker as `[[tail_consumers]]`, `bynk deploy` uploads consumers first, `bynk.tail.unknown_consumer`, `no_handler`, `self_consumer` and `cycle` check the wiring per Worker, Cloudflare's Free-plan refusal (code 100150) is reported as `bynk.deploy.tail_needs_paid_plan`, and `bynk dev` and `bynk doctor` say what applies
probes: emit_diagnostics, diagnostic_coverage, explained_codes, ast_importers
---

## ADR: tail-slice1c-wiring
title: Tail Workers slice 1c: consumers in `bynk.toml`, Worker-level checks, the Free-plan refusal
summary: Records the manifest shape of `tail_consumers`, that a project-listed Worker is an observer, the Worker-level checks, deploy ordering, and the Free-plan mapping with no pre-flight

- **Provenance:** Slice 1, PR C of #3517 (lane L46). The coordinator's rulings of 11 December 2026 on wiring.
- **Shape:** `[deploy] tail_consumers = ["ops.logs", "foreign(\"audit-sink\")"]`. An entry is a qualified context name or `foreign("<worker>")`. A `[deploy.workers.<key>]` group's own `tail_consumers` **replaces** the project's for that Worker, and `[]` turns it off. Streaming consumers stay out of this slice: the Q12 key is `streaming_tail_consumers = [{ service = "…" }]`, to be added when built.
- **Observers:** a Worker whose every context the project's list names gets no project-level consumers, so a consumer never consumes its own events and two consumers never each other's. A group that mixes a consumer with another context keeps the list and is refused as `bynk.tail.self_consumer`. A group's own list is explicit and applies as written, so a loop through it is `bynk.tail.cycle`.
- **Resolution:** a context consumer is named by its Worker's script name (a group's `name`, or the dashed context name); a foreign consumer as written. A named environment qualifies a project consumer (`ops-logs-staging`) and keeps a foreign one, as for Service Bindings (`QualifiedTailConsumers`).
- **Checks, at Worker level:** `bynk.tail.unknown_consumer`, `no_handler`, `self_consumer` and `cycle`, and `bynk.tail.duplicate_service` for a group holding two `from tail` services (a Worker has one `tail` export). Attributed to `bynk.toml`, on the Workers target (as groups are). A `foreign("…")` consumer is a blind spot: Bynk cannot see its source, so a cycle through it is unseen; documented, not guessed at.
- **Deploy ordering:** a consumer of the build is an edge in the deploy order (`tails_to`), uploaded before the Workers that name it, because Cloudflare refuses a `tail_consumers` entry whose Worker does not exist. No Service Binding joins the two and no edge key is minted.
- **Free plan:** Cloudflare refuses `tail_consumers` on a Free account with code 100150 ("must have a subscription to the Workers Paid plan"), checking the plan before the consumer's existence (live check on a Free account). There is no reliable way to read the plan before the push, so there is **no pre-flight plan check**: the code is mapped after the push to `bynk.deploy.tail_needs_paid_plan`, and `bynk doctor` warns for any project whose manifest names consumers.
- **`bynk dev`:** one `wrangler dev` per context already starts a consumer context with the rest, and the processes find each other through the dev registry (slice 0's probe). It warns when a served Worker's consumer is not served, and notes a foreign consumer it does not start.
- **Deferred:** `bynk.tail.handler_called` (no call path reaches a `from tail` handler), streaming consumers, declarative filters, preview consumers, stack mapping.
