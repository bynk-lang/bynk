---
level: patch
changelog: Internal cleanup of the agent store emitter's dead record-agent branches; emitted code is byte-identical
---

## ADR: agent-store-emitter-has-no-record-agent-branch
title: The agent store emitter no longer carries a record-agent branch
summary: Every agent is a store agent, so the hard-coded `is_store_agent` flag and its empty else branches are removed

**Context.** Record agents (an agent whose state is a `state` record read through `currentState`) no longer exist; `agent_store.rs` kept `let is_store_agent = true` and five `if is_store_agent { … } else { empty }` selections, plus comments that still described a record agent.

**Decision.** The flag and the five dead branches are removed, and the two comments that described record agents now say every agent is a store agent. No emitted byte changes: the full `it` suite verifies with no golden change.

**Consequences.** One less way for the store layout to read as optional. The checker's `agent_state_ty` is live (it types `self.state` for handlers) and stays.
