---
level: patch
changelog: A bare `if` or `match` followed on the next line by `Effect.pure(…)`, or by a static call such as `Int.parse(…)` or `Duration.millis(…)`, now gets the `bynk.parse.bare_expression_statement` error and its hint, instead of the generic "expected `}`" (#5008)
---
