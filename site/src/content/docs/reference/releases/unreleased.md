---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.4.0**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5759** | a context that renames a type of `bynk` (`consumes bynk { Cookie as Biscuit }`) can build one, attach it with `withCookie`, and exchange it with a context that calls it something else |
| **#5758** | An `on ANY(…)` pass-through route answers `401` or `403` when its actor refuses the caller, where it answered `500`, and its generated Worker type-checks. A `SignedCookie` actor on such a route no longer applies its cross-site check to `GET`, `HEAD` and `OPTIONS`; every other method is still checked |
| **#5756** | A service that takes or returns a type from `bynk` or another first-party adapter, such as a `Cookie`, can be called from another context. Before, the generated TypeScript named the type through the called context, which does not export it, and the build failed with `bynk.codegen.tsc_failed` |
| **#5751** | The browser build of the compiler (`bynk_wasm_bg.wasm` in `bynk-web-<tag>.tar.gz`) is optimised for size, about a third smaller than in 1.4.0. The 1.4.0 module was over the 25 MiB that Cloudflare accepts for one static asset, so the playground could not deploy it |
| **#5752** | In an agent handler, a parameter, `let`, pattern binding or lambda parameter hides a `store` `Cell` of the same name, as it already hid a `Map`, `Set`, `Cache` or `Log`. Before, the generated code read the cell and ignored the local, without a warning. `owner := owner` with a parameter `owner` now writes the parameter to the cell |
| **#5747** | A record's shorthand field reads what its long form reads: `Snap { owner }` in an agent handler or invariant reads the `store` cell `owner` (it passed `bynk check` and generated code that failed `tsc`), and after a second `let` of the same name it takes the latest value, not the first. `cell := …` with a shorthand that reads the cell being written is `bynk.cell.self_reference`, like the long form. `bynk.transition.may_violate` follows `let … else` as the `match` it stands for, so it no longer warns about a move the pattern rules out, and neither it nor the editor's agent view shows the hidden name |
| **#5741** | A flag group inside a regex pattern, such as `(?i:…)`, or a group name used twice, such as `(?<y>a)|(?<y>b)`, draws the new warning `bynk.types.regex_needs_newer_node`, because Node 22 throws when it builds the pattern. Put the flags at the start, as in `(?i)…`, and give each group its own name. A later 1.x release will refuse both ([#5735](https://github.com/bynk-lang/bynk/issues/5735)) |
| **#5738** | An agent can schedule its own future work: a named, typed `on timer` handler, scheduled with `self.timers.expire(order).after(30.minutes)` and stored with the handler's commit. In tests `advance Clock by` runs the timers that fall due and `fire` runs one at once. On the `workers` target, behind `[unstable] allow = ["bynk.agent.timers"]` (#5733) |
