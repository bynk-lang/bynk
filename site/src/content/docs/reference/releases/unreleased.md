---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.5.1**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5772** | `bynk faults` lists the faults of a project's deployed Workers, each at its `.bynk` line, from its copy of Bynk Faults; `[faults] url` in `bynk.toml` says where that is (experimental) |
| **#5769** | `bynk test --mutate` no longer makes mutants that leave a name unbound; a history property that repeats a transition written with alternatives or a payload pattern is refused, as a plain one is; a stub's value can call a suite helper that decodes with `Json.decodeSql`; `r.cookies()` in a system suite is right when a consumed context has its own `Cookie`; a literal `if true` or `if false` always builds; and find references and rename cover a `store` cell read by a record shorthand |
