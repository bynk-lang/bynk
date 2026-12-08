---
level: minor
changelog: A typed `seed` writes a field of any stored type the lock records, as a literal of that type, so a `migrate` step can be tested from a record whose fields hold `Option`, `Result`, lists, sets, maps, records and sums; a record is written `{ field: value }`, a sum variant by name (`Paid { amount: 7 }`), and `bynk.test.seed_unknown_variant` and `bynk.test.seed_not_a_literal` name a variant the stored type lacks and a value that is computed
probes: diagnostic_coverage, emit_diagnostics, explained_codes, ast_importers
---
