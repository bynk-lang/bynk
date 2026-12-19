# 1260 — A `sql"…"` literal has the opaque type `Sql`, declared in `bynk.cloudflare`

- **Status:** Accepted (v1.0.0-rc.12)

**Context.** Statement SQL must be a literal or a constant
(`bynk.types.sql_not_literal`, ADRs 0666 and 0762), and values are bound by a
parallel `params` list of a backend's value type (`SqlValue`, `PgValue`,
`MySqlValue`). A `sql"…"` prefix whose holes become bound parameters
([`tracks/sql-prefix.md`](../tracks/sql-prefix.md), #5492; ruled 19 December
2026) needs a type for the literal. A literal's holes cannot be mapped to a
backend's values until the backend is known, and it is known only where the
value is consumed (`D1.all` against `Postgres.all`).

**Decision.** The literal's type is `Sql`, an opaque first-party type declared
in `bynk.cloudflare` beside `SqlStatement`, and found by where it is declared
(as `Html` is, `templates::is_html_decl`). A literal is the only way to build
one: there is no constructor and no conversion from `String`. A `Sql` holds the
literal's text with a marker where each hole was, and the hole values as
backend-neutral tagged values. Where a `Sql` is consumed the compiler knows
the backend (the instance's `derived_from` base, which `check_sql_argument`
already reads) and lowers it to that backend's text and parameters: `?1…` for
D1, `$1…` for Postgres, `?` for MySQL.

The operations `all`, `first`, `run`, `select[T]`, `firstAs[T]` and
`AnalyticsSql.query` accept the single `Sql` value, and `batch` and
`transaction` accept `List[Sql]` beside `List[SqlStatement]` and the like. The
two-argument `(String, List[V])` form and the three statement records stay.
`Sql` is non-storable and non-boundary under the rule and diagnostic of the
statement records (`bynk.types.sql_statement_at_boundary`), since a decoded one
would carry text that was never a literal. A hole-free literal is a static
value and may initialise a `const`; a literal with holes is not static
(`bynk.resolve.bad_const_initialiser`), and a reusable parametrised query is a
function returning `Sql`.

*Rejected:* a prefix per backend (`pgsql"…"`, `mysql"…"`), which puts the
backend in every query and still needs a statement-taking form of each
operation; and contextual typing against an expected statement type, which
gives a literal no meaning in a `let`, a `const` or a function result.

**Consequences.** Any `Sql` value has constant text and bound holes, wherever
it came from, so a function returning `Sql` is safe, which a `String` is not.
The `D1SqlSite` needs the text at the call, so the compiler follows a hole-free
`Sql` `const` by name, and a function whose body is a single `sql` literal (the
maintainer's 19 December ruling after slice 0's probe, §11.5 of the track), and
prepares that literal against the migrations as an inline one is. A `Sql` built
any other way is not checked (Q-C).
