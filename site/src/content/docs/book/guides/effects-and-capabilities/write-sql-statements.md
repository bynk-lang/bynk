---
title: Writing SQL statements
---
**Goal:** write a SQL statement with its values bound as parameters, keep it in a
function you can test, and run it on `D1`, `Postgres` or `MySql`.

A `sql` literal is a string whose `\(…)` holes are not spliced into the text. Each hole is a
bound parameter of the statement, so request data reaches the database as a value and never as
SQL. The literal's type is `Sql`, not `String`.

`sql` literals are experimental. A project opts in under `[unstable]` in `bynk.toml`:

```toml
[unstable]
allow = ["bynk.sql.typed"]
```

A unit that writes one also names the type, with `consumes bynk.cloudflare { Sql }`.

## Write a statement

```bynk,fragment
fn byOwner(owner: String, minTotal: Int) -> Sql {
	sql"SELECT id, total FROM orders WHERE owner = \(owner) AND total >= \(minTotal) ORDER BY id"
}
```

Each hole is one parameter, in the order the holes are written, and the type of the hole's
expression picks the value that is bound: a `String` is text, an `Int` an integer, a `Bool` a
boolean, a `Float` a real number, a `Decimal` a decimal, an `Instant` a timestamp and `Bytes` a
blob. An `Option` binds `NULL` when it is `None`, and the value inside when it is `Some`. The same
hole binds the right kind of value for each backend, so the statement does not say which
database runs it.

A statement that spans lines is the multi-line form, `sql"""…"""`, which strips the closing
delimiter's indentation as any `"""` string does:

```bynk,fragment
fn recent(owner: String, limit: Int) -> Sql {
	sql"""
		SELECT id, total
		FROM orders
		WHERE owner = \(owner)
		ORDER BY id DESC
		LIMIT \(limit)
		"""
}
```

## Put the statement in a function

A statement written as a function, `fn byOwner(owner: String) -> Sql`, is the form to prefer. The
statement has a name, a signature that says what it takes, and one place to read it. And **a
function is testable**: it is an ordinary pure function, so a test calls it and reads back the
text and the parameters it would run, without a database. `asD1()` reads a `Sql` out as the
`SqlStatement` that `D1` takes, with its text numbered `?1`, `?2` and its parameters in order:

```bynk,fragment
suite shop.orders {
	consumes bynk.cloudflare { SqlValue }

	case "the owner and the minimum are bound, in order" {
		let q = byOwner("ada", 100).asD1()
		expect q.sql == "SELECT id, total FROM orders WHERE owner = ?1 AND total >= ?2 ORDER BY id"
		expect q.params == [Text("ada"), Integer(100)]
	}
}
```

A constant can hold a statement with no holes (`const Everything: Sql = sql"SELECT id FROM orders"`),
since a constant carries no run-time input. A statement with holes is a function.

## Run it

A `D1`, `Postgres` or `MySql` operation takes the `Sql` in place of the text and the parameter
list:

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { D1, Sql }

capability Orders = D1

service api from http {
	on GET("/orders/:owner") (owner: String) -> Effect[HttpResult[String]] by Visitor given Orders {
		let rows <- Orders.all(byOwner(owner, 100))
		match rows {
			Ok(text) => Ok(text)
			Err(_) => ServerError("the query failed")
		}
	}
}
```

| Operation | Takes |
|---|---|
| `all`, `first`, `run` | one `Sql` |
| `D1.batch` | a `List[Sql]`, in one transaction |
| `Postgres.transaction`, `MySql.transaction` | a `List[Sql]`, in one transaction |
| `select[T]`, `firstAs[T]` | one `Sql` that starts at `FROM` |
| `AnalyticsSql.query`, `AnalyticsSql.select[T]` | the instance, then one `Sql` |

The statement is written for the backend that runs it: `?1`, `?2` for `D1`, `$1`, `$2` for
`Postgres`, and a bare `?` for `MySql`. A value used twice is bound twice. A stub or an
`expect … called with` in a test sees that text.

Each statement is checked as a string literal is: a `D1` statement against the project's
migrations, and a `Postgres` or `MySql` one against its `schema.sql`.

## Read rows into a record

A typed read takes its tail, from `FROM` on, as a `Sql`. The compiler writes `SELECT` and the
column list from the record's fields, and the holes of the tail are the parameters:

```bynk,fragment
type Order = { id: String, total: Int }

