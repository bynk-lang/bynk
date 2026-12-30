---
level: patch
surface: foundations, tooling
changelog: A record's shorthand field reads what its long form reads: `Snap { owner }` in an agent handler or invariant reads the `store` cell `owner` (it passed `bynk check` and generated code that failed `tsc`), and after a second `let` of the same name it takes the latest value, not the first. `cell := …` with a shorthand that reads the cell being written is `bynk.cell.self_reference`, like the long form. `bynk.transition.may_violate` follows `let … else` as the `match` it stands for, so it no longer warns about a move the pattern rules out, and neither it nor the editor's agent view shows the hidden name
---
