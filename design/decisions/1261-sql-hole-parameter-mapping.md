# 1261 — A `sql` hole's static type picks its parameter value from one closed table

- **Status:** Accepted (v1.0.0-rc.12)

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
