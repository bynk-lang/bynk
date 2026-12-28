---
level: minor
surface: experimental
changelog: A function in a context can call the context's agents by naming them in its `given` (`fn seatsLeft(id: String) -> Effect[Int] given Employer`), behind `[unstable] allow = ["bynk.given.agents"]` (#5698)
probes: emit_diagnostics, ts_writes, diagnostic_coverage, explained_codes
---

## ADR: fn-given-agents
title: A context function calls an agent it names in `given`
summary: The agent is named, its capabilities are not, and handlers name neither

**Context.** A step that several handlers share could use capabilities (ADR 0726), but not call
an agent, so any step that began by asking an agent something was copied into each handler
(#5534). An agent's own capabilities are never named by its callers (ADR 1265). The settled track
`design/tracks/fn-agent-calls.md` weighed `given`, an agent-typed parameter and an inferred reach.

**Decision.**

- **A. `given` names the agent.** A free function in a context may list agents of its own context
  in `given`, beside capabilities. One that calls an agent it does not name is
  `bynk.given.missing_for_agent_call`, with a fix. A function that calls it names the agent as
  well, by ADR 0726's rule B.
- **B. Handlers, providers and cases do not.** Each may already call any agent of its context, so
  naming one there would add nothing, and is refused (`bynk.given.unknown_capability`).
- **C. The agent's capabilities stay the agent's.** Neither the function nor its callers name
  them; the emitter widens `deps` through every function and agent handler in between. A provider
  lists them, as ADR 1265 has it for a direct call, through any number of functions.
- **D. A capability of the same name wins.** `given Clock` keeps meaning the capability in a
  context that also declares an agent `Clock`.
- **E. No reference type.** An agent is still not a type, a parameter or a value. A commons and a
  suite helper cannot name one.
- **F. Experimental**, behind `bynk.given.agents`.

**Consequences.** Signatures still say what a function reaches. A function is not a transaction:
each agent it calls commits on its own return, and a cycle through a function faults at run time
as one without it does, with no new static check. A function whose agents may call another context
takes the means to in its `deps`, which a provider does not have; that is the existing limit on a
provider that calls such an agent directly (#5706).
