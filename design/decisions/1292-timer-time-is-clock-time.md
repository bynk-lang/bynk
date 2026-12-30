# 1292 — A timer is due by the first-party `Clock`, so a test's clock runs it

- **Status:** Accepted (#5738)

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
