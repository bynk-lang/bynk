---
level: patch
changelog: A `system` suite that consumes a `bynk` type under an alias (`consumes bynk { EventEnvelope as Env }`) now has that type checked under the alias, so building it with a static call among its fields, such as `Env { …, emittedAt: Instant.fromEpochMillis(0), … }`, no longer fails with an internal `missing_checker_fact`
---

## ADR: a-suites-aliased-first-party-selection-is-filed-under-its-alias
title: A `system` suite's aliased `consumes` selection of a first-party type enters the view under the alias
summary: `suite_first_party_consumes` carries each selected item's alias, and `integration_view` files the type under the name the suite uses

**Context.** #4659, found while reviewing #4644: the view seeded from a suite's `consumes` named the exported type only. For `consumes bynk { EventEnvelope as Env }` the view got `EventEnvelope`, not `Env`, so `Env { … }` was an unknown type in the view, its construction was left unchecked, and the static call among its fields hit the same internal `missing_checker_fact`.

**Decision.** `suite_first_party_consumes` returns, for a braced selection, each item as (exported name, name in the suite, the alias if there is one), and `integration_view` files the exported type's declaration under the name in the suite, as the consumed-context walk does.

**Consequences.** An aliased selection behaves as an unaliased one in a `system` suite. No behaviour changes for suites that do not alias.
