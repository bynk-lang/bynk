---
level: patch
changelog: `bynk test --mutate` no longer generates a mutant that only weakens an `ensures`, `invariant` or `transition` (no case can fail it, so it only ever reported as a survivor), and `[test.mutate] exclude` can name a rule clause (`unit.decl.clause_name`, or `unit.decl.ensures` for every clause of a kind), with an error for a clause that does not exist
---
