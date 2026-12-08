---
level: minor
probes: ts_writes
changelog: A contracted function is attacked by `bynk test` whenever the generator can draw every parameter, a record, sum type, list, set, map or `Option` included, not only primitives, so a false `ensures` over a record is now found (a function that was silently unattacked can start to fail); a sum with a refined-`Int` payload no longer fails `tsc` in a generated `for all` or contract attack; a contract failure prints each argument and `result` readably, a string quoted and a `Result` as `Err(Declined)`, not `[object Object]` (closes #5214, #5228)
---
