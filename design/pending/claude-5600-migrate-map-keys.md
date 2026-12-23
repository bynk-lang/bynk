---
level: patch
surface: foundations
probes: ast_importers
changelog: A `migrate from` step reads an old `store Map` keyed by a `Bool`, `Instant`, `Duration`, `Decimal`, `Bytes`, `Option`, `List`, record or sum, whose entries used to fault the load with `RehydrationViolation` (#5600)
---
