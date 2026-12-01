---
level: patch
probes: emit_diagnostics
changelog: A suite that selects a consumed type of the name of one of `bynk`'s unselected exports (`consumes registry.admission { Refusal }`) now resolves it as a context does, and its test module no longer binds both; selecting one name from two units in a suite is `bynk.consumes.name_conflict`, not a TypeScript redeclaration (#4784)
---
