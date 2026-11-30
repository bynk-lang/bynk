# 1141 — A `system` suite's aliased `consumes` selection of a first-party type enters the view under the alias

- **Status:** Accepted (v0.845.1)

**Context.** #4659, found while reviewing #4644: the view seeded from a suite's `consumes` named the exported type only. For `consumes bynk { EventEnvelope as Env }` the view got `EventEnvelope`, not `Env`, so `Env { … }` was an unknown type in the view, its construction was left unchecked, and the static call among its fields hit the same internal `missing_checker_fact`.

**Decision.** `suite_first_party_consumes` returns, for a braced selection, each item as (exported name, name in the suite, the alias if there is one), and `integration_view` files the exported type's declaration under the name in the suite, as the consumed-context walk does.

**Consequences.** An aliased selection behaves as an unaliased one in a `system` suite. No behaviour changes for suites that do not alias.
