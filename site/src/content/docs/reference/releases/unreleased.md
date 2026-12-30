---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.4.0**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5747** | A record's shorthand field reads what its long form reads: `Snap { owner }` in an agent handler or invariant reads the `store` cell `owner` (it passed `bynk check` and generated code that failed `tsc`), and after a second `let` of the same name it takes the latest value, not the first. `cell := …` with a shorthand that reads the cell being written is `bynk.cell.self_reference`, like the long form. `bynk.transition.may_violate` follows `let … else` as the `match` it stands for, so it no longer warns about a move the pattern rules out, and neither it nor the editor's agent view shows the hidden name |
| **#5741** | A flag group inside a regex pattern, such as `(?i:…)`, or a group name used twice, such as `(?<y>a)|(?<y>b)`, draws the new warning `bynk.types.regex_needs_newer_node`, because Node 22 throws when it builds the pattern. Put the flags at the start, as in `(?i)…`, and give each group its own name. A later 1.x release will refuse both ([#5735](https://github.com/bynk-lang/bynk/issues/5735)) |
| **#5738** | An agent can schedule its own future work: a named, typed `on timer` handler, scheduled with `self.timers.expire(order).after(30.minutes)` and stored with the handler's commit. In tests `advance Clock by` runs the timers that fall due and `fire` runs one at once. On the `workers` target, behind `[unstable] allow = ["bynk.agent.timers"]` (#5733) |
