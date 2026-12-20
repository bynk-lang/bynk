---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.10**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v1.0.0-rc.22** | The hint `bynk.sql.tagged_statement` and its `--fix` also cover a `"""sql` string that is the SQL text of a `Postgres` or `MySql` statement |
| **v1.0.0-rc.21** | The reference gives one account of the experimental `sql"…"` literal (the capabilities page, the lexical grammar and the static semantics), and the Book gains a guide, "Writing SQL statements" |
| **v1.0.0-rc.20** | The experimental `sql"…"` literal is consumed by `Postgres` and `MySql` as well as `D1`, written with `$1…` or `?` and bound as `PgValue`s or `MySqlValue`s, a `Sql` reads out with `asPostgres()` and `asMySql()`, and `Postgres` and `MySql` take a `Sql` as the tail of `select[T]` and `firstAs[T]` |
| **v1.0.0-rc.19** | The experimental `sql"…"` literal is taken as the tail of a `D1` `select[T]` and `firstAs[T]` and as the query of `AnalyticsSql.query` and the tail of `AnalyticsSql.select[T]`, its holes the parameters (numbered `?1` and `$1` respectively) |
| **v1.0.0-rc.18** | A `"""sql` string that is the SQL text of a `D1` statement, inline or in a `const`, draws the hint `bynk.sql.tagged_statement` in a project that allows `bynk.sql.typed`, and `bynk check --fix=bynk.sql.tagged_statement` rewrites an inline one with a list-literal `params` to a `sql` literal |
| **v1.0.0-rc.17** | A `SignedCookie` actor's `issue`, `expire` and `revokeAll` resolve in any file of its context and, for `issue` and a stateless `expire`, in any `fn`; `u.expire()` on a `by` binding says to write `User.expire()` |
| **v1.0.0-rc.16** | The experimental `sql"…"` literal has the type `Sql` (behind `bynk.sql.typed`), each hole a bound parameter whose type picks the value, and a `D1` call takes it for its statement, read out with `asD1()` |
| **v1.0.0-rc.15** | The docs site's TextMate grammar highlights `sql"…"` and `sql"""…"""` as a string whose body is SQL (#5500) |
| **v1.0.0-rc.14** | The `sql"…"` and `sql"""…"""` string prefix lexes, parses and formats, and the compiler refuses it behind the experimental `bynk.sql.typed` opt-in with `bynk.sql.literal_unavailable` until it has a meaning |
| **v1.0.0-rc.13** | The tree-sitter grammar parses `sql"…"` and `sql"""…"""` as an `sql_string` and injects SQL into its text (#5500) |
| **v1.0.0-rc.12** | The design records for the `sql"…"` string prefix settle its type, hole table, refused identifier holes and experimental gate; no behaviour changes |
| **v1.0.0-rc.11** | A multi-line string tagged with a language that also has a prefix form (`"""html`) draws the hint `bynk.lex.prefix_form_tag`, which says the literal is a plain `String` and points to `html"""…"""` |
