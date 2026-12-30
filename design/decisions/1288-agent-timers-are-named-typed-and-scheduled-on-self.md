# 1288 — An agent declares named, typed timers and schedules them on `self`

- **Status:** Accepted (#5738)

**Context.** An agent acted only when something called it, so work for later needed a cron handler and
a hand-kept index of the instances to wake. `design/tracks/agent-alarms.md` settled the design (#3934).
`design/bynk-design-notes.md` had sketched one alarm handler and an `Alarms` capability.

**Decision.**

- **A. Named handlers.** `on timer <name>(payload) -> Effect[()]` in an agent declares a timer. It
  shares one set of names with the agent's `on call` handlers. One `on alarm` handler would make every
  program keep its own list of pending work, which the runtime has to keep anyway to share the platform's
  one alarm.
- **B. `self.timers.<name>(payload)`** followed by `.after(d)`, `.at(t)` or `.cancel()` changes the
  schedule. The three links are one form: neither `self.timers` nor a timer without its operation is a
  value. It is legal in `on call` and `on timer` handlers, for the running instance alone. It is not a
  capability, because it is a write to the agent's own storage.
- **C. The name and payload identify a timer.** Scheduling a pending one moves it. So each parameter is
  a `Key` type.
- **D. Nothing calls a timer.** Logic it shares with a call goes in a function. A test runs one with
  `fire`.
- **E. Capabilities follow the handler's reach.** A timer's `given` is the agent's own, as for `on call`.
  A handler that schedules a timer reaches what the timer needs, so a provider that calls one lists it
  too (ADR 1265). A handler that only cancels does not.
- **F. Workers first.** A deployable `bundle` build refuses an agent with a timer until that slice is
  built. `bynk test` runs timers for either target.
- **G. Experimental**, behind `bynk.agent.timers`.

**Consequences.** A recurring timer is written by scheduling it again from its own handler. There is no way
to list pending timers, or to schedule for another instance.
