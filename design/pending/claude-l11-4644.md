---
level: patch
changelog: A `system` suite that consumes a `bynk` type the context under test does not (`consumes bynk { EventEnvelope }`) no longer fails with an internal `missing_checker_fact` when it builds a record of that type with a static call among its fields, such as `Instant.fromEpochMillis(0)` inline
---

## ADR: a-suites-own-first-party-consumes-reach-the-build-and-the-view
title: A suite file's own `consumes` of a first-party unit injects the unit and puts the named types in a `system` view
summary: `inject_firstparty` reads a suite's `consumes`, and `integration_view` seeds the types the suite's consumes name

**Context.** #4644: in a `system` case, `EventEnvelope { …, emittedAt: Instant.fromEpochMillis(0), … }` failed with the internal `bynk.internal.missing_checker_fact` ("no receiver namespace for an instance call") when the suite itself had `consumes bynk { EventEnvelope }` and the context under test did not consume `bynk`; binding the instant to a local first worked. Two things were missing. A first-party unit is injected into a project only when a parsed unit consumes it, and a suite file's `consumes` was not read, so a project whose only consumer of `bynk` was the suite had no `bynk` unit at all. And the `system` harness view seeds first-party types from the participants' own consumes (#4619), not from the suite's. The record's type was then absent from the view, so its construction was left unchecked, and the static call among its fields recorded no callee and lowered as an instance call (#3400).

**Decision.** `inject_firstparty` also reads the `consumes` of a suite file, and `integration_view` seeds the view with the types a suite's `consumes` of a first-party unit names (every type for the whole-unit form), through `suite_first_party_consumes`, at both the check and the emit call site.

**Consequences.** A `system` suite may consume and build a first-party type the context under test does not. A project whose only `bynk` consumer is a suite now has the `bynk` unit injected, as one whose context consumes it does.
