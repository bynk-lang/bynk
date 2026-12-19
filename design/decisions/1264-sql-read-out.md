# 1264 — A `Sql` is read out as a statement record with `asD1()`, `asPostgres()` and `asMySql()`, wherever it is

- **Status:** Accepted (v1.0.0-rc.12)

**Context.** `Sql` is opaque (ADR `sql-literal-opaque-sql-type`): a literal is
the only way to build one. The function form of a query,
`fn xSql(…) -> Sql { sql"""…""" }`, is preferred because it is testable, but a
test has to assert on the `Sql` a function returns, and today a statement is
observed only through a stub after the call has run. `Html` is the precedent:
it is opaque, nothing builds one from a `String` except the audited
`Html.unsafe`, and `h.toString()` reads it out everywhere (a test snapshots
`page.toString()`, since `Html` is not `Codable`).

**Decision.** A `Sql` has three read-out methods, available wherever one is, not
in tests alone. `q.asD1()` gives a `SqlStatement`, `q.asPostgres()` a
`PgStatement` and `q.asMySql()` a `MySqlStatement`, each holding the text lowered
for that backend (`?1…`, `$1…`, `?`) and the backend's bound values. The method
names carry the backend, so reading is no use of a capability and needs no
`given`. The methods use the lowering of the consuming call, so a
`called with sql == …` stub sees exactly the text and parameters they give.

*Why reading cannot launder SQL.* The result is a statement record whose text
came from a literal, so it carries no text a literal did not write. The
literal-only rule is checked where a statement record is *constructed*
(`check_statement_fields`: the `sql` field must be a literal or a constant, a
shorthand field is refused, and a spread copies a statement that was itself built
from a literal); a statement that is returned or passed is trusted, as
`rollupStatements`'s `List[SqlStatement]` built from constants is, and an
`asD1()` result passes the same rule. The records stay non-storable and
non-boundary (`bynk.types.sql_statement_at_boundary`). Reading `.sql` out gives
a `String`, which reaches a SQL call only as a literal or a constant
(`bynk.types.sql_not_literal`), so it cannot be fed back as statement text.
Nothing here builds a `Sql`. `Sql` is not `Codable`, like `Html`, and a statement
record has no `Json` codec target, so snapshotting either is
`bynk.test.snapshot_not_codable`; a test snapshots `q.asD1().sql` or compares the
record.

**Consequences.** A test states a query's text and binding order directly. The
lowering has one implementation, used by the consuming call, the stubs and the
read-out, so the three cannot drift. An application may log the text of a
statement, which is constant by construction, and its parameters, which exclude
any `Secret` (a `Secret` hole is refused).
