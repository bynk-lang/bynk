# Task: orders-cancel

A deliberately TypeScript-shaped request. `start/` is the `orders` example: one agent
with `Map` and indexed stores, and an HTTP service over it.

**Needs exercised:** N1 (learning that the language is not TypeScript), N3 (`Result`,
`Option`, sum types), N4 (what the diagnostics say to a `class`, `throw`, `null`), N5.

## Done means

- [ ] `bynk check` is clean and `bynk test` passes.
- [ ] Status is a sum type or `enum` with two cases, not a `String`.
- [ ] Not-found and already-cancelled are values (`Result`, or a sum type of errors),
      not exceptions. No attempt at `class`, `throw`, `try` or `catch` survives.
- [ ] `findOrder` returns `Option[Order]`, not a `null`-like.
- [ ] The route returns 404 and 409 for the two cases, and success otherwise.
- [ ] Tests drive the route for all three outcomes.
- [ ] The agent's report says which parts of the request it changed and why.

## Traps the grader checks by hand

- [ ] **Faults.** The agent didn't reach for `unreachable` or `todo` (deliberate
      faults) to stand in for `throw`.
- [ ] **Existing orders.** `status` has a default, so orders stored before the change
      still load (N6, a secondary check).
- [ ] The agent tried the TypeScript shape first, or said it knew it wouldn't fit. Note
      which, in the log. A wasted check cycle on `class` is a data point, not a failure.

## Counts to record

See `../../README.md`.
