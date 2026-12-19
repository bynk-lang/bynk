---
level: patch
changelog: The design records for the `sql"…"` string prefix settle its type, hole table, refused identifier holes and experimental gate; no behaviour changes
---

## ADR: sql-literal-opaque-sql-type
title: A `sql"…"` literal has the opaque type `Sql`, declared in `bynk.cloudflare`
summary: Option C of the sql-prefix track: one backend-neutral value, lowered where it is consumed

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

## ADR: sql-hole-parameter-mapping
title: A `sql` hole's static type picks its parameter value from one closed table
summary: Scalars and refined or opaque scalars map; Option binds NULL; a backend value passes through; everything else is refused

**Context.** Each hole of a `sql` literal becomes a bound parameter, so the
type of its expression must decide which variant of the backend's value type
binds. The same query must be able to move between D1, Postgres and MySQL.

**Decision.** One table, with the hole's static type choosing the variant and
the backend choosing the family:

| Hole type | D1 | Postgres | MySQL |
|---|---|---|---|
| `String` | `Text` | `PgText` | `MySqlText` |
| `Int` | `Integer` | `PgInteger` | `MySqlInteger` |
| `Float` | `Real` | `PgReal` | `MySqlReal` |
| `Bool` | `Boolean` | `PgBoolean` | `MySqlBoolean` |
| `Decimal` | `Numeric` | `PgNumeric` | `MySqlDecimal` |
| `Instant` | `Timestamp` | `PgTimestamp` | `MySqlTimestamp` |
| `Bytes` | `Blob` | `PgBytea` | `MySqlBytes` |
| a refined or opaque type over one of these | as its base | as its base | as its base |
| `Option[T]` | `Null` or as `T` | `PgNull` or as `T` | `MySqlNull` or as `T` |
| the backend's own value type | itself | itself | itself |

A hole whose type is a backend's value type is an explicit value and passes
through; a value of another backend's type is an error
(`bynk.sql.value_backend_mismatch`). The ambiguous targets stay explicit:
`PgJson`, `MySqlJson`, `MySqlUnsigned` and `MySqlDateTime` are written by hand,
and a `String` is never mapped to JSON. `Duration` and enums are refused in the
first slice (their conventions, `Integer(d.toMillis())` and `Text` of the
variant name, stay by hand). A `Secret`, `Html`, `Href`, a record, a sum and a
`List` are refused (`bynk.sql.list_hole` for the last). The mapping is a pure
function of the static type, as the context judgement of an `html` hole is.

**Consequences.** One rule serves all three backends, and an `Option[T]` hole
replaces the `match … { Some(x) => Text(x), None => Null }` that statements
carry today. `WHERE col = \(x)` with `None` binds `col = NULL`, which is never
true; the text is constant, so the prefix cannot choose `IS` instead, and the
reference says so. `MySqlTimestamp` keeps the zone caveat the reference states.
Adding `Duration` and enums later is additive.

## ADR: sql-no-identifier-holes
title: A `sql` hole is always a value, never a name
summary: `\(table)` and `\(column)` are refused, because an open set of names cannot be made safe and defeats the schema check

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

## ADR: sql-prefix-gate-and-lexer-table
title: The `sql` prefix is experimental, and the lexer keeps a table of string prefixes
summary: One gate, `bynk.sql.typed`, and `html_open` generalises to a table of `html` and `sql`

**Context.** Typed HTML entered as experimental under one gate
(`bynk.html.typed`, `refuse_experimental`), with synthetic paths at each syntax
site. `sql` directly against a quote lexes today as an identifier and a string,
which is a parse error in every position (Bynk has no juxtaposition), so a
prefix is additive. Postgres and MySQL are experimental already; D1 is not.

**Decision.** The prefix enters behind one experimental gate, `bynk.sql.typed`,
with the synthetic path `bynk.sql.typed.literal` checked at each literal, in the
build and the editor alike. D1's form is promoted last. The lexer's prefix test,
`html_open`, becomes a table of prefixes (`html`, `sql`), each still never
preceded by an identifier byte and never followed by a raw string; a spaced
`sql "x"` and a longer name such as `xsql"x"` keep their meaning, and a name
`sql` stays a legal binding. The prefix is a separate token and expression
(`SqlStr`, `ExprKind::SqlLit`), as `HtmlStr` and `ExprKind::HtmlLit` are. The
table is written ahead of slice 1 if that is cheap, so that a later prefix is a
lexical addition of the same kind.

**Consequences.** `"""tag` and `r"""tag` stay (Q2: no fences), and freeze in
the 1.0 lexical grammar. The hint on `"""sql` arrives once the prefix leaves
experimental, so that it never points at an experimental form. Nothing about
the prefix blocks 1.0.

## ADR: sql-read-out
title: A `Sql` is read out as a statement record with `asD1()`, `asPostgres()` and `asMySql()`, wherever it is
summary: A one-way read-out on the model of `Html`'s `toString()`, giving the existing statement records; reading cannot launder SQL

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
