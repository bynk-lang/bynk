---
level: patch
changelog: A record literal in a service, agent or actor handler body whose type is unknown, opaque or not a record (`Json { a: 1 }`, `Colour { a: 1 }`) is now an error, `bynk.resolve.unknown_type`, `opaque_record_construction` or `not_a_record_type` as in a `fn`; it was accepted silently and compiled to TypeScript that failed `tsc` (#4719, case c)
---
