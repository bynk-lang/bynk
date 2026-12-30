---
level: minor
surface: experimental, tooling, internal
changelog: An agent can schedule its own future work: a named, typed `on timer` handler, scheduled with `self.timers.expire(order).after(30.minutes)` and stored with the handler's commit. In tests `advance Clock by` runs the timers that fall due and `fire` runs one at once. On the `workers` target, behind `[unstable] allow = ["bynk.agent.timers"]` (#5733)
probes: emit_diagnostics, ast_importers, diagnostic_coverage, explained_codes
---

## ADR: agent-timers-are-named-typed-and-scheduled-on-self
title: An agent declares named, typed timers and schedules them on `self`
summary: A timer is its name and payload, belongs to one instance, and cannot be called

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

## ADR: a-timer-is-stored-with-the-commit-that-schedules-it
title: A timer is stored with the commit that schedules it, in a versioned format the schema lock guards
summary: Two entries per pending timer, one schedule record, and `bynk.schema.lock` records each payload

**Context.** A schedule that commits apart from the state can be lost or orphaned by a crash. And a
pending timer is stored data: it is still there after an upgrade, whatever the gate says.

**Decision.**

- **A. In the commit.** A handler's changes are staged in order and written in the storage transaction
  that writes its state, with the alarm. A handler that faults schedules nothing. One that changes only
  its timers commits them alone, and judges no invariant or transition, since no state changed.
- **B. The format.** `t/d/<due, 16 digits>/<name>/<payload>` holds a version, the attempts and the first
  due time. `t/i/<name>/<payload>` holds that key. The record `t` holds a version, the count of pending
  timers and when the outbox next wants the alarm. It is permanent from its first release: a later
  runtime reads every earlier version.
- **C. The lock.** `bynk.schema.lock` records each timer's name and payload (lock version 5, written only
  for a project with timers). A changed payload is refused (`bynk.timer.payload_changed`). The payload's
  text is part of the key, so a field added to a record in it is a change too, even with a default,
  because cancelling or replacing would no longer find what is pending. A new sum variant and a
  parameter's new name are not. A removed timer warns, and its name stays recorded.
- **D. A timer unknown to the build** came from a newer one: it is kept, and looked at each hour. One the
  lock knows was removed is dropped when due, and logged.
- **E. Limits.** At most 10,000 pending timers per instance, and the platform's 2 KiB for one key.

**Consequences.** Scheduling costs a few rows written. A rollback to a build whose agent has no timers leaves
them stored and not run: each instance's alarm is set again at its next call after rolling forward, or, where
the older build's agent emits events and so has an alarm, looks again each hour. `bynk revert` warns. An agent with timers cannot be in a gradual deployment (ADR 1227).

## ADR: one-scheduler-owns-an-agents-alarm
title: Timers and the event outbox share one alarm through one scheduler
summary: The alarm is the earlier of the next timer and the next flush. Succeeds ADR 1174 C

**Context.** A Durable Object has one alarm. ADR 1174 C gave it to the outbox, and asked that any later
user share it through a common scheduler.

**Decision.**

- **A.** For an agent with timers, one function sets the alarm, in the transaction that changed the
  schedule or the outbox, to the earlier of the earliest timer and the outbox's next flush. It deletes it
  when there is neither. This succeeds ADR 1174 C.
- **B.** Whether the instance has a schedule record decides it: an instance that has never scheduled
  a timer keeps the outbox's alarm exactly as it was, and an agent with no timers keeps its output.
- **C. A wake** first sets the alarm a minute ahead, so a wake that is killed is followed by another. It
  runs at most 64 due timers, each in its own place in the instance's queue, starts none after 10 minutes,
  and then flushes the outbox if that is due.
- **D.** `self.erase()` removes the schedule. While outbox rows remain, the alarm stays for them.

**Consequences.** A slow flush does not delay a timer, and a backlog of timers does not lock callers out.

## ADR: a-timer-runs-at-least-once-and-is-abandoned-after-five-attempts
title: A timer runs at least once, on a lease, and is abandoned after five attempts
summary: The runtime owns the retries, one timer at a time

**Context.** The platform retries a failed alarm six times, and then stops until something sets it again.
One alarm carries many timers, so its retry would run them all again.

**Decision.**

- **A. A lease.** Before a timer's body runs, a transaction counts the attempt and moves the timer to its
  next one. The body's own commit removes the timer. So a body that faults, or an object that is killed
  in one, leaves the timer pending, and one that always crashes the object still runs out of attempts.
- **B. Five attempts**, 30 seconds apart and doubling. Then the timer is removed and
  `TimerAbandoned <Agent>.<timer>` is logged with the number of attempts, never the key or payload.
- **C. A fault stays with its timer.** It is logged (`TimerFaulted`) and the wake goes on.
- **D. Waiting is not an attempt.** A timer that cannot get its place within the agent's busy limit is
  put back as it was.

**Consequences.** `store` writes and events happen once per committed run. An outside effect made before the
commit can repeat, and the reference says to claim it.

## ADR: timer-time-is-clock-time
title: A timer is due by the first-party `Clock`, so a test's clock runs it
summary: `advance` runs due timers and `fire` runs one at once. Amends ADR 0523 C

**Context.** ADR 0523 C left Durable Object alarms on wall-clock time in a test, as nothing in the
language set one.

**Decision.**

- **A.** A timer is stamped and judged by the first-party `Clock`. A context's own `provides Clock` and a
  `stub Clock.now` do not change it. This amends ADR 0523 C for timers alone, as an `ApiKey`'s times
  already are; an outbox flush stays on wall-clock time.
- **B. `advance Clock by`** runs the timers that fall due on the way, earliest first, with the clock at
  each one's time. A fault there is logged and retried as in production, and does not fail the case.
- **C. `fire Agent(key).<timer>(args)`** runs a timer now, pending or not, and uses up a pending one with
  the same payload. Its fault fails the case. It is a statement of a `case`, and `fire` is contextual.
- **D.** At `system` both reach the participant's own object. Against a deployment both are refused, and
  no deployed build has a way to run a timer from outside.

**Consequences.** A suite that can reach an agent with timers awaits `advance`. Every other keeps its generated
code.
