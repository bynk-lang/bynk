---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: The experimental `sql"…"` literal is consumed by `Postgres` and `MySql` as well as `D1`, written with `$1…` or `?` and bound as `PgValue`s or `MySqlValue`s, a `Sql` reads out with `asPostgres()` and `asMySql()`, and `Postgres` and `MySql` take a `Sql` as the tail of `select[T]` and `firstAs[T]`
---
