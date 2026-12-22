---
level: patch
surface: tooling
changelog: The sequence diagram shows the calls inside a `.race(…)`/`.within(…)` and draws a `par { … }` and a `.race(…)` as parallel blocks
---

`bynk/sequenceModel` now walks the receiver of an `Effect` method (`.within`, `.race`) and the
operands of `.race`, so a capability call inside them is a lifeline call rather than dropped.
A `par { … }` statement is a block of kind `Par` with one branch per binding, and a `.race(…)`
a block of kind `Race` with one branch per operand, each branch labelled by its source text.
A client that does not know the kinds draws them as an `alt` over the branch labels.
