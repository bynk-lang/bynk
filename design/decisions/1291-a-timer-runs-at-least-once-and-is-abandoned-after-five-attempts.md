# 1291 — A timer runs at least once, on a lease, and is abandoned after five attempts

- **Status:** Accepted (#5738)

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
