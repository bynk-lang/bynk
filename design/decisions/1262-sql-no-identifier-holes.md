# 1262 — A `sql` hole is always a value, never a name

- **Status:** Accepted (v1.0.0-rc.12)

**Context.** A hole could stand for an identifier (a table, a column, a sort
direction). The compiler already writes names into SQL, but only from a type or
a capability: `select[T]`'s column list comes from the record's fields, and
`AnalyticsSql.query`'s `{dataset}` (ADR 1031) comes from an `Analytics`
instance.

**Decision.** A hole is a bound value. A hole in an identifier position, or
whose expression cannot be a value (`bynk.sql.identifier_hole`), is refused,
and the note names the alternatives: a `match` over a closed choice that
returns one literal per case, or a typed name. Quoting differs by backend
(SQLite and Postgres double quotes, MySQL backticks), so escaping an open set
of names is not one rule, and an open set also defeats the migrations check,
which needs the text. This is ruled pending slice 0's read of the 21 sites in
`agilearn-ltd/app`; the result is recorded in the track (§11), and an overturn
would be re-ruled by the maintainer, not designed around.

**Consequences.** No query can name a table or column from a run-time value,
so the injection surface of a `sql` literal is exactly its bound values.
`{dataset}` stays a literal brace inside `AnalyticsSql`'s SQL.
