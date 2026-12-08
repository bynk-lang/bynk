---
level: minor
changelog: A test case seeds an agent from the record an earlier build wrote with `seed Cart("a") at 1 { owner: "ann", … }`, checked against the schema lock's snapshot of that version, so a `migrate from N` step can be proved; a participant's agent seeds the same way in a `system` suite
probes: diagnostic_coverage, emit_diagnostics, explained_codes
---
