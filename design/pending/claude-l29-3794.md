---
level: minor
changelog: `bynk-lsp` offers **Add migration from version N** on `bynk.agent.non_additive_state_change`, writing the agent's `migrate from N` step from the shape `bynk.schema.lock` recorded (#3794)
---

## ADR: migration-step-code-action
title: A code action writes the migration step for a non-additive agent state change
summary: Server-side, holes not guesses, placed with the agent; the editor surface gains one code action and nothing else

**Context.** A non-additive change to an agent's `store` (`bynk.agent.non_additive_state_change`) needs a `migrate from N` step, and the author had to read the old shape out of `bynk.schema.lock` to write it. The lock records each version's structure and the checker already knows which fields changed.

**Decision.** (A) The action is server-side, in `bynk-lsp`: only the toolchain has the lock's structure and the migration form, so a client would re-derive both. It compares the lock's current version of the class with the live `store` shape (`agent_snapshot`, now public) by the same rule `check_step` applies. (B) It copies what is provably the same and never invents a value: unchanged fields are left out (the language carries them), a retyped or new field gets `field := _` with a comment, a removed field is listed in a commented `drop` beside its place in the old type, and a changed `Set`, `Log` or `Cache` field gets the only thing a step can do with it, `drop`. The old record type is spelled only for plain types; a stored record or sum, which the lock records structurally with its names erased, is left as `_` with the recorded structure in a comment. The step is not finished until the holes are filled and each removed field is read or dropped (a `_` does not parse; a removed field alone fails `migrate_incomplete`), so the action carries no re-check; the tests fill the holes and require the project to check and the reconcile to accept the change. (C) The type goes below the agent and the step after its `store` fields, invariants, transitions and any migration already there. Nothing is offered when a step from that version exists or the lock does not record the class. The lock is only read.

**Consequences.** ADR 0156's tooling delta: code actions gain one; hover, completion, semantic tokens and signature help are unchanged, as are the grammar, the checker's rules and the runtime.
