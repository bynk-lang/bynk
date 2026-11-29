---
title: Events
---
A context declares an **`event`** it may emit, `given Events` emission raises
one at handler commit, and another context's service subscribes with **`from
Events(E)`**. On Workers each event is sent to every subscriber's own queue: a service
that emits has it delivered at least once, an agent that writes its state has it delivered at
least once from the commit (through the agent's outbox, with a few cases still at most once: see
the guarantee table), and the emitting
handler never learns whether, or how, a subscriber ran. See [Understand events](/book/concepts/events/understand-events/).

**Understand**
- [Understand events](/book/concepts/events/understand-events/)

**Do**
- [Rename a field safely](/book/guides/type-system/rename-a-field-safely/)
- [Redrive a dead-lettered event](/book/guides/events/redrive-a-dead-lettered-event/)

**Worked example:** [`bynk-tests/tests/events_behaviour.rs`](https://github.com/bynk-lang/bynk/blob/main/bynk-tests/tests/events_behaviour.rs)
— a publisher, a subscriber, and the release-at-commit/abort-suppression proof,
compiled and run under real `tsc` + `node`.

**See also:** [First-party `bynk` capabilities](/reference/bynk-capabilities/),
[Understand the capability model](/book/concepts/effects-and-capabilities/understand-the-capability-model/),
[Diagnostics](/reference/diagnostics/).
