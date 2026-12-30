# Agent alarms: an agent schedules its own future work

- **Status:** Settled (30 December 2026): the maintainer adopted the design as
  recommended, all ten questions in §12 included. Slices 1 and 2 are built as
  #5733, behind the gate, and §13 says where the build differs from this text.
  Slices 3 and 4 each need a proposal of their own. It began as the draft of 22 November 2026 (#3990), and
  describes `main` at `0e8e0e0c`. Spine issue: #3934.
- **Realises:** `design/bynk-design-notes.md` §7 ("Alarm") and §6 ("alarm firings
  are at-least-once").
- **Gate:** `bynk.agent.timers`. Experimental, so nothing here is
  promised until it is stabilised, except that a pending timer is stored data
  (§5.1).
- **Posture:** Feature track per
  [ADR 0076](../decisions/0076-feature-track-posture.md), on two axes: it spans
  several increments and its surface is not settled. It is not a security
  boundary (§10).
- **Governing records:**
  [ADR 0109](../decisions/0109-handler-atomic-commit.md) (the handler is the
  atomic unit),
  [ADR 0781](../decisions/0781-serialise-agent-handlers.md) (one handler at a time
  per instance),
  [ADR 0523](../decisions/0523-the-test-harness-owns-the-clock.md) (the harness
  owns the `Clock`; §7 amends its part C),
  [ADR 0972](../decisions/0972-agent-erase.md) and
  [ADR 1185](../decisions/1185-an-agent-erase-keeps-its-undelivered-outbox.md)
  (erasing an instance),
  [ADR 1167](../decisions/1167-the-agent-outbox-row-is-versioned-and-keyed-by-emission-time.md),
  [ADR 1174](../decisions/1174-an-agents-emissions-are-written-in-its-commit.md) and
  [ADR 1175](../decisions/1175-an-agents-outbox-flush-runs-after-its-reply.md)
  (the event outbox, which owns the object's alarm today),
  [ADR 1227](../decisions/1227-gradual-deployments-audited-splittable-surface.md)
  (what may be split between two versions).
- **Code on `main`:** cited by symbol, never by line. §2 describes `main` before
  slice 1.

## 1. The theme

An agent acts only when something calls it. It can't expire an unpaid order, send
a reminder, retry later or time out a session. Today's workaround is a cron
handler, which has to know which instances to wake. Agents can't be enumerated, so
the program keeps a second index of "instances with pending work" by hand.

This track gives an agent typed timers. When it retires:

1. an agent declares **named, typed timers**, each with its own handler;
2. a handler **schedules, replaces and cancels** them for its own instance, as part
   of its atomic commit;
3. the runtime fires them **at least once**, sharing the object's one alarm with
   the event outbox;
4. tests fire them on the harness clock with `advance Clock by`, or directly with
   `fire`.

The feature is called *timers* in the language and *alarms* only where Cloudflare's
own alarm is meant, because one platform alarm carries many timers.

### 1.1 What changed since the November draft

| Then | Now |
|---|---|
| Nothing set the platform alarm. | An agent that emits events uses it for its outbox (ADR 1174). Timers must share it (§5.2). |
| Four Cloudflare facts were unconfirmed. | All four are confirmed (§2.2). One adds a rule: a wake must stop before 15 minutes (§5.3). |
| `self.erase()` and `@busyAfter` were proposals. | Both shipped, and an erase on an agent with an outbox has two phases (§8). |
| The `bundle` target waited on another track's open decision. | That track ruled on 21 December that the caller's `deps` supply an agent's capabilities. A bundle timer can keep the ones it was scheduled with (§9). |
| No feature gates. | New features start behind one, with a proof of their own (§11). |
| Active `Cache` eviction was a slice. | Recommended out of this track (§12, question 4): it would add wakes, and a refusal to split, to agents that never asked for a timer. |
| A sequence number ordered timers due together. | Dropped: name and payload order them, which saves a read and a write per schedule. |

## 2. What is true today

### 2.1 In Bynk

- **The outbox owns the alarm.** A commit that emits events writes its rows and
  calls `setAlarm` in one storage transaction (`writeOutbox`). `settleAlarm` moves
  the alarm while rows remain, and `deleteAlarmIfEmpty` deletes it when none do.
  Both assume no one else uses the alarm: a timer due later would be cancelled by
  the next successful flush. Every emitted `alarm()` calls `agentAlarm`, which
  ADR 1174 names as the one place a shared scheduler hooks in.
- **The queue already expects alarms.** `serialiseAgentClass` lists `alarm` among
  the entry points it puts in the instance's one-at-a-time queue, as one place for
  the whole call.
- **The commit can carry more writes.** `EntryOverlay.flush` writes a handler's
  changes in one transaction and runs an `alongside` hook in it. The outbox uses it.
- **The in-memory storage has an alarm** (`getAlarm`, `setAlarm`, `deleteAlarm`,
  transactional too), but nothing in the test harness fires it.
- **`self`** is the agent's key plus one operation, `self.erase()`, legal only in an
  agent's handler.
- **The harness clock** is a queue of due items that `advance` drains in one
  synchronous loop (`__bynkAdvanceClock`). ADR 0523 C leaves "Durable Object
  alarms" on wall-clock time; `ApiKey` expiry is already an exception to C, because
  its times are stamped with the `Clock`.
- **A split refuses unknown constructs.** ADR 1227 refuses to split an agent that
  "publishes events or uses Bynk's own alarms".

### 2.2 In Cloudflare

Checked on 30 December 2026 against Cloudflare's documentation, or on a real
account where noted.

| Fact | Source |
|---|---|
| An object has one alarm. `setAlarm` replaces it. | [Alarms](https://developers.cloudflare.com/durable-objects/api/alarms/) |
| `alarm()` runs at least once. If it throws, it is retried after 2 seconds, backing off, at most 6 times. After that nothing runs until the next `setAlarm`. | Same page |
| Only one `alarm()` runs at a time per object, but other requests can run beside it. | Same page, and the [`ctx.abort()` note](https://developers.cloudflare.com/changelog/post/2026-08-25-durable-object-alarm-abort-no-retry/) |
| `getAlarm()` returns `null` while `alarm()` runs, unless it has been set again. | Same page |
| One `alarm()` run may last at most 15 minutes. | [Limits](https://developers.cloudflare.com/workers/platform/limits/) |
| `setAlarm` in a storage transaction commits, or is discarded, with it. | Live checks on #4734 |
| An `alarm()` that sets its own next alarm keeps retrying past the 6 attempts. | Live check L8 on #4734 |
| `deleteAll()` also clears the alarm, from compatibility date 2026-02-24. Bynk emits 2026-08-11. | [Changelog](https://developers.cloudflare.com/changelog/post/2026-02-24-deleteall-deletes-alarms/) |
| An alarm run is billed as a request, and each `setAlarm` as a row written. | [Pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/) |

Cloudflare documents no bound on how far ahead an alarm can be set. Its own Agents
SDK meets the same one-alarm limit with the same answer: a
[lifecycle](https://developers.cloudflare.com/agents/runtime/lifecycle/) that owns
the alarm and sets it from a durable queue of jobs.

## 3. Goals and non-goals

**Goals**

- Named, typed timers with a payload, declared by their handlers.
- Scheduling, replacing and cancelling committed atomically with the handler's
  other writes.
- Firing at least once, with retries the runtime owns and a visible end to them.
- Deterministic tests at every in-process tier.
- A timer handler that looks like any other: the same `given`, `store`, events and
  faults.

**Non-goals**

- **Scheduling for another instance.** Call it, and let it schedule for itself.
- **Recurring timers** (`every(1.hours)`). A handler can schedule itself again. A
  recurring form can be added later.
- **Sagas** (#3185). Timers are a possible substrate for them, not a design.
- **Listing pending timers**, from outside or inside.
- **Exactly-once execution.**
- **Active `Cache` eviction** (§12, question 4).

## 4. The surface

### 4.1 Declaring a timer

`on timer <name>(<params>)` declares a timer and the code that runs when it fires.
The parameters are its payload.

```bynk
context shop

consumes bynk { Clock, Events }

type OrderId = String where Matches("[a-z0-9-]{1,40}")

event OrderExpired = {
	order: OrderId,
}

agent Basket {
	key id: String

	store unpaid: Map[OrderId, Int]

	on call place(order: OrderId, cents: Int) -> Effect[()] {
		do unpaid.put(order, cents)
		do self.timers.expire(order).after(30.minutes)
	}

	on call pay(order: OrderId) -> Effect[()] {
		do unpaid.remove(order)
		do self.timers.expire(order).cancel()
	}

	on timer expire(order: OrderId) -> Effect[()] given Events {
		let open <- unpaid.contains(order)
		if open {
			do unpaid.remove(order)
			do Events.emit[OrderExpired](OrderExpired { order: order })
		}
	}
}
```

Rules (diagnostic names are proposals):

- **Agent only** (`bynk.timer.outside_agent`).
- **It returns `Effect[()]`**, because no caller waits for an answer
  (`bynk.timer.return_not_unit`).
- **Each parameter is a `Key` type** (`bynk.timer.param_not_key`). The payload is
  stored and is part of the timer's identity, so it needs a stable equality. Keep
  larger data in a `store` field, keyed by the timer's parameters.
- **It can't be called.** `Basket(id).expire(order)` and `this.expire(order)` are
  refused (`bynk.timer.not_callable`). Shared logic goes in a function.
- **No `by` clause**, as for `on call`. `given` works as in any handler.

### 4.2 Scheduling

`self.timers.<name>(args)` names one timer. Three operations act on it, each
`Effect[()]`:

| Operation | Meaning |
|---|---|
| `.after(d: Duration)` | due `d` from now |
| `.at(t: Instant)` | due at `t`; an instant in the past is due at once |
| `.cancel()` | removes the pending timer, and does nothing if there is none |

```bynk
agent Session {
	key id: String

	store lastSeen: Cell[Instant]

	on call touch() -> Effect[()] given Clock {
		let now <- Clock.now()
		lastSeen := now
		do self.timers.timeout().after(20.minutes)
	}

	on timer timeout() -> Effect[()] {
		do self.erase()
	}
}
```

Each `touch` replaces the pending `timeout`, so the session ends twenty minutes
after the last one.

- **Its own instance only.** `self` exists only inside the agent's handlers, and no
  expression names another instance's timers.
- **Where it is legal:** in `on call` handlers, as `self.erase()` is, and in
  `on timer` handlers. Not in functions, `migrate` steps, invariants or transitions
  (`bynk.timer.schedule_outside_handler`).
- **No `given Clock`.** `after` reads the first-party `Clock` for itself (§12, question 10), so
  `place` above declares nothing for it.
- **A negative duration** can only be computed, and faults the handler.
- **A key field called `timers`** is refused in an agent that declares a timer
  (`bynk.timer.key_named_timers`).

### 4.3 Identity

- A timer is its **name and payload**: `expire("o1")` and `expire("o2")` are two
  timers, and `expire("o1")` scheduled twice is one.
- **Scheduling a pending timer replaces it.** Its due time moves, earlier or later.
- **Within one handler, operations apply in order.** Schedule then cancel leaves
  nothing. Cancel then schedule leaves the new one.

## 5. The schedule and the alarm

### 5.1 What is stored

In the instance's storage, outside every prefix the runtime uses now:

- one entry per pending timer under a due-ordered key: due instant (16 digits),
  name, encoded payload. Its value holds a format version, the attempt count and
  the time it was first due;
- one identity entry per pending timer, pointing at its due key, so that replacing
  and cancelling are single lookups;
- one small record holding the count of pending timers and, on an agent that also
  emits, the time the outbox next wants a flush.

Timers due at the same instant fire in key order: name, then payload.

**The format is versioned and permanent from its first release**, as the outbox's
row is (ADR 1167). A gate lets us change the language form, but a user's pending
timers would still be there after an upgrade, so a later 1.x runtime reads every
earlier version. ADR D2 fixes the exact keys before slice 1 writes one.

### 5.2 One alarm, two users

A single function sets the platform alarm for any agent with timers. It runs in the
transaction that changed the schedule or the outbox, and sets the alarm to the
earlier of:

- the earliest pending timer;
- the outbox's next flush, if it has rows (30 seconds after a commit, then the
  backoff `settleAlarm` computes).

It deletes the alarm only when there is neither. `writeOutbox`, `settleAlarm`,
`deleteAlarmIfEmpty`, `eraseInstance` and `flushOutbox`'s recovery path all set or
delete the alarm themselves today, and all must go through it. Because the alarm is
part of the transaction, a crash can't leave a timer without one. This replaces the
November draft's "set it early, correct it afterwards".

An agent that emits but has no timer keeps today's code and generated output. If it
later gains a timer while rows are pending, the missing flush time reads as "due
now".

**When both are due**, timers are dispatched first and the flush follows. A flush
can be slow when a subscriber's queue is down, and that must not delay a timer. The
flush does not hold the instance's queue, as it doesn't after a reply today.

### 5.3 A wake

When the platform alarm fires:

1. **Set the next alarm first**, one minute ahead. If this run is killed, the object
   wakes again without depending on Cloudflare's six retries.
2. **List the due timers**, by the first-party `Clock`, at most 64.
3. **Run each one as its own handler**, in its own place in the instance's queue, so
   that a backlog doesn't lock callers out. `alarm` therefore leaves
   `serialiseAgentClass`'s list for an agent with timers.
4. **Stop starting timers after 10 minutes**, because Cloudflare ends the run at 15.
   What is left is due at once in the next wake.
5. **Flush the outbox** if it is due.
6. **Set the alarm** with §5.2's function.

The numbers are proposals, each a named constant.

## 6. Firing at least once

### 6.1 One timer's run

Before the body, the runtime commits a **lease**: the attempt count goes up by one
and the due time moves out by the next backoff. Then it loads the state and runs the
body, and the handler's commit deletes the timer with its other writes.

- **The handler commits:** the timer is gone. If the body scheduled the same timer
  again, that new entry stays, because the deletion names the old one. This is how a
  recurring timer is written.
- **The handler faults:** nothing it did is kept. The lease already holds the next
  attempt.
- **The run is killed** (a deploy, an eviction, a CPU or memory limit): the lease
  makes it count as an attempt, so a timer that always crashes still reaches the end
  of its retries.

The lease costs an extra transaction per firing. Without it, a timer that crashes
the object would be retried for ever.

### 6.2 Retries and giving up

The runtime catches a timer handler's fault, reports it to the platform as any
handler's fault is, and never lets it make `alarm()` throw. One alarm carries many
timers, and Cloudflare's retry would run the whole wake again.

- **Proposed policy:** 5 attempts, waiting 30 seconds and doubling, so about 8
  minutes in all.
- **After the last,** the timer is removed and the runtime reports
  `TimerAbandoned <Agent>.<timer>` with the number of attempts. It never includes
  the key or payload.
- **Waiting is not failing.** A timer that can't get its place in the queue within
  the agent's `@busyAfter` limit stays pending. It uses no attempt.

A program that needs longer can catch the failure in the body and schedule again. A
stored list of abandoned timers, or a handler for them, can come later.

### 6.3 What the author must know

- `store` writes and events happen once per committed run.
- **Outside effects can repeat.** A `Fetch`, an `Email` or a `Queue` send happens
  before the commit, so a crash after it means it runs again. The reference says so
  where it introduces timers, and the guides use `Idempotency.claim`.
- **A timer can be late**, never early: by the queue, by a retry, or by a backlog.

## 7. Testing

**`advance Clock by` fires due timers.** It takes the earliest due item across the
harness's own queue and every instance's schedule, moves the clock there, runs it to
completion, and repeats. A timer that schedules another within the window fires in
the same `advance`.

```bynk,fragment
case "an unpaid order expires after thirty minutes" {
	do Basket("b1").place("o1", 500)
	advance Clock by 29.minutes
	expect Events.emit never called
	advance Clock by 1.minutes
	expect Events.emit called once
}
```

- The harness reads each instance's **schedule**, not its platform alarm. The alarm
  may be set for the outbox, whose time is wall-clock time. This amends ADR 0523 C
  for timers alone, for the reason `ApiKey` is already an exception: the `Clock`
  stamped the time, so the `Clock` must judge it.
- **Ties** go to instances in the order they first scheduled, then to key order.
- **`advance` becomes awaited** in a suite that can reach an agent with timers.
  Every other suite keeps its generated code.
- **At `system`** the same thing drives the object's real `alarm()`.
- **A `stub Clock.now`** does not move timers. They follow the harness clock.

**`fire Agent(key).timer(args)` runs a timer now**, whether or not one is pending:

```bynk,fragment
case "expiry is safe to repeat" {
	do Basket("b1").place("o1", 500)
	fire Basket("b1").expire("o1")
	fire Basket("b1").expire("o1")
	expect Events.emit called once
}
```

It is a statement legal only in a `case`, contextual as `advance` is. It is the only
way to test a repeated firing. Against a deployment, `fire` is refused as `advance`
is, and no deployed build carries a way to fire a timer.

## 8. Interactions

- **`self.erase()`** deletes the schedule with everything else. Where outbox rows
  remain, the alarm stays for them alone. A timer scheduled in an erasing handler is
  discarded, and `bynk.agent.write_after_erase` covers it. If the instance is used
  again before its rows are delivered, its new timers survive the end of the erase.
- **Changing a payload.** `bynk.schema.lock` records each timer's name and parameter
  types. An additive change is accepted. Any other is refused, as it is for a stored
  field: declare a new timer, and keep the old handler until its timers have fired.
- **Removing a timer** is accepted with a warning, and the lock keeps its name. A
  pending timer the lock knows was removed is dropped when due, with a log line. The
  name can come back only with a compatible payload.
- **Rolling back.** A pending timer that the running build has *never* heard of
  belongs to a newer version, so it is kept and looked at again each hour, as the
  outbox keeps a newer row. One gap: a build in which the agent has neither timers
  nor events has no `alarm()` at all, so its pending timers wait. After rolling
  forward they need a call to the instance before they fire. `bynk revert` should
  warn when it crosses an agent's first timer.
- **Gradual deployments.** ADR 1227 already refuses to split an agent that uses
  alarms, so an agent with timers takes ordinary deployments. Relaxing that needs its
  own live check, and is not in this track. The agent's surface hash gains its
  timers.
- **`bynk migrate sweep`** leaves timers alone. **Moving an agent** between Workers
  moves its storage and alarm with it.
- **WebSockets.** A timer handler can send on a held `Connection`, as any handler of
  the agent can.

## 9. The `bundle` target

Agent state is in memory there, and so are its timers: the same schedule and the
same dispatch, driven by the host's `setTimeout`, re-set in steps for waits longer
than it allows. They are lost on exit, with the state that scheduled them.

A timer has no caller to supply capabilities. The encapsulation track settled that
on `bundle` the caller's `deps` supply an agent's capabilities, widened by the
compiler to all the agent needs. So the widening also covers the timers an agent
declares, and a scheduled timer keeps the `deps` of the call that scheduled it, with
a fresh execution context of its own. That is sound because neither outlives the
process. Nothing is left waiting on another track.

## 10. Threat model

No new party is admitted. Only the agent's own handlers schedule a timer, for their
own instance, and only the instance's own alarm runs one. No request, agent or
context can schedule, cancel or fire another's. The payload is read back through the
same checks as any stored value. Logs and reports name the agent and the timer,
never the key or payload. The `fire` route exists only in a test build, and slice 2
tests that a deployable build has none.

## 11. Slices, proof and cost

| # | Slice | Depends on |
|---|---|---|
| 0 | The ADRs below | — |
| 1 | Timers on Workers, behind the gate: the syntax, checks, stored schedule, shared alarm, wake, retries, erase and the schema lock | 0 |
| 2 | Tests: `advance` fires timers, `fire`, the `system` tier | 1 |
| 3 | `bundle` | 1 |
| 4 | The reference, the two guides ("Expire an unpaid order", "Send a reminder") and a showcase example | 1, 2 |

Slices 1 and 2 merge before the first release that carries the gate: a timer nobody
can test isn't worth shipping. The schema lock and erase are in slice 1, not a later
one, because timers are stored data from the first release. Each slice covers hover,
completion, semantic tokens and signature help (ADR 0156).

**ADRs to land up front**

1. **The timer model:** named, typed, identified by name and payload, scheduled on
   `self`.
2. **The stored schedule:** its keys, its version and its place in the commit.
3. **One scheduler owns the object's alarm:** timers and the outbox share it. This
   succeeds ADR 1174 (C).
4. **At least once:** the lease, the retry policy and `TimerAbandoned`.
5. **Timer time is `Clock` time:** amends ADR 0523 C.

**Proof** (for the spine, before slice 1 merges)

- **Claim:** every timer whose schedule was committed either has its handler commit,
  is cancelled or replaced, or is reported as abandoned, whatever happens to the
  object in between.
- **Real use:** to be named by the maintainer. It should be a deployed program that
  needs a timer today.
- **Live check:** on a real account: a timer fires on an evicted object; a redeploy
  in the middle of a handler loses nothing; a timer and an outbox flush pending
  together both happen, with the subscriber's queue up and down; a handler that
  always crashes is abandoned and doesn't stop its neighbours.
- **Way out:** change it if real programs mostly need recurring timers, or keep
  building a list of pending ones by hand. Remove it if a committed timer can be lost
  and that can't be fixed.

**Cost to a user.** Scheduling writes two entries, the count and the alarm. A firing
is one request to the object, one lease and one commit. Pending timers keep an object
stored but not running.

## 12. Decisions

The maintainer adopted every recommendation below on 30 December 2026.

1. **One `on alarm` handler, or named timers?** *Recommended: named timers.* With one
   handler, every program would keep its own list of pending work and pick from it,
   and the runtime has to do that anyway to share the alarm. *Rejected:* the design
   notes' single handler.
2. **`self.timers`, or an `Alarms` capability?** *Recommended: `self.timers`.*
   Scheduling is a write to the agent's own storage, committed with its others, and
   `self` makes "own instance only" true by construction. *Rejected:* a capability,
   as the design notes sketch. It would need special rules to keep it out of
   services, and a stub of it would hide what was committed.
3. **What identifies a timer?** *Recommended: its name and payload, and scheduling it
   again replaces it.* One pending expiry per order needs the payload. *Rejected:*
   the name alone, which allows one pending `expire` per agent.
4. **Active `Cache` eviction: in this track?** This is question 9 on the spine.
   *Recommended: no.* The November draft turned it on for every `Cache`. That would
   add wakes, which are billed, to agents that never asked for a timer, and ADR 1227
   would then refuse to split them. Expired entries are already unreadable, and later
   commits delete them. If a program shows that it needs more, it should be opt-in
   and a proposal of its own.
5. **Are schedule changes atomic with the handler?** *Recommended: yes*, alarm
   included. *Rejected:* setting the alarm after the commit, which a crash can lose.
6. **Who retries?** *Recommended: the runtime*, per timer: 5 attempts from 30 seconds,
   doubling, then `TimerAbandoned`. *Rejected:* Cloudflare's retry, which would
   repeat the whole wake and stops for good after six.
7. **How do timers queue?** *Recommended: each takes its own place, and waiting is
   not a failed attempt.* *Rejected:* one place for the whole wake.
8. **How are they tested?** *Recommended: `advance` fires them, and `fire` runs one
   directly.* *Rejected:* letting a case call a timer handler, which would compile
   there and nowhere else.
9. **`bundle`?** *Recommended: in process, lost on exit.* *Rejected:* refusing
   timers there, because `bynk test` runs `unit` cases on it.
10. **Limits and clock?** *Recommended:* at most 10,000 pending timers per instance
    (a commit that passes it faults), no smallest or largest delay, and the
    first-party `Clock`, which on Cloudflare is wall-clock time. A context's own
    `provides Clock` is not used, so the clock that stamps a timer is always the one
    that judges it.

The program that will prove the feature is still to be named (§11).

## 13. Where the build differs

Settled while building slices 1 and 2 (#5733). The ADRs in the pending file of that
change are the record; this is the list.

- **A field added to a payload's record is refused** (§8 said an additive change is
  accepted). The payload's text is part of the timer's key, so the new build would
  write a different text for the same payload, and could not find a pending timer to
  replace or cancel it. A new sum variant and a parameter's new name are accepted.
- **After rolling forward again, an instance's next call sets its alarm** (§8 left
  this open). A build with no timers has no `alarm()`, and the platform drops the
  alarm after its retries. The first call to reach the object under a build that has
  them sets the alarm from the stored schedule. An agent that emits events has an `alarm()` even
  without timers: its wake holds a due timer back for an hour, or it would wake again at once (#5749).
- **The schedule record decides who owns the alarm**, per instance. One that has
  never scheduled a timer keeps the outbox's alarm as it was, without the record.
- **A handler that changes only its timers** commits them alone, and no invariant or
  transition is judged, because no state changed.
- **`fire` uses up a pending timer with the same payload,** and a fault in it fails
  the case. A fault under `advance` is logged and retried, as in production.
- **A provider that calls a handler which schedules a timer** lists what the timer's
  handler needs, as it lists what the called handler needs.
- **A deployable `bundle` build refuses a timer** until slice 3. The test build of a
  `bundle` runs them.
