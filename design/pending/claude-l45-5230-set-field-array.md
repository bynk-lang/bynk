---
level: patch
changelog: A `Set` stored directly as an agent field's value (a `Cell[Set[T]]`, or a `Set` as the value of a `Map`, `Cache` or `Log`) is now stored as an array, like a nested set, so a migration, a typed seed and a `raw` seed read and write the same shape; state already stored as a native set still loads, and a typed `seed` of a `Cell[Set[T]]` field is no longer refused with `bynk.test.seed_unsupported_type`
---
