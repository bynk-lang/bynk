---
level: minor
changelog: `bynk eval` reports the outcome of every `expect` in a snippet beside its value, each at its own line and column in the snippet, and exits 1 when one failed (#3776)
---

## ADR: eval-soft-expectations
title: A `bynk eval` snippet's `expect` records its outcome and goes on
summary: Soft expectations under `bynk eval` only, positions in the snippet, the value kept

**Context.** A snippet may hold `expect` lines, and it runs as a synthetic unit-tier case. A case ends at its first failed `expect`, so `bynk eval` reported one failure as a runtime error with no value, in the synthetic file's position, and never ran the later expectations. A notebook client matched failures to lines by their text and re-ran the snippet once per failure.

**Decision.** Under the eval build only, each `expect` statement is wrapped to record its outcome and continue: the check runs in a `try`, a pass or a caught `ExpectationError` is written as an `eval-expect` line of the runner's stream, and anything that is not an `ExpectationError` is rethrown, so a fault still ends the run. `bynk test` lowers `expect` as before and still stops at the first failure. The driver maps each record's position through the splice, with or without `--suite`, so `line` and `col` are the snippet's own, and the result gains `expectations` beside the value. The value is still reported when only expectations failed; the exit status is 1 when one did.

**Consequences.** One `bynk eval` returns the value and every expectation's outcome, and a client no longer matches text or re-runs. An `expect` that guards later code without binding (`expect x is Some(_)` before a use of `x`) lets that code run against a bad value, so a later fault can follow a failed expectation; the fault is reported with the expectations recorded before it. A failed `expect … is P(x)` that binds names ends the run instead, since `x` would be read off a value that did not match. An `expect` written as an expression (a `match` arm's `expect false`) is not recorded and still ends the run at its first failure. Grammar, checker rules, `bynk test` and the deployed runtime are unchanged.
