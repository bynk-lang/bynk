---
level: minor
probes: emit_diagnostics
changelog: `bynk/contractDiff` reports an agent class whose declaration sits in a file that does not parse as `unknown` (detail \"the file declaring it does not parse\", `loc` the one file that could declare it) instead of `breaking` \"recorded in the lock but no longer declared\", and the editor no longer reports `bynk.agent.class_removed` for it: a class in the middle of a `migrate from N` step with a hole, or behind a syntax error, no longer reads as deleted; a client that switches on `class` must handle the new `unknown` value, and a class no unparsed file could hold is still reported removed (#4987)
---
