---
level: patch
changelog: A `Sql` in the `sql` field of a `SqlStatement`, `PgStatement` or `MySqlStatement` draws one error, `bynk.types.sql_not_literal`, saying to pass the `Sql` values to `batch` or `transaction` as a `List[Sql]`, and the `bynk.sql.tagged_statement` hint says the same where a `"""sql` text sits in such a record
---
