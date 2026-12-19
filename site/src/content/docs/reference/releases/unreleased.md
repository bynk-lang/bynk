---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.10**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v1.0.0-rc.16** | The experimental `sql"…"` literal has the type `Sql` (behind `bynk.sql.typed`), each hole a bound parameter whose type picks the value, and a `D1` call takes it for its statement, read out with `asD1()` |
| **v1.0.0-rc.15** | The docs site's TextMate grammar highlights `sql"…"` and `sql"""…"""` as a string whose body is SQL (#5500) |
| **v1.0.0-rc.14** | The `sql"…"` and `sql"""…"""` string prefix lexes, parses and formats, and the compiler refuses it behind the experimental `bynk.sql.typed` opt-in with `bynk.sql.literal_unavailable` until it has a meaning |
| **v1.0.0-rc.13** | The tree-sitter grammar parses `sql"…"` and `sql"""…"""` as an `sql_string` and injects SQL into its text (#5500) |
| **v1.0.0-rc.12** | The design records for the `sql"…"` string prefix settle its type, hole table, refused identifier holes and experimental gate; no behaviour changes |
| **v1.0.0-rc.11** | A multi-line string tagged with a language that also has a prefix form (`"""html`) draws the hint `bynk.lex.prefix_form_tag`, which says the literal is a plain `String` and points to `html"""…"""` |
