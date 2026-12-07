---
level: minor
changelog: A test case seeds an agent instance's stored record with `seed Cart("a") raw "{…}"`, so a case can start from a record an earlier build wrote and prove a `migrate` step or the version-marker checks
probes: ast_importers, diagnostic_coverage, emit_diagnostics, explained_codes
---

## ADR: test-seeding-agent-state
title: A test case seeds an agent instance's stored record, which the real load chain then reads
summary: The `seed` statement: typed against the lock plus a raw form, per case, loading only through `loadState`, at unit, integration and system, refused under `--against`

**Context.** A test could not start an agent from stored records written under an earlier schema version, so it could not prove a `migrate` step, nor that old records still load after a type changes (#5157; the S0 onboarding baseline fell back to Node scripts over the build output). The state-migrations track fixed what such a record is: the `__v` marker inside the record under `"state"`, absent meaning version 1 (ADR 0545), the `bynk.schema.lock` snapshots, and the load chain (marker check, nearest `migrate` step, zero-merge, validation). The maintainer accepted every fork of the proposal on 7 December 2026.

**Decision.**

- **A. Typed, with a raw escape hatch.** The primary form is a typed record checked against the lock's snapshot for a version (`seed <instance> at N { … }`); the second, `seed <instance> raw <json>`, writes JSON as given for what a typed record cannot say: a newer `__v`, a malformed marker, a record with no marker. The raw form is the first increment; the typed form follows in the same feature.
- **B. Per case.** A `seed` is a statement of a `case` body, applied before the case first touches the instance. Agent state is already fresh per case, so a seed lasts for its case. A `seed` anywhere else, a `property` included, is `bynk.test.seed_outside_case`.
- **C. Seeding writes only the record.** It puts the `"state"` record into the instance's storage and loads nothing. The instance's first call runs the real `loadState`, so the migration chain is the production one and the test adds no second load path. The helper is a test-runtime module (`agent_seed`), spliced into a test module that uses a `seed`: a deployable bundle carries no way to write an instance's storage.
- **C′. No `Agent.peek` in this increment.** Reading the stored record back is a separable question with its own surface and tier rules.
- **D. Tiers.** Allowed at `unit`, `integration` and `system`; refused under `--against` (`bynk.test.remote_unsupported_seed`), where a deployment's storage is out of the runner's reach. This increment covers an agent that is in scope in the case, which is the target's own context at `unit` and `integration`; a participant's agent at `system` follows. `bynk.test.seed_outside_case` and `bynk.test.remote_unsupported_seed` are shared with the D1 seeding of #3563, so the `bynk.test.seed_*` family has one set of codes.
- **E. The instance is `Agent(key)`.** The agent class applied to its key, as a call of the agent writes it; anything else is `bynk.test.seed_not_an_instance`. `seed` and `raw` are contextual words, lexed as identifiers and read as keywords only in a `seed <Ident>` statement, so a binding or a function named `seed` or `raw` keeps working.

**Consequences.** A case can prove the ADR 0545 fault paths (`NewerSchema`, `NoMigrationPath`) and the no-marker load today, through a handler call and `expect … faults`. The first increment writes whatever JSON it is given, so a test that seeds a layout the build never wrote (a collection field in the wrong storage form) fails at load, as a record would in production. Typed seeding, the participant forms at `system`, and `Agent.peek` are later increments of the same proposal.
