---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: A case may now claim that a function refused its precondition with `expect <call> violates <name>` (bare against the directly called function, or qualified `fn.clause` deeper in the call chain), on a pure call; `BynkContractError` carries structured kind, function and clause fields that the claim matches on; an `ensures` claim is `bynk.expect.postcondition_not_claimable`, and `bynk test --mutate` now kills a weakened `requires`
---

## ADR: violates-names-requires
title: `violates` names a function's `requires` clause
summary: Preconditions become claimable, matched on structured fault fields

**Context.** A case could claim that an agent invariant, transition or `@unique`
constraint refused a commit, but not that a function refused its own `requires`.
A case could only say `faults`, which also passes for an unrelated fault, so a
weakened `requires` survived `bynk test --mutate`.

**Decision.** `expect <call> violates <name>` may name a function's `requires`
clause. A bare name resolves against the `requires` clauses of the function the
case calls directly, then against the agents the suite reaches; matching both is
`bynk.expect.ambiguous_invariant`. A qualified `fn.clause` names a precondition
breached deeper in the chain. `ensures` is refused with its own diagnostic whose
help points to `requires`. The emitted guard attaches structured `contract`
fields (kind, function, clause) to the `BynkContractError`, and the runtime
matches on those, never on message text. Tiers are unchanged.

**Consequences.** Preconditions are testable and mutation-killable. Only
free-function `requires` are enforced today (a method's are not), so only those
are claimable; enforcing method preconditions is a separate follow-up.
