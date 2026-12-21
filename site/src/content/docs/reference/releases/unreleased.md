---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.22**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v1.0.0-rc.26** | The Dependabot sync workflow runs hourly from main instead of on `pull_request_target`, and `cargo xtask sync` also carries a `mysql2` bump into `bynk-std` and the blessed fixtures |
| **v1.0.0-rc.25** | The generated client and OpenAPI document list a status a handler reaches through a helper `fn` that answers an `HttpResult` |
| **v1.0.0-rc.24** | `bynk check --fix=bynk.sql.tagged_statement` also rewrites a call whose text and `params` list are on separate lines, as `bynk fmt` lays out a long call |
| **v1.0.0-rc.23** | A `Sql` in the `sql` field of a `SqlStatement`, `PgStatement` or `MySqlStatement` draws one error, `bynk.types.sql_not_literal`, saying to pass the `Sql` values to `batch` or `transaction` as a `List[Sql]`, and the `bynk.sql.tagged_statement` hint says the same where a `"""sql` text sits in such a record |
