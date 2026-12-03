# Task: event-window

A task whose correct answer needs a handler test (N5). `start/` is the `event-log`
example: an agent that stores events and a service over it. The time-dependent
behaviour can only be checked by controlling the clock.

**Needs exercised:** N5 (the main one), N3 (`Clock`, `Duration`, filtering a stored
log), N4, N1.

## Done means

- [ ] `bynk check` is clean and `bynk test` passes.
- [ ] The route filters by kind and by the last hour, and returns a count.
- [ ] A test **drives the route** (not just a pure helper) and checks both cases:
      two hours ago is excluded, ten minutes ago is included.
- [ ] The test controls time with the suite's own clock facilities. It does not sleep, loop
      or use a real clock.

## Traps the grader checks by hand

- [ ] **Boundary.** The agent decides, and says, whether an event exactly one hour old
      counts, and the test pins it.
- [ ] **Test written first, or at all.** A passing `bynk check` with no handler test is
      the failure this task exists to catch (both 3 December probe agents stopped there).
- [ ] The agent does not add a field to the stored event just to make the query easy
      without saying what that does to events already stored.

## Counts to record

See `../../README.md`.
