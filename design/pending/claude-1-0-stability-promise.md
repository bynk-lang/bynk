---
level: patch
surface: internal
changelog: The Reference gains [Stability and compatibility](/reference/stability/), which says what 1.x promises not to break, and a release page whose increments break nothing now says there is nothing to change
---

## ADR: agent-capabilities-are-not-named-by-callers
title: A handler that calls an agent does not name the agent's capabilities
summary: An agent handler's `given` belongs to the agent; a calling handler neither declares it nor is charged for it, and a provider lists it because it is built with only its own `given`

**Context.** An agent handler declares the capabilities it uses (`on call touch() given Clock`).
The agent-capability-encapsulation track (#5543) settled, on 21 December 2026 (Q2, Q4), that a
caller does not name them. The rule has to be written down before 1.0.0: programs rely on leaving
the clause out, so requiring it later would break them. The rest of the track waits until after
1.0.

**Decision.**

- A service handler or an agent handler that calls an agent does not declare the capabilities the
  agent's handler uses, and the requirement ledger does not count them against it.
- Something else supplies them. On Workers the Durable Object builds its own providers. In a
  library bundle the emitter widens the calling handler's `deps` type, and the host's composition
  supplies the value (the track's B0). A module-level holder (B1a) stays possible later as an
  optional addition.
- `identity` and `by` never cross to an agent (ADR 0127), and the execution context and the events
  callback are still passed per call in a bundle.
- **A provider is the exception today.** It is constructed with exactly the capabilities in its
  `given`, so one that calls an agent lists what the agent's handler needs, or is refused with
  `bynk.provider.agent_call_undeclared_capability`. The track's wording, "a caller never names
  them", did not account for this. Dropping the requirement later accepts more programs, so it can
  be done in a 1.x release.

**Consequences.** A 1.x release cannot start requiring a calling handler to declare an agent's
capabilities. A plain `fn` cannot call an agent yet; when it can (#5534), the same rule applies to
it, through the track's slice S1. The positive fixtures `328_agent_given_workers` (Workers) and
`1966_derived_kv_bundle` (bundle) hold the rule on both targets, and `requirements_ledger.rs` holds
that the caller is not charged. This closes the remark in ADR 0127
that the boundary awaits the track.
