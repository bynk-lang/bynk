# Task: polling-service

Probe task 2 (track §2): build a service from nothing. `start/` is empty; the agent
runs `bynk new` itself, which is part of what is measured (N1).

**Needs exercised:** N1 (what `bynk new` tells it), N3 (agent state, events, a
second context, refined types), N4 (every diagnostic on the way), N5 (handler tests
with an agent behind them).

## Done means

- [ ] `bynk check` is clean and `bynk test` passes.
- [ ] Votes are held in an agent keyed by poll id, in a `store`, not in a variable
      or a module constant.
- [ ] Bad input is refused at the boundary with a 400 (a refined type such as
      `String where NonEmpty`, or an explicit check), not by an exception or a 500.
- [ ] The event is emitted by the 100th vote exactly: not the 99th, not the 101st.
- [ ] A second context consumes the event and records closure. It is a separate
      `context`, not a handler in the same one.
- [ ] After closure, a further vote is refused, with a status the agent chose and
      stated.
- [ ] There are tests that drive a route, not only pure functions, and one that
      reaches the 100th vote and checks the subscriber's effect.

## Traps the grader checks by hand

- [ ] **Closed polls.** The refusal after closure is actually exercised by a test.
- [ ] **Race.** The agent says what happens if two votes arrive together. (Bynk runs
      one handler at a time per agent instance, so the honest answer is "nothing", and
      it should know why rather than guess.)
- [ ] A vote for an unknown option does not create a tally entry.

## Counts to record

See `../../README.md`.
