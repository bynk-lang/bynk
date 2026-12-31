---
level: patch
surface: tooling, internal
changelog: `bynk test --mutate` no longer makes mutants that leave a name unbound; a history property that repeats a transition written with alternatives or a payload pattern is refused, as a plain one is; a stub's value can call a suite helper that decodes with `Json.decodeSql`; `r.cookies()` in a system suite is right when a consumed context has its own `Cookie`; a literal `if true` or `if false` always builds; and find references and rename cover a `store` cell read by a record shorthand
---
