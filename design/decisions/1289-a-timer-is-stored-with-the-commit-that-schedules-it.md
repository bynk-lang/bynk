# 1289 — A timer is stored with the commit that schedules it, in a versioned format the schema lock guards

- **Status:** Accepted (#5738)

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