fn forOwner(owner: String) -> Sql {
	sql"FROM orders WHERE owner = \(owner) ORDER BY id"
}

service list {
	on call(owner: String) -> Effect[Result[List[Order], SqlReadError]] by Caller given Orders {
		Orders.select[Order](forOwner(owner))
	}
}
```

The column list binds nothing, so the tail's holes are numbered from the first. The compiler has
to read the tail to hold it to the `FROM` rule, so it is a `sql` literal written in the call, a
constant, or a call of a function whose body is one `sql` literal. A function that builds the
tail some other way is `bynk.types.sql_not_literal`.

## What a hole cannot be

- **A table or column name.** A hole is a value, never SQL text, so there is no hole for an
  identifier. Write the name in the statement, and choose between statements in your code.
- **A list.** A list would make the text depend on how many elements there are. Bind it as one JSON
  text and expand it in the statement:
  `WHERE id IN (SELECT value FROM json_each(\(Json.encode(ids))))`.
- **A `Duration`.** Bind its milliseconds, `\(d.toMillis())`, which is the integer a column holds.
- **A record, a sum, a secret or a markup type.** Bind the field or the text you mean.

Each is `bynk.sql.hole_type`. A `?`, `?1` or `$1` written in the text is
`bynk.sql.placeholder_in_literal`, since the literal numbers its own holes. A `D1` statement binds
at most 100 parameters (`bynk.sql.too_many_parameters`).

## A value written for one database

`SqlValue`, `PgValue` and `MySqlValue` are the values a backend binds. A hole can be one, to bind
a value the plain types do not express (a `PgJson`, a `MySqlUnsigned`). It binds as itself, in a
statement of its own backend. Because a `Sql` carries no backend, the compiler accepts such a hole
only where it can see which backend runs the statement: when the literal is written inside the
call (`Main.all(sql"… \(PgJson(doc))")`) or read out on the literal itself. Anywhere else, a
function, a `let` or a constant, it is `bynk.sql.value_backend_mismatch`; bind the hole from a plain
value there, which works in every backend.

## Move a statement you already have

A statement written as a tagged string, `"""sql … """` with `?1` placeholders and a list of
`SqlValue`s, is a plain `String` that editors highlight as SQL. In a project that allows
`bynk.sql.typed`, the compiler hints at one that is a `D1` statement's text,
`bynk.sql.tagged_statement`. The hint never changes a build. `bynk check --fix=bynk.sql.tagged_statement`
rewrites the statements it can move safely:

```bynk,fragment
// before
let rows <- Orders.all("""sql
	SELECT id FROM orders WHERE owner = ?1 AND total > ?2
	""", [Text(owner), Integer(low)])

// after
let rows <- Orders.all(sql"""
	SELECT id FROM orders WHERE owner = \(owner) AND total > \(low)
	""")
```

The fix writes each `?N` as a hole for the value in the list, takes a plain variant's wrapper off
(`Text(owner)` is `owner`), repeats a bare name used twice, and drops an empty list. It leaves a
statement alone when moving it needs a decision: a list kept in a variable, a computed value
used twice, a mismatch between the placeholders and the list, a bare `?`, or a backslash in the
text. The hint still points at each of these.

A statement kept in a `const` is hinted too, and its suggestion is the function form, since a
constant cannot hold holes.

**See also:** [Reference, SQL statements: `sql` literals](/reference/bynk-capabilities/#sql-literals),
[Query rows into a record without repeating the columns](/book/guides/effects-and-capabilities/query-rows-into-a-record/),
[Connect an existing Postgres database](/book/guides/effects-and-capabilities/connect-an-existing-postgres-database/),
[Connect an existing MySQL database](/book/guides/effects-and-capabilities/connect-an-existing-mysql-database/).
