# 1290 — Timers and the event outbox share one alarm through one scheduler

- **Status:** Accepted (#5738)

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
