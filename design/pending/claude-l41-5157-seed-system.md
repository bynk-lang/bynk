---
level: minor
changelog: A `system` case seeds a participant's agent with `seed shop.carts.Cart("c1") raw "{…}"`, and a `seed` after the instance has served a call is refused with `bynk.test.seed_after_use`
probes: diagnostic_coverage, emit_diagnostics, explained_codes, ts_writes
raises: ts_writes — the system seed helper is authored test-runtime TypeScript (agent_seed.ts) whose namespace hook writes through the harness state, with no typed emitter node for it (#5157)
---
