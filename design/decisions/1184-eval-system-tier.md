# 1184 — `bynk eval --tier system` runs the snippet as a synthetic `system` case

- **Status:** Accepted (v0.879)

**Context.** A route's refined inputs are enforced at the HTTP boundary: a violation is a `400 RefinementViolation` before the handler runs. A unit-tier snippet, the only tier `bynk eval` ran, cannot exercise it: a bad literal is a compile error, and `Wire(…)` is refused outside the system tier (`bynk.test.wire_needs_system`).

**Decision.** Option A. `--tier system` builds the snippet as the one case of a synthetic `suite <unit> as system`, which runs under the same runtime `bynk test` uses for that tier. `Wire(…)` stays a boundary-level tool of the system tier and the unit tier means what it did. The result document is the same: the value, `expectations`, and diagnostics mapped to the snippet. An `HttpOutcome[T]` is reported as the handler's `HttpResult` shape when it ran, and as `{variant: "Rejected", status, rejection, detail}` when the router refused the call, with the status from a table the emitter holds beside the checker's `BOUNDARY_REJECTIONS` (a unit test keeps the two kinds in step). With `--suite`, the suite that holds the snippet is the unit's `system` suite.

**Consequences.** The tier keeps its meaning, and a snippet or a notebook can prove a route's own rejection. A system evaluation builds and runs the project's workers, so it is slower than a unit one. Grammar, checker rules, `bynk test` and the deployed runtime are unchanged.
