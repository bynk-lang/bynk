# A `sql` string prefix, and the spelling of tagged strings

- **Status:** Settled (19 December 2026). The maintainer accepted every
  recommendation as written: Q1, Q2 and Q-A to Q-I (§9; the ruling is
  recorded in a comment on #5493). Spine issue: #5492. Slices S0 to S8 (§7)
  become sub-issues of it; none is built until its proposal is `accepted`.
- **Realises:** step 2 of #5492, *Prefix vs language tag on strings*. Step 1
  (a hint on a tag that names a prefix form, today `"""html`) is a separate,
  non-breaking increment and is not designed here.
- **Posture:** Feature track per
  [ADR 0076](../decisions/0076-feature-track-posture.md), run per
  [ADR 0167](../decisions/0167-feature-tracks-run-github-native.md). It spans
  several increments, its surface is not settled, and it is a safety boundary
  (SQL injection), so it qualifies on all three axes.
- **Governing records:**
  [ADR 0694](../decisions/0694-string-literal-forms.md) (string literal
  forms), [ADR 0739](../decisions/0739-multiline-string-language-tags.md)
  (value-neutral language tags; it already rejected backtick fences once),
  [ADR 0666](../decisions/0666-d1-sql-bools-literal-sql.md) (literal-only SQL),
  [ADR 0762](../decisions/0762-const-string-as-sql.md) (a `String` constant as
  SQL), [ADR 0728](../decisions/0728-d1-typed-select.md) (typed `select`),
  [ADR 0813](../decisions/0813-hyperdrive-h3-typed-reads-and-transaction.md)
  (Postgres typed reads and `transaction`),
  [ADR 1031](../decisions/1031-analytics-sql-literal-dataset.md) (the
  `{dataset}` placeholder).
- **Prior art in this repository:** `typed-html.md` (#3927), now in [`retired-tracks.md`](../archive/retired-tracks.md).
  `html"…"` is the model for the prefix, and §14 of that doc is the model for
  the 1.0 position.
- **Code on `main`:** cited by symbol, never by line, as of `03c56128`. The
  book's reference pages are cited from `site/src/content/docs/reference/`.
  First-party counts for `bynk-lang/shop` and the editor grammars were read
  from fresh clones; the `agilearn-ltd/app` count (21) is taken from #5492 and
  was not read for this doc.

## 1. The theme

### 1.1 The two questions

A string's leading word does two different jobs today, and nothing in the
syntax says which:

- `html"…"` and `html"""…"""` are **prefixes**. The value is `Html`, the markup
  is checked, and each `\(hole)` is escaped for the place it sits.
- `"""sql`, `"""html` and `r"""regex` carry a **language tag**. The tag is for
  editors; the value is an ordinary `String`.

SQL sits in the second group, and is made safe by a different route: the
statement must be a literal or a constant (`bynk.types.sql_not_literal`), and
values are bound through `?1`, `?2` and a parallel `params` list.

1. **Question 1: a `sql"…"` / `sql"""…"""` prefix**, built as `html` is, whose
   holes become bound parameters (§4).
2. **Question 2: a Markdown-style fence** (three backticks, then `sql`) in
   place of `"""sql` for coloured multi-line strings (§5).

### 1.2 Recommendations in one place

| | Ruling (19 December 2026: as recommended) | Must be ruled before 1.0? |
|---|---|---|
| **Q1** | **Ruled: add the prefix.** Its value is a new opaque `Sql` that only a literal can build, so its text is always a compile-time constant and every hole is always bound. Backend mapping is done where the value is consumed. Refuse identifier holes. `Option[T]` holes bind `NULL`. List holes are refused at first. Keep `?N` and `"""sql` working. | **No.** It is additive and enters experimental. The slices can run either side of 1.0. |
| **Q2** | **Ruled: no fences.** Keep `"""tag`. Once `sql"""` exists, retire the *need* for `"""sql` with a hint, not an error. Do not drop tags. | **Done: ruled "no".** The ruling freezes the tag spelling in the 1.0 grammar. Adopting fences would have to land before 1.0 and breaks 24 first-party sites. |

## 2. What is true today

### 2.1 The lexer

- **`html` is a prefix, hand-scanned.** `html_open` in `bynk-syntax/src/lexer.rs`
  accepts `html` immediately followed by `"` or `"""`, and not preceded by an
  identifier byte, and never by a raw string. The token is `TokenKind::HtmlStr`;
  its span covers the prefix and `Token::string_span` is the literal itself.
  The parser (`parse_interp_literal`) reuses the interpolated-string path and
  produces `ExprKind::HtmlLit(parts)` rather than `ExprKind::InterpStr(parts)`.
  A spaced `html "x"` is an identifier and a string, `xhtml"x"` is an identifier,
  and `"""html` stays a tag (the lexer tests pin all three).
- **A tag is value-neutral.** `multiline_opener` accepts `[a-z][a-z0-9_-]*`
  against the opening `"""` or `r"""`, then optional spaces or tabs, then the
  newline. Anything else is `bynk.lex.multiline_open`. The token, value and
  type are those of the untagged literal (ADR 0739).
- **The backtick is unused.** No `#[token]` or `#[regex]` of `TokenKind` mentions
  it, and the recovering lexer reports a stray one as
  `bynk.lex.unexpected_character`. Doc comments (`---`) are comments, so a
  backtick in them is not lexed. So a backtick form would be additive at the
  lexer, whatever else it costs.
- **A `"""sql` string with a hole is already an interpolated `String`.** The
  spec says so ("takes no interpolation holes here (a hole makes it an
  interpolated string)"), and the checker refuses it as SQL text. The TextMate
  grammar already highlights `\(…)` inside a `"""sql` body as a hole
  (`meta.interpolated.bynk`, comment #90). So the spelling an author reaches
  for first, `"""sql … \(id) …"""`, is exactly the one that is refused today.

### 2.2 The typed-HTML literal, as a model

- **Checking.** `check_html_literal` in `bynk-check/src/checker/fragments.rs`
  types every hole, classifies it (`hole_kind`: scalar, `Html`, `Href`, asset,
  secret, data or other), tokenises the chunks as a browser would, and judges
  each hole by its context (`templates::treatment`). The result is recorded as
  `Callee::HtmlLit(treatments)` for the emitter.
- **Gating.** It starts with `refuse_experimental(LITERAL_ITEM, …)`
  (`bynk.html.typed.literal`) and needs `uses bynk.html` for the type
  (`templates::NEEDS_BYNK_HTML`).
- **The type is opaque and in-process.** `Html` is found by where it is
  declared (`templates::is_html_decl`) and refused at boundaries
  (`bynk.html.at_boundary`).
- **A hint with a fix.** `bynk.html.unsafe_literal` points a literal passed to
  `Html.unsafe` at `html"…"`, machine-applicable when the literal is a valid
  fragment, applied by `bynk check --fix`.
- **Hole *expressions* are pure.** A hole is an expression, not a statement, so
  it cannot contain `<-`. This matters for §4.7: repeating a hole expression
  changes how often it is evaluated, never what effects happen.

### 2.3 SQL

- **Literal-only text.** `bynk-check/src/checker/d1.rs` holds the rule. For a
  `D1`, `Postgres` or `MySql` instance, the first argument of `all`, `first`
  and `run`, the `sql` field of every `SqlStatement`, `PgStatement` and
  `MySqlStatement`, the tail of `select[T]` and `firstAs[T]`, and the SQL of
  `AnalyticsSql.query` must satisfy `sql_literal_text`: a string literal, or a
  bare name of a `String` constant that follows constants to a plain literal
  (`consts::chain_literal`). Anything else is `bynk.types.sql_not_literal`,
  whose note names the dialect's placeholders (`?1`, `$1`, `?`).
- **A constant is a closed static set.** `consts::static_error` /
  `first_non_static` refuse `ExprKind::InterpStr` ("an interpolated string") in
  a `const` (`bynk.resolve.bad_const_initialiser`).
- **Three statement records, one rule.** `SqlStatement`, `PgStatement` and
  `MySqlStatement` are first-party records `{ sql, params }`.
  `is_sql_statement_type` finds them by where `bynk.cloudflare` declares them,
  and all three are non-storable and non-boundary
  (`bynk.types.sql_statement_at_boundary`), because a decoded one would carry
  SQL that was never a literal. `batch` (D1) and `transaction` (Postgres,
  MySQL) take a list of them; `record_batch_sites` checks the ones written
  inline in the list.
- **Parameters are variants of three value types** (reference
  `bynk-capabilities.md`):

  | D1 `SqlValue` | Postgres `PgValue` | MySQL `MySqlValue` |
  |---|---|---|
  | `Null` | `PgNull` | `MySqlNull` |
  | `Integer(Int)` | `PgInteger(Int)` | `MySqlInteger(Int)` |
  | `Real(Float)` | `PgReal(Float)` | `MySqlReal(Float)` |
  | `Text(String)` | `PgText(String)` | `MySqlText(String)` |
  | `Blob(Bytes)` | `PgBytea(Bytes)` | `MySqlBytes(Bytes)` |
  | `Boolean(Bool)` (binds `1`/`0`) | `PgBoolean(Bool)` | `MySqlBoolean(Bool)` (`1`/`0`) |
  | `Numeric(Decimal)` (canonical text) | `PgNumeric(Decimal)` | `MySqlDecimal(Decimal)` |
  | `Timestamp(Instant)` (integer ms) | `PgTimestamp(Instant)` | `MySqlTimestamp(Instant)` (UTC text) |
  | | `PgJson(String)` | `MySqlJson(String)` |
  | | | `MySqlUnsigned(String)`, `MySqlDateTime(String)` |

  `AnalyticsSql.query` takes `SqlValue`s too. A `Duration` binds as
  `Integer(d.toMillis())` and an enum as `Text` of its variant's name, today
  only by hand.
- **Placeholders differ per dialect.** D1 is `?1, ?2` (SQLite's own count, so
  `?1` may repeat; `bynk.d1.sql_param_count`). Postgres is `$1, $2`. MySQL is a
  bare `?`, substituted by mysql2's `query` rather than a prepared statement
  (so a `?` in a `"…"` string or after `#` still counts, and `??` is not
  supported).
- **The text is checked at the literal.** For D1 the project phase prepares
  each `D1SqlSite` against the migrations' SQLite
  (`bynk.d1.sql_invalid`, `sql_param_count`, `select_field_missing`);
  Postgres and MySQL check syntax and parameter counts with their parsers
  (`check_pg_text`, `check_mysql_text`) when a `schema.sql` exists. All of
  that needs the *text* at compile time, and the passed-parameter count
  (`literal_list_len`) only when the list is a literal.
- **Typed reads** compose `SELECT <columns> <tail>` at compile time from the
  record `T` (`select[T]`, `firstAs[T]`); the tail may not begin with `SELECT`
  (`bynk.types.select_tail_has_select`). MySQL quotes the columns with
  backticks.
- **`AnalyticsSql.query`** already has a *non-parameter* hole: `{dataset}`,
  filled from an `Analytics` instance named in the first argument and
  `given`. It is the one place a name reaches SQL text, and it does so from a
  capability, never from a value.
- **`in` lists and nullable values have no support.** Nothing in
  `d1.rs` or the reference expands a list into placeholders, and an `Option`
  is matched by hand to `Null` or a variant.

### 2.4 First-party use

- `"""sql`: 3 times in `bynk-lang/shop` (all in `src/shop/ledger.bynk`: two
  `INSERT … ON CONFLICT` through `Sales.run`, one `firstAs[SkuSales]` tail),
  and 21 times in `agilearn-ltd/app` (#5492; not read for this doc).
  `"""html` is not used.
- In this repository, outside the compiler's own fixtures, the tag appears
  in 7 ` ```bynk ` blocks of the Book and reference (`query-rows-into-a-record`
  once; `apply-webhook-events-out-of-order` three times; `bynk-capabilities`,
  `grammar` and `lexical-grammar` once each). Across all file types there are 13
  `"""sql`, 4 `"""regex`, 2 `"""html` and one each of two fixture tags.
- shop's `ledger.bynk` repeats `?1` in one statement (`SELECT ?1 AS sku … WHERE
  sku = ?1`). That matters for §4.7.

## 3. Goals and non-goals

**Goals**

1. A hole in a SQL literal can only ever be a bound parameter. The text of
   every `Sql` value is a compile-time constant, and a value reaches a
   statement only as a bound parameter.
2. The statement and its values sit together, so the `?N` ↔ `params`
   correspondence stops being the author's job and a count mismatch cannot be
   written.
3. Everything the checker does today to a literal statement still happens:
   migrations-checked SQL, parameter counts, `select_field_missing`, the
   `Callee::D1Sql` site, test stubs.
4. Nothing that compiles today changes meaning.

**Non-goals**

- Query composition (`Sql.join`, fragments, a builder).
- Checking the SQL of Postgres or MySQL beyond what H4 and H5 do already.
- Dropping the two-argument `(text, params)` form.
- Changing what a row decodes to.

## 4. Question 1: a `sql` prefix

### 4.1 What the literal's type is

The three statement records carry **a backend's value type** (`SqlValue`,
`PgValue`, `MySqlValue`), so a literal's holes cannot be mapped until the
backend is known, and the backend is known only where the statement is used
(`D1.all` versus `Postgres.all`). Three ways to settle that:

**Option A: three prefixes** (`sql"…"`, `pgsql"…"`, `mysql"…"`). Each literal
is a `SqlStatement`, `PgStatement` or `MySqlStatement` directly. No new type,
and the mapping is known at the literal. It triples the lexer surface, puts the
backend in every query (so moving a table between D1 and Postgres touches every
literal), and a `SqlStatement` is a record `{ sql, params }` that `all(sql, params)`
cannot consume directly, so each operation would need a statement-taking form
anyway.

**Option B: contextual typing.** `sql"…"` is checked against an *expected type*
(`type_of` takes one) and becomes the statement type the position wants. It
adds no type, but a literal bound with `let`, returned from a `fn` or held in a
`const` has no expected type and no meaning. That removes exactly what a
reusable query needs.

**Option C: one neutral value, `Sql`.** The literal's type is a new opaque
first-party type. It holds the literal's text, with a marker where each hole
was, and the hole values, each as a *neutral tagged value* (text, integer, …).
Where it is consumed, the compiler knows the backend (the instance's
`derived_from` base, as `check_sql_argument` already reads it) and lowers it
to that backend's text and parameters: `?1…` for D1, `$1…` for Postgres, `?`
for MySQL; `Text`, `PgText`, `MySqlText` for a string hole.

**Recommendation: Option C.** It is the one that lets a query live in a
`const`, a `fn` and a `let`, keeps the backend out of the query, and keeps the
invariant: `Sql` can be built by a literal and nothing else (no constructor, no
`String` conversion, as `Html` has none), so *any* `Sql` value, wherever it came
from, has constant text and bound holes. That makes a `fn byRepo(r: String) ->
Sql` safe, which `sql_not_literal` cannot allow for a `String` today.

Costs of C, stated plainly:

- **A runtime representation** is needed (chunks plus neutral values). It is
  small, but it is new emitted code, where A and B are a front-end desugar.
- **A `Sql` that was not written at its call site is not schema-checked.** The
  `D1SqlSite` needs the text at the call. A literal written inline in the
  argument, or a hole-free `const` followed by name as `sql_literal_text` does
  today, is checked as it is now; a `Sql` returned from a function is not. This
  is the same limit the reference already states for a helper `fn` ("a copy, a
  helper `fn`, a field or a rebinding of the name is not followed"), and is an
  open question (§9, Q-C) because it is the largest cost of C.
- **The operations need a `Sql` form.** `all`, `first`, `run`, `select[T]`,
  `firstAs[T]` and `AnalyticsSql.query` take `(String, List<V>)`; a `Sql` form
  takes the single value. Whether the capability machinery supports an
  alternative signature is a probe for slice 0 (§7); the checker special-cases
  these by name already (`SQL_TEXT_OPS`).

**Relationship to the statement types.** `batch` and `transaction` should take
`List[Sql]` as well as `List[SqlStatement]` and so on. The records stay, because
`SqlStatement { sql: "…", params: […] }` is the 1.0 form. `Sql` is non-storable
and non-boundary under the same rule and diagnostic, for the same reason: a
decoded one would carry text that was never a literal. It is the same
`bynk.types.sql_statement_at_boundary`, extended.

**Where it is declared.** `Html` lives in `bynk.html` and the literal needs
`uses bynk.html`. `Sql` has to be found by where it is declared, as `Html` is,
so it should live in `bynk.cloudflare` beside the types it lowers to, and a
unit using `sql"…"` must be able to name it (§9, Q-D).

### 4.2 Hole type → parameter value

Each hole is typed first (as `check_html_literal` does) and classified by its
type; the *same* classification serves all three backends. A hole whose type is
already a backend's value type (`SqlValue`, `PgValue`, `MySqlValue`) is an
**explicit value** and passes through unchanged; that is how the cases that need
a choice are written.

| Hole type | D1 | Postgres | MySQL |
|---|---|---|---|
| `String` | `Text` | `PgText` | `MySqlText` |
| `Int` | `Integer` | `PgInteger` | `MySqlInteger` |
| `Float` | `Real` | `PgReal` | `MySqlReal` |
| `Bool` | `Boolean` | `PgBoolean` | `MySqlBoolean` |
| `Decimal` | `Numeric` | `PgNumeric` | `MySqlDecimal` |
| `Instant` | `Timestamp` | `PgTimestamp` | `MySqlTimestamp` |
| `Bytes` | `Blob` | `PgBytea` | `MySqlBytes` |
| refined or opaque type over one of the above | as its base | as its base | as its base |
| `Option[T]` | `Null` or as `T` | `PgNull` or as `T` | `MySqlNull` or as `T` |
| `SqlValue` / `PgValue` / `MySqlValue` | itself, **only for its own backend** | itself | itself |
| `Duration`, an enum | **refused** with a note (first slice) | same | same |
| `Secret`, `Html`, `Href`, a record, a sum, a `List` | **refused** | same | same |

Points that need a ruling or a reason:

- **The hole's type picks the variant; the backend picks the family.** There is
  one table and no backend-specific hole rules, which is what lets one query
  move between backends.
- **Ambiguous targets stay explicit.** A `String` is `PgText`, never `PgJson`;
  `MySqlUnsigned`, `MySqlDateTime` and `MySqlJson` are written by hand
  (`\(MySqlJson(body))`). A refinement on a `String` does not change that. This
  keeps the mapping a pure function of the hole's static type.
- **`MySqlTimestamp` carries a caveat the mapping inherits.** It binds UTC text,
  right for a `DATETIME` that holds UTC and for a `TIMESTAMP` only when the
  session's zone is UTC. The prefix does not make that choice better; the
  reference's note stays the answer.
- **`Duration` and enums are refused at first, not mapped.** Today's rule is
  "`Integer(d.toMillis())`" and "`Text` of the variant name, by a `match`".
  Automating them is additive, so it can follow; refusing now costs one
  explicit hole and avoids settling a storage convention inside a literal
  (Q-E).
- **A hole of the wrong backend's value type is an error**, not a coercion: a
  `PgValue` in a `D1` statement is `bynk.sql.value_backend_mismatch` (a new code
  to land with slice 2).
- **The hover and diagnostic idiom carry over.** `record_hole_note` already
  gives an `html` hole a hover ("what fills it here"). A `sql` hole should say
  "bound as `$2`, `PgText`".
- **Secrets are refused,** as `FieldKind::Secret` is refused in a template
  (`bynk.template.secret_placeholder`): a `Secret` has no text to print, and a
  SQL parameter is the wrong place for one.

### 4.3 Constants

`const CountSql = sql"""…"""` must work, since the reference already tells
authors to declare a reused query once, and `String` constants bound to a
`"""` block are the accepted form.

- A **hole-free** `sql` literal is a static value, as a plain string is. Add it
  to the closed static set in `consts::first_non_static`, with the same shape of
  `bynk.resolve.bad_const_initialiser` otherwise.
- A literal **with holes** is not static: its holes are run-time expressions,
  as an interpolated string's are (`ExprKind::InterpStr` is refused there for
  the same reason). The error's note should point at a function: `fn byRepo(r:
  String) -> Sql { sql"…" }`.
- `sql_literal_text` should follow a hole-free `Sql` constant by name, as it
  follows a `String` one, so a `const` query is still checked against the
  migrations at its call site.
- **Cross-unit and imported constants** follow the existing rule for `String`
  constants "imported from a commons".

### 4.4 Identifier holes

**Recommendation: refuse.** A hole is always a value, never a name: `\(table)`
or `\(column)` is `bynk.sql.identifier_hole`, and the note names the
alternatives below.

Evidence from the code that there is no real need today:

- Every dynamic name the compiler itself writes into SQL is written *from a
  type or a capability*, never from a string: `select[T]`'s column list comes
  from the record's fields as quoted identifiers, and `AnalyticsSql.query`'s
  `{dataset}` comes from an `Analytics` instance (ADR 1031).
- shop's three statements use no dynamic identifier.
- The usual case for one, a sort column or direction, is expressed as a closed
  choice: `match order { ByDate => sql"… ORDER BY created_at", ByTotal =>
  sql"… ORDER BY total" }`. With Option C that is a `match` that returns `Sql`.

An open set of names cannot be made safe by escaping (quoting rules differ by
backend: SQLite and Postgres double quotes, MySQL backticks, and `select[T]`
already emits both), and an open set of names also defeats the migrations
check, which needs the text. If a real need shows up in `agilearn-ltd/app`'s 21
sites, the answer is a *typed* name, a refined type over a closed set or a
capability, not an identifier hole. I have not read that code (§9, Q-F).

### 4.5 Nullable values

An `Option[T]` hole binds `NULL` for `None` and the mapped value for `Some`,
for every backend (the `Null` variants of §4.2). This is the one place a
hole's *value*, not just its type, changes what binds; it does not change the
text.

The trap to document, not to hide: `WHERE col = \(x)` with `None` binds
`col = NULL`, which is never true. The prefix cannot fix that, because choosing
`IS` over `=` means changing the text from a run-time value, and the text is
constant by §3.1. The honest answers are `IS NOT DISTINCT FROM` (Postgres,
MySQL's `<=>`, SQLite's `IS`), which are *textual* and work with a bound
`NULL`, or a `match` to pick between two literals. A hint when an `Option` hole
follows a bare `=` is possible but depends on parsing the SQL around the hole;
SQLite's parser is used already for D1, and Postgres and MySQL have scanners
(`pg_sql`, `mysql_sql`). Treat it as an optional later slice (§7, S7).

### 4.6 `IN (…)` lists

A `List[T]` hole is **refused in slice 2** (`bynk.sql.list_hole`), because the
number of placeholders would depend on the run-time length, which breaks what
the checker relies on: the text of a statement is a constant (the `D1SqlSite`
text, `bynk.d1.sql_param_count`, the Postgres and MySQL count checks, and test
stubs matching `sql ==`). Options, in order of increasing cost:

1. **Refuse, and document the SQLite and Postgres idioms.** SQLite:
   `WHERE id IN (SELECT value FROM json_each(\(idsJson)))` with a `String` hole
   holding a JSON array; Postgres: `WHERE id IN (SELECT jsonb_array_elements_text(\(PgJson(idsJson))::jsonb))`. This needs no language change, but
   it is awkward, and it asks the author to encode the list.
2. **A dedicated spelling, `\(...ids)`, that expands to a run-time number of
   placeholders** of one fixed shape (`?,?,?`). It is injection-safe, since
   only the *count* varies, but the text becomes data-dependent. That needs a
   new rule: the checker validates the statement with one placeholder, the
   param-count check treats the spread as "one or more", and a stub's `sql ==`
   sees the expanded text. It also meets D1's bound-parameter limit per query
   (Cloudflare's published figure is 100; this repository does not state it, so
   verify it in slice 0).
3. **Defer.** Ship the prefix without lists, learn what authors write.

**Recommendation: option 1 now, option 3 for the spread**, and decide on the
spread only after the corpus shows a need. Nothing in `d1.rs` or the reference
supports lists today, so refusing is not a regression.

### 4.7 `"""sql` and `?N`

- **`"""sql` stays legal and value-neutral.** ADR 0739 gave tags to *all*
  multi-line strings, and `json`, `css`, `js` and `regex` have no prefix. The
  lexer keeps accepting them (this is Question 2's ruling too). A `"""sql`
  string is still a `String`, and passes as SQL text under the old rule.
- **A hint, not an error, where the prefix would do.** When a `"""sql` string
  is the SQL text of a `D1`, `Postgres` or `MySql` call, or is bound to a
  constant used as one, raise a hint: "this statement can be a `sql"""`
  literal; its values would be bound by holes." It is non-breaking, as step 1 of
  #5492 is for `html`. It should be silenced by a project setting if it is
  noisy; that is slice 6's detail.
- **The `?N` form stays.** The two-argument form is the 1.0 form for the
  `SqlStatement` records and for any statement built by hand. Nothing is
  deprecated by this track. Deprecation can be decided after one release in
  which the prefix exists (§9, Q-G).
- **`--fix`.** A machine-applicable rewrite is possible when the text is a
  literal and `params` is a *list literal* of variant constructions. Replace
  each placeholder with `\(payload)` where the payload's type is the variant's
  default mapping (§4.2). A variant outside the table (`PgJson`,
  `MySqlUnsigned`, …) keeps its constructor: `\(PgJson(s))`. A fix is
  *suggestion-only* when:
  - `params` is not a list literal;
  - a placeholder is repeated (`?1` twice, as in shop's `firstAs`): the
    rewrite must repeat the expression, which re-evaluates it. Since a hole
    expression is pure (§2.2), this is behaviour-preserving, and a bare name or
    a field access can be repeated; anything with a call is left as a
    suggestion so the author can hoist it;
  - the count of placeholders and parameters disagrees (the program is
    already `bynk.d1.sql_param_count`);
  - a `?` or `$` inside a SQL string or comment would be mistaken for one;
    the dialect scanners already know the difference.
- **D1's shared `?1` is a real semantic difference.** `?1` twice binds one
  value; `\(x)` twice binds two. The results are equal; the parameter count
  rises, which matters only against the bound-parameter limit.

### 4.8 Gating, checking and the lexer's 1.0 position

- **Gate it as experimental**, one feature (`bynk.sql.typed`, say) with the
  synthetic path `bynk.sql.typed.literal`, mirroring `bynk.html.typed.literal`
  and `refuse_experimental`. Postgres and MySQL are experimental already; D1
  is not, so the D1 form is the one that is promoted last.
- **The lexer change is additive.** `sql` immediately followed by `"` lexes
  today as an identifier and a string, which is a parse error in every position
  (Bynk has no juxtaposition; `typed-html.md` §14 makes the same argument for
  `html`). `html_open` generalises to a small table of prefixes (`html`,
  `sql`), still never preceded by an identifier byte and never followed by a
  raw string. A spaced `sql "x"` is unchanged.
- **A name `sql` stays a legal binding** (`let sql = …`) as `html` is, and
  `SqlStatement`'s field `sql` is unaffected.
- **`bynk-fmt`** keeps the prefix against the quote and keeps the multi-line
  indentation rules, as it does for `html`.

### 4.9 Editors

- **tree-sitter-bynk** gets a `sql_string` node beside `html_string` and an
  `injections.scm` rule injecting `sql` into its text chunks, with
  `injection.combined` as the `html` rule uses so a statement split by a hole
  reads as one document. Whether the prefix can reuse the ordinary multi-line
  scanner or needs an external-scanner change (as the tag did, ADR 0739) is a
  slice 5 finding.
- **The TextMate grammar** (`bynk-lang/vscode-bynk`'s
  `syntaxes/bynk.tmLanguage.json`, copied to
  `site/src/grammars/bynk.tmLanguage.json`; the two files differ today, by
  about 90 diff lines) gains `sql"""` and `sql"` rules shaped like its `html`
  rules, embedding `source.sql`. The `"""sql` rules stay. Once the prefix exists
  the *prefix* is a lexical marker an editor can match, which is what ADR 0739
  needed the tag for.
- **The site's Shiki grammar** is the same file, so it follows the same change.

## 5. Question 2: a Markdown-style fence instead of `"""tag`

### 5.1 What is being proposed

Spell a coloured, multi-line string as a fenced block (three backticks then the
tag, on a line of their own, and three backticks to close), so that "a backtick
block is code, coloured" and "a quote string is a value". The question raised
two sub-questions: whether the fence would be *verbatim* (and so replace
`r"""`), and whether to drop tags and colour by context instead.

### 5.2 Can the lexer take it?

Yes. The backtick is unused (§2.1): there is no token for it, so a fence is
additive in the lexer, and a single backtick inside the text is not a problem
either, since only a *line* of three backticks (or more, as in Markdown) would
close it. MySQL's backtick-quoted identifiers (`` `name` ``), which the MySQL
checker scans for and `select[T]` emits, therefore stay safe inside a fence in
the same way they are inside a `"""` block; a SQL line that began with three
backticks is not a thing.

So the lexer is not what decides this. The cost is elsewhere.

### 5.3 The nesting cost

Bynk examples are written inside ` ```bynk ` fences in the Book, on GitHub, in
READMEs, in issues and PRs, and in model output. In CommonMark a bare closing
line of three backticks closes the outer fence; an inner ` ```sql ` opening line
is not a valid close (a closing fence has no info string), so it is just
content, and the inner *closing* line is what ends the outer block early. The
rest of the example then renders as prose, and the outer closing line opens a
new fence that swallows what follows. The failure is silent and rendering-only.

What it would cost in this repository today:

- **7** ` ```bynk ` blocks in the Book and reference hold a tagged string
  (§2.4), and each would need a longer outer fence (four backticks, or `~~~`).
  More follow whenever an author writes SQL in a guide.
- **Every other surface** an example is pasted into: an issue or PR body, a
  README, a chat answer, a model's output. The model-output case matters most:
  a model writes the outer fence by habit, and a fence inside it fails in a way
  the author does not see until it renders.
- **The editor's own Markdown support breaks the same way.** The Markdown
  injection in `vscode-bynk` (`bynk.markdown-injection.tmLanguage.json`) ends a
  ` ```bynk ` block at the first line of three or more backticks matching the
  opener (`end`), and its `while` stops at any line of 3+ backticks or tildes.
  Colouring would end at the inner fence.
- **Doc blocks hold Markdown.** The content of a `---` doc block is Markdown, and
  `bynk.parse.doc_block_contains_code` strips Markdown fences before testing
  whether the content parses as declarations. A doc that showed a fenced Bynk
  string would nest the same way as a Book example.

This is the reason ADR 0739 gave when it rejected fences, and it has not
changed.

### 5.4 Would a fence be verbatim, and replace `r"""`?

A fence reads as verbatim (nothing in a Markdown fence is an escape), so it is
natural to say it replaces `r"""`. The two questions collide:

- **If a fence is verbatim**, a `sql` fence has no holes, so it cannot carry
  Question 1's parameters. SQL would then have *two* spellings with different
  meanings: `sql"""…\(x)…"""` (checked, bound) and a ` ```sql ` fence (a
  literal `String`, no holes). That is the same trap the issue sets out to
  remove, `html"""` and `"""html` meaning different things, moved from the
  quote to the backtick.
- **If a fence takes escapes and holes**, it is a third multi-line string form
  with `"""` and `r"""` unchanged beside it (ADR 0739: "a second multi-line
  syntax"), and "backtick = verbatim" is lost.

Replacing `r"""` is a breaking change on its own, for a form with nothing to do
with colouring. It should not ride on this decision.

### 5.5 What it would touch

| Surface | Change for fences |
|---|---|
| Lexer and parser | a new token, its closing-line rule, indentation stripping, a recovering path |
| `bynk-fmt` | a new literal form to preserve |
| tree-sitter-bynk | external scanner (`scanner.c`) and `grammar.js` for a new opener and body; today's raw and ordinary multi-line forms already needed one |
| TextMate (vscode-bynk) | the existing per-tag rules (ordinary and raw, for `sql`, `json`, `html`, `css`, `js` and so on) re-expressed for backticks, and the Markdown injection's closing logic |
| Shiki (site) | the same copy of the TextMate file |
| Book and reference | every example holding one gets a longer outer fence |
| First-party code | 3 uses in shop, 21 in app, one migration each (`--fix`) |
| Migration | a `--fix` from `"""tag`, `r"""tag` and `"""` |

### 5.6 The breaking-change cost

A fence replaces `"""tag`; to keep one spelling, the old one would have to go,
and that is breaking. First-party: 24 sites (3 + 21), none in `"""html`. A
`--fix` is mechanical for a tagged `"""`, but a body containing a line of three
backticks cannot be moved verbatim, and a `r"""` body is verbatim while a
fence's escape rules are open (§5.4), so its migration depends on that ruling.
The cost is not the 24 sites; it is the three grammars, the doc surface, and
the habit of every writer and model who ever produced a ` ```bynk ` example.

### 5.7 The alternative: drop tags and colour by context

ADR 0739 explains why this cannot be done in a TextMate grammar (guessing
"first argument of `.run(`" is beyond a regex grammar, and semantic tokens
cannot apply another language's grammar). tree-sitter *can* do it with an
injection query keyed on the call, but only for the method names the query
lists, so a user capability with an `all` operation would be mis-coloured and
anything held in a `const` or `let` would not be coloured at all. It makes
colour depend on a list the compiler does not own.

But Question 1 changes the picture. **The `sql` prefix is itself a lexical
marker.** Once it exists, an editor needs no tag to colour SQL; the tag's main
reason (a statement had to be a plain string to be accepted) goes away. What
remains for `"""tag` is languages with no prefix, `json`, `css`, `js`, `regex`,
which `bynk-lang/shop` does not use (its only tag is `sql`); the app was not read.
So the right shape is neither "fences" nor "no tags", it is:

1. Keep `"""tag` for what has no prefix.
2. Colour SQL by the prefix.
3. Let `"""sql` become a hint.

### 5.8 Comparison

| | Keep `"""tag` (recommended) | Fences | Drop tags |
|---|---|---|---|
| Breaking | no | yes (24 first-party sites) | yes (anything that relies on a tag) |
| Nesting in docs, GitHub, models | none | bites every example | none |
| Editor work | prefix rules only | a new multi-line form in 3 grammars | removes rules, but loses colour for `json`, `css`, `js`, `regex` |
| Clarity of "value vs hint" | the prefix makes the difference visible: `sql"""` is a value, `"""sql` a hint | backtick = hint, quote = value | no hints, nothing to confuse |
| Fits Q1 | yes | no: forces verbatim or a third form (§5.4) | yes, but only for SQL |

### 5.9 Recommendation for Question 2

**Do not adopt fences, and do not drop tags.** Keep `"""tag` as the editor-hint
spelling for languages with no prefix, give SQL its prefix (Question 1), and
make `"""sql` a hint once the prefix ships. The clarity the fence promises is
available more cheaply: the *prefix* shows that a string is a value, and the
tag, unprefixed, shows that it is not.

If the maintainer disagrees, the decision has to be taken **before 1.0**
(§6), because the lexical grammar freezes then.

## 6. The 1.0 position

- **Question 1 is additive and need not land before 1.0.** The prefix is a parse
  error today (§4.8), the type is new, the literal form is experimental, and
  the old forms are untouched. It can ship either side of 1.0, as typed HTML
  did (`typed-html.md` §14). Nothing about it can be made worse by waiting,
  with one exception: the hint for `"""sql` (§4.7) is easier to introduce while
  `"""sql` is still new.
- **Question 2 must be ruled before 1.0, and the ruling is mostly "no".** A
  ruling against fences freezes `"""tag` and `r"""tag` in the 1.0 lexical
  grammar, which is the cheapest outcome. A ruling *for* fences is the only
  breaking choice in this track, and the migration (24 first-party sites plus
  the docs and three grammars) belongs before 1.0, not after.
- **What can wait:** the `Option`-bound-`NULL` hint (S7), list holes (§4.6),
  `Duration` and enum mapping (Q-E), deprecating the `?N` form (Q-G), retiring
  tags altogether (a separate, post-1.0 breaking question that this doc does
  not recommend).
- **One cheap pre-1.0 reservation to consider (Q-H):** the lexer's prefix
  mechanism is `<ident>"` with a table. Writing the table now, with `html`
  and `sql`, costs nothing, and settles that further prefixes are lexical
  additions of the same kind.

## 7. Slices

Each slice is an ordinary increment proposal; `accepted` on its sub-issue is
the approval to build. None begins until its proposal is accepted; S0 also reads the 21 `agilearn-ltd/app` sites, which Q-F's ruling is pending on.

| # | Slice | Notes |
|---|---|---|
| **S0** | ADRs and probes | Land the ADRs for §4.1 (type), §4.2 (mapping), §4.4 (no identifier holes), §4.8 (gate). Probes: (a) can a capability operation take an alternative `Sql` signature, and how do `stub … called with sql == …` and `params` work against it; (b) how a `Sql` hole is represented at run time; (c) D1's bound-parameter limit; (d) the 21 sites in `agilearn-ltd/app`, read for identifier, list and `Option` needs. |
| **S1** | Lexer, parser, formatter | `SqlStr` token and `ExprKind::SqlLit`, via `html_open`'s generalisation. No checker meaning: the literal is refused as unsupported behind the gate, so nothing ships half-working. Fixtures for the lexer's boundary cases (spaced, longer name, raw). |
| **S2** | `Sql` and D1 | The type; `check_sql_literal` (cf. `check_html_literal`); the §4.2 mapping; `Callee::SqlLit`; D1 lowering; `all`, `first`, `run`, `batch`; constants (§4.3); `Option` holes; `Callee::D1Sql` site for literals consumed inline, so `sql_invalid`, `sql_param_count` and `select_field_missing` keep working; `bynk.types.sql_statement_at_boundary` extended; test-tier stubs; following a function whose body is a single `sql` literal (§11.5); the read-out methods `asD1()`, `asPostgres()` and `asMySql()` of a `Sql` (§11.6). |
| **S3** | Postgres and MySQL | `$n` and `?` lowering, `PgStatement` and `MySqlStatement` forms, H4/H5 checks against the lowered text, `transaction`. |
| **S4** | Typed reads and `AnalyticsSql` | `select[T]` and `firstAs[T]` over a `Sql` tail (the tail rule `bynk.types.select_tail_has_select` still holds); `AnalyticsSql.query` with `{dataset}` still a literal brace. |
| **S5** | Editors | tree-sitter-bynk (`sql_string`, injection); vscode-bynk and the site's TextMate grammar; the book's Shiki. Can run alongside S1. |
| **S6** | The `"""sql` hint and `--fix` | §4.7. Non-breaking. Fires on a `"""sql` `const` too and suggests the function form; `--fix` only where safe (§11.5). |
| **S7** | Optional | the `Option` after bare `=` hint (§4.5); the list spread (§4.6), if the corpus asks. |
| **S8** | Docs | reference (`bynk-capabilities.md`, `lexical-grammar.md`, `static-semantics.md`), a Book guide, the migration note for the 7 Book blocks. |

S1 and S5 can start once S0 lands; S2 depends on S1; S3 and S4 on S2; S6 on S2.

## 8. Risks

- **Option C's schema-check gap** (§4.1) is the main product risk: moving SQL
  into helper `fn`s would silently reduce the compile-time SQL checking the
  project is proud of. Mitigation: inline and constant forms are fully
  checked, and the reference should say so.
- **MySQL substitutes text client-side** (`query`, not a prepared statement),
  so a `?` inside a `"…"` string or after `#` is counted. A `sql` literal's
  lowering must not introduce one: a hole's own value is never scanned, and
  the author's `?` in the text is passed through as the existing scanner sees
  it. The lowering must be tested against that scanner.
- **`D1`'s `?1` reuse** (§4.7) raises the parameter count.
- **Two spellings for one thing** for a release or more: `"""sql` + `?N` and
  `sql"""` + holes. This is the intended price of an additive path and is why
  the hint, not an error, is recommended.

## 9. Decisions: the questions and their rulings

The maintainer ruled on 19 December 2026 and accepted every recommendation as
written. **Q1 and Q2 are the two questions of #5492**; the rest are the doc's
own. Each entry below keeps its recommendation, which is now the ruling.

- **Q1.** Add the `sql` prefix with an opaque `Sql` type (§4.1, Option C)?
  *Settled, as recommended: yes; additive and experimental; not a 1.0 blocker.*
- **Q2.** Adopt Markdown-style fences for tagged strings? *Settled, as recommended: no;
  keep `"""tag`, and rule this before 1.0 so the grammar freezes with it.*
- **Q-A.** Is a *verbatim* backtick form wanted for another reason (replacing
  `r"""`)? *Settled, as recommended: no; that is a separate breaking proposal with no link
  to colouring.*
- **Q-B.** Should the hole table (§4.2) be a closed list as written?
  *Settled, as recommended: yes; anything outside it is an explicit backend value.*
- **Q-C.** Accept that a `Sql` produced by a function is not checked against
  the migrations (§4.1)? *Settled, as recommended, then amended on
  19 December 2026 after slice 0's probe (§11.5): no gap. The compiler follows a
  function whose body is a single `sql` literal and checks that literal against
  the migrations; the mitigation is in slice 2, not "later".*
- **Q-D.** Where is `Sql` declared, and what does a unit write to use it
  (`consumes bynk.cloudflare { Sql }`, or implicit with the prefix)?
  *Settled, as recommended: `bynk.cloudflare`, consumed like `SqlValue`.*
- **Q-E.** Map `Duration` and enums in the first slice? *Settled, as recommended: no, refuse
  with a note; add later.*
- **Q-F.** Identifier holes: refuse? *Settled, as recommended: refuse, pending S0's read of
  the 21 sites in `agilearn-ltd/app`; a real need there is answered by a typed
  name.*
- **Q-G.** Deprecate the `?N` / two-argument form? *Settled, as recommended: not in this
  track; revisit one release after S2.*
- **Q-H.** Write the lexer's prefix table before 1.0 even if S1 ships after?
  *Settled, as recommended: yes if cheap, otherwise no harm in waiting.*
- **Q-I.** Should `"""sql` become a hint immediately in S6, or stay silent
  until the prefix is stable? *Settled, as recommended: a hint once the prefix is promoted
  out of experimental, so that the hint never points at an experimental form.
  Amended on 19 December 2026 (§11.5): the hint is not narrowed. It fires on a
  `"""sql` `const` too, and suggests the function form.*

## 10. Docs delta

- `reference/spec/lexical-grammar.md`: the prefix table and a `sql_string`
  rule beside `html_string`, and the ADR 0739 paragraph updated to say "tags
  stay for languages with no prefix".
- `reference/spec/static-semantics.md`: a *Sql literal* section beside *Html
  fragments*.
- `reference/bynk-capabilities.md`: the SQL parameter text, and a table for
  §4.2.
- The Book: a guide for `sql` literals; the 7 blocks that hold `"""sql` are
  updated when the hint lands.
- The decision log: the ADRs of S0.

## 11. Slice 0 findings (the probes)

Written for #5495. Code is cited by symbol as of `e926c42e`. Nothing here
overturns a ruling of 19 December 2026. Two findings changed what a later slice
does; the maintainer ruled on both on 19 December 2026 (§11.5), and a third
ruling added read-out methods on `Sql` to slice 2 (§11.6).

### 11.1 Probe (a): an alternative `Sql` form of an operation

**Capability operations have one signature each, and no overloading.** The
`D1` capability in `bynk-std/lib/cloudflare/bynk.cloudflare.bynk` declares one
`fn` per name (`all`, `first`, `run`, `batch`). The checker finds the operation
by name alone (`cap.ops.iter().find(|o| o.name == method.name)` in
`bynk-check/src/checker/calls.rs`), and then refuses a different argument count
(`bynk.capability.op_arity`, `op.params.len() != args.len()`). A second
`all(stmt: Sql)` declaration would never be found, and a second name
(`allSql`) would split the surface. `select[T]` and `firstAs[T]` are already
outside the declared operations: they are *compiler-lowered typed reads*
(`d1::is_typed_read`, `d1::check_typed_read`, `Callee::D1Select`,
`lower_d1_select_call` in `bynk-emit/src/emitter/lower_call/platform.rs`), and
`AnalyticsSql.query` skips the arity check by its own condition
(`analytics_query`, `op.params.len() == args.len()`).

**Recommendation: no overload; a front-end desugar at the call.** The `Sql`
form is a *call form* the checker recognises and lowers to the existing
two-argument operation, as it does for `select`:

1. In `check_sql_argument` (`bynk-check/src/checker/d1.rs`, called from
   `calls.rs` before the arity check), when the first argument has type `Sql`
   and there is no second argument, take the lowering path: type the literal's
   holes, map them for the instance's backend (`derived_from`), and record a new
   `Callee` (say `Callee::SqlCall`) holding the lowered text and the parameter
   list. The arity check is skipped for this form as it is for `analytics_query`.
2. For a literal written inline, record the `Callee::D1Sql(D1SqlSite)` site as
   today, with `text` as the lowered text (`?1…`) and `passed` the hole count, so
   `bynk.d1.sql_invalid`, `sql_param_count` and `select_field_missing` apply
   unchanged. `sql_literal_text` is the function to extend: it follows a
   `String` constant to a literal; it should follow a hole-free `Sql` constant
   likewise.
3. The emitter lowers the call to the existing runtime operation with
   `(text, params)`, so `WorkersD1`, `WorkersPostgres`, `WorkersMySql` and the
   in-memory D1 double (the real `WorkersD1` over `node:sqlite`, in
   `testgen/stubs.rs`) are untouched.
4. `batch` and `transaction` take `List[Sql]`: the same recognition on the list's
   elements, each lowered to the statement record, beside `record_batch_sites`.

**Stubs and `expect … called with`.** The observation predicate is scoped over
the operation's declared parameters by name (`op_info.param_names` in
`checker/expressions.rs`: `sql` and `params`), and the generic call wrapper
records what the runtime operation receives. Because the `Sql` form lowers to
the two-argument call, `stub D1.all(_, _) returns …` and
`expect D1.all called with sql == "SELECT … WHERE id = ?1"` work unchanged, and
the text a test sees is the *lowered* text (`?1`, `$1`, `?`). The reference
should say so. A statement's holes are visible to a test as `params`, in order.

**Symbols to change:** `d1::check_sql_argument`, `d1::sql_literal_text`,
`d1::SQL_TEXT_OPS`, `d1::is_sql_statement_type` (add `Sql` to the
non-boundary rule), `d1::record_batch_sites`, the arity branch in
`calls.rs`, `Callee` in `checker.rs` (one new variant), the new
`check_sql_literal` beside `fragments::check_html_literal`, and in
`bynk-emit` a `lower/sql_literal.rs` beside `lower/html_literal.rs` with the
call lowering beside `lower_d1_select_call`. The `bynk.cloudflare` library
gains the `Sql` type (and no operation changes).

### 11.2 Probe (b): the run-time representation of a `Sql`

Today `Html` is a branded `string` that costs nothing at run time
(`emitter/lower/html_literal.rs`: a template literal whose holes are escaped
by the context the checker recorded). A `Sql` cannot be a string, because its
hole values must stay values until the backend is known.

**Inline at the call (the common case): no object at all.** Where a literal is
the argument of a consuming call, the checker knows the backend, so the emitter
lowers directly to the two-argument form:

```ts
// D1.all(sql"SELECT id FROM orders WHERE owner = \(owner) AND total > \(min)")
cap.all("SELECT id FROM orders WHERE owner = ?1 AND total > ?2",
        [{ tag: "Text", value: owner }, { tag: "Integer", value: min }])
```

**When a `Sql` escapes (a `let`, a `const`, a function result):** chunks plus
neutral tagged values.

```ts
type SqlHole =
  | { readonly kind: "null" }
  | { readonly kind: "text" | "int" | "real" | "bool" | "decimal" | "instant" | "bytes"; readonly value: unknown }
  | { readonly kind: "explicit"; readonly value: { readonly tag: string; readonly value?: unknown } };
type Sql = { readonly chunks: readonly string[]; readonly holes: readonly SqlHole[] };
// chunks.length === holes.length + 1; a hole-free Sql is { chunks: [text], holes: [] }
```

A helper `__bynkSqlLower(sql, "d1" | "pg" | "mysql")` joins the chunks with
`?n`, `$n` or `?` and maps each hole to its backend's variant (`{ tag: "Text", … }`,
`{ tag: "PgText", … }`, `{ tag: "MySqlText", … }`; the variants are plain
`{ tag, value }` objects, as `cloudflare.binding.ts` reads them). The backend
tag is a constant the emitter writes at the consuming call. `Decimal` and
`Instant` keep their run-time forms (`__bynkDecimalToString` and the binding's
own handling in `WorkersD1.param`), since the lowering produces the variant and
the binding converts as it does today. A `Sql` is a first-party opaque type, so
it has no codec and no equality beyond reference; both follow from
non-boundary and non-storable. The `Option` hole's run-time form is read in
slice 2 against the emitted `Option` representation.

### 11.3 Probe (c): D1's bound-parameter limit

Cloudflare's documentation (read through its documentation search; no account
or live call) says: *"D1 allows 100 bound parameters per query"*
(`developers.cloudflare.com/d1/worker-api/prepared-statements/`, and
`/d1/platform/limits/`), a maximum SQL statement length of 100 KB that applies
to each statement inside a `batch`, and a maximum query duration of 30 seconds.
The same page documents the list idiom this track recommends in §4.6: bind a
JSON array as **one** string and expand it with `json_each` (`WHERE id IN
(SELECT value FROM json_each(?1))`); *"the JSON string counts as one bound
parameter"*. The repository itself states no limit.

**Consequences.** The limit is per query, and `?1` reused binds *one* parameter,
whereas `\(x)` twice binds two (§4.7), so converting a statement that reuses
`?1` many times raises its count. The corpus in §11.4 peaks at 12 holes, far
below 100, so the limit does not bite today. It does bound any list spread
(§4.6): a spread of more than about 100 elements fails at the database, so the
`json_each` form is the right one for a list of unbounded length. A diagnostic
for a `sql` literal with more than 100 holes is cheap (a literal's hole count is
known at compile time) and should land in slice 2.

### 11.4 Probe (d): the `agilearn-ltd/app` sites

Read read-only from `api/src/agilearn/api/{certificates,report,service,metrics}.bynk`
(commit `396ffa96`). The issue says 21 sites; this checkout has **29**
`"""sql` literals (certificates 2, report 2, service 13, metrics 12), and none
in the test suites. The extra eight are probably later work than the count in
#5492; every one is in the table.

Reading the call site of each: *Style* is `inline` (the literal is the call's
argument) or `const` (a module `const …: String = """sql` that the call names);
*Reuse* is whether a `?N` occurs more than once; *Needs* is what the statement
asks of a `sql` literal beyond plain scalar holes.

| Site | Style | `?N` (distinct / occurrences) | Reuse | Needs |
|---|---|---|---|---|
| certificates:153 | inline | 1 / 1 | no | none |
| certificates:175 | inline | 1 / 1 | no | none |
| report:138 `ReportSpanSql` | const | 2 / 2 | no | none |
| report:162 `ReportRowsSql` | const | 4 / 9 | yes | none |
| service:2184 `CheckStatementSql` | const | 5 / 10 | yes | an `Option` default (`""`), by hand |
| service:2218 `InsertStatementSql` | const | 12 / 12 | no | three `Option` holes to `NULL`; two values already `SqlValue` |
| service:2430 `ActivitySql` | const | 5 / 5 | no | none |
| service:2527 `UnfinishedSql` | const | 2 / 3 | yes | none |
| service:2584 | inline | 1 / 2 | yes | none |
| service:2698 | inline | 1 / 1 | no | none |
| service:2726 | inline | 2 / 4 | yes | none |
| service:2769 `OverdueSql` | const | 2 / 2 | no | `LIMIT ?1` (a bound limit) |
| service:2943 | inline | 1 / 1 | no | none |
| service:3312 | inline | 1 / 1 | no | none (one of two branches of a `match`) |
| service:3321 | inline | 0 / 0 | no | none: no parameters, `[]` |
| service:3373 | inline | 1 / 1 | no | none |
| service:3399 | inline | 3 / 3 | no | none |
| metrics:63 `RolledSql` | const | 1 / 1 | no | none |
| metrics:74 `MarkRolledSql` | const | 2 / 2 | no | passes three, uses `?1` and `?3` (`?2` unused) |
| metrics:81 `SignUpsSql` | const | 2 / 3 | yes | shared params |
| metrics:91 `ActivatedSql` | const | 2 / 4 | yes | shared params |
| metrics:106 `VisitedSql` | const | 2 / 3 | yes | shared params |
| metrics:118 `EventsSql` | const | 2 / 3 | yes | shared params |
| metrics:133 `AttemptsSql` | const | 2 / 3 | yes | shared params |
| metrics:141 `FirstAttemptsSql` | const | 2 / 3 | yes | shared params |
| metrics:171 `ActiveTimeSql` | const | 2 / 3 | yes | shared params |
| metrics:179 `ActiveLearnersSql` | const | 2 / 3 | yes | shared params |
| metrics:193 `FlashcardsSql` | const | 2 / 9 | yes | shared params |
| metrics:226 `ReturnedSql` | const | 4 / 6 | yes | passes five, uses `?2` to `?5` (`?1` unused) |

**Totals (29 sites):**

- **Identifier holes: 0.** No statement needs a name from a value.
- **List holes (`IN (…)`): 0.** Every `IN` is a fixed list of string constants
  in the text (`verb IN ('visited', …)`).
- **`Option` holes: 1 site, 3 holes** (`InsertStatementSql`, whose call writes
  `match course { Some(c) => Text(c), None => Null }` three times). One more
  `Option` is turned into `""` rather than `NULL` and stays an explicit
  expression.
- **Explicit `SqlValue` pass-through: 1 site** (`InsertStatementSql` takes two
  values that are already `SqlValue`s).
- **`?N` reuse: 15 of 29.** All are the same value used twice or more in one
  statement; the highest is 9 occurrences of 4 values.
- **Unused parameters: 2 sites** (`MarkRolledSql` passes `?2` it does not read;
  `ReturnedSql` passes `?1` it does not read).
- **Style: 19 of 29 are a module `const` that is reused with a shared or
  computed parameter list; 10 are inline.** `rollupStatements` builds nine
  `SqlStatement`s from one `day` list.
- **Largest parameter count after conversion:** 12 holes, `InsertStatementSql`
  (the limit in §11.3 is 100).

### 11.5 Conclusions and the maintainer's rulings

**Q-F (identifier holes): confirmed.** The corpus has no identifier hole, no
list hole and no dynamic name. Nothing here asks the maintainer to re-rule
Q-F, and the refusal stays.

**The corpus is mostly `const` statements, and the accepted gap (Q-C) fell on
it.** 19 of 29 sites keep their SQL in a module `const` and pass parameters
separately, often a list shared across several statements. A `const` cannot
hold a literal with holes (§4.3), so converting one means turning it into
`fn xSql(a, b) -> Sql`. Those statements are prepared against the migrations
now (a `const` is followed by `sql_literal_text`), so with the gap of Q-C as
first ruled a conversion would drop the compile-time check on exactly the
statements that have the most SQL. The maintainer ruled on 19 December 2026:

1. **Agreed: the Q-C mitigation is in slice 2.** The compiler follows a
   function whose body is a single `sql` literal, and checks that literal
   against the migrations as it checks an inline one (the lowered text is the
   `D1SqlSite` text; its hole count is `passed`). A function with any other
   body is not followed, and its `Sql` is not checked, as §4.1 says. This closes
   the gap for the style the corpus uses.
2. **Amended: the slice 6 hint is not narrowed.** With (1), converting a
   `const` to `fn xSql(…) -> Sql { sql"""…""" }` loses no check, so the hint
   fires on a `"""sql` `const` as on an inline literal, and suggests the
   function form. The maintainer prefers that style anyway, since a function is
   testable and states what the statement needs, and will amend
   `agilearn-ltd/app`'s queries to match. `--fix` stays machine-applicable only
   where it is safe: a literal text and a list-literal `params` at the call
   (§4.7). A shared or computed parameter list, such as `metrics.bynk`'s `day`,
   is suggestion-only.
3. **New for slice 2: how a test observes a `Sql`** (§11.6): ordinary read-out
   methods, `q.asD1()`, `q.asPostgres()` and `q.asMySql()`, available
   everywhere (not test-tier-only), on the precedent of `Html`'s `toString()`.

**The hole count of a converted statement.** `?1` reuse is in 15 of 29 sites,
so converting binds each reused value several times. This is harmless at 12
holes or fewer (§11.3), and §4.7 already makes a reused `?N` whose expression
is not a bare name a suggestion rather than a fix.

**Smaller notes:** a statement can pass a parameter it never reads (two sites),
and the `--fix` drops it; a hole in `LIMIT ?1`, `date(?1 / 1000, …)` and a
`SELECT ?3 AS metric` is a bound value in an expression position and needs no
special case; and a `sql` literal's lowering must keep `?` that the author
wrote inside a SQL string or comment (the report statements carry `--`
comments) out of the placeholder count.

### 11.6 Reading a `Sql` out: `asD1()`, `asPostgres()` and `asMySql()`

**The need.** `Sql` is opaque: nothing builds one from a `String`. A function
that returns `Sql` is the style §11.5 prefers because it is testable, but a
test has to assert on what the function returns, and today a statement is seen
only through a stub after the call has run (`expect D1.all called with
sql == …`).

**The precedent, and the ruling.** `Html` is opaque in the same way, and it is
read out with `h.toString()` *everywhere*, not in tests alone: the reference
says it gives "the markup, for a test or another kind of body", and the testing
reference has a test snapshot `page.toString()`, because `Html` is not
`Codable`. Opacity is one-way: nothing builds an `Html` from a `String` except
the audited `Html.unsafe`, and reading out is always allowed. The maintainer
ruled on 19 December 2026 that `Sql` follows that: **the read-out is not
test-tier-only.**

**The methods.** Three ordinary methods, available wherever a `Sql` is, each
giving the *existing* statement record for that backend:

| Method | Gives | Text and values |
|---|---|---|
| `q.asD1()` | `SqlStatement` | the lowered text with `?1…`, and the `SqlValue`s the holes bind |
| `q.asPostgres()` | `PgStatement` | the text with `$1…`, and the `PgValue`s |
| `q.asMySql()` | `MySqlStatement` | the text with `?`, and the `MySqlValue`s |

A test asserts with the language it already has:
`expect activatedSql(0, 86400000).asD1().params == [Integer(0), Integer(0),
Integer(86400000), Integer(0)]`, or on `.sql`. The method names carry the
backend, so no backend argument is needed and reading is no use of a capability
(no `given`). The records are the ones `batch` and `transaction` already take, so
a statement read out can be passed on.

**One lowering.** The methods call the lowering the consuming call uses (§11.2,
`__bynkSqlLower` at run time and the checker's lowering at compile time). A
statement observed through `called with sql == …` has exactly the text and
parameters `q.asD1()` gives, so a test cannot see one in a stub and another
here.

**Why reading out cannot launder SQL.** The result is a `SqlStatement`,
`PgStatement` or `MySqlStatement` whose text came from a literal, and a record
built this way carries no text a literal did not write. How a statement record is
treated today shows that it passes the same rule as one built by hand:

- The literal-only rule is checked at *construction*, in
  `check_statement_fields` (`bynk-check/src/checker/d1.rs`): in
  `SqlStatement { sql: …, params: … }` the `sql` field must satisfy
  `sql_literal_text`. A shorthand `sql` field, which reads a binding, is
  refused, and the function's own comment says "a spread that keeps `sql`
  copies a statement that was itself built from a literal".
- A statement that is *returned* or *passed* is trusted, not re-checked:
  `rollupStatements` in `agilearn-ltd/app`'s `metrics.bynk` returns
  `List[SqlStatement]` built from `const`s, and a handler passes the list to
  `batch`. An `asD1()` result is such a statement, whose text came from a
  literal, so it passes the same rule and no new rule is needed.
- The records stay non-storable and non-boundary
  (`bynk.types.sql_statement_at_boundary`), so a statement read out cannot be
  received from, or sent to, the outside.
- Reading `.sql` out of the record gives a plain `String`. A `String` reaches a
  SQL call only as a literal or a constant (`bynk.types.sql_not_literal`), and
  `q.asD1().sql` is neither, so it cannot be written into a new
  `SqlStatement { sql: … }` or passed as the text of `all`, `first` or `run`.
  `SqlStatement { ..q.asD1(), params: […] }` copies the literal's text and
  replaces only the *values*, which bind as parameters.

Nothing here builds a `Sql`, so its text stays a compile-time constant and every
hole a bound value. A hole that is a `Secret` is refused (§4.2), so a secret
cannot appear in the read-out's `params`.

**Snapshots.** `Sql` is not `Codable`, as `Html` is not: it is non-boundary and
non-storable (`bynk.types.sql_statement_at_boundary`, extended), and a statement
record has no `Json` codec target, so snapshotting either is
`bynk.test.snapshot_not_codable`, whose note should say what to write. A test
snapshots the text, a `String`: `expect activatedSql(0, 86400000).asD1().sql
matches snapshot "activated"`, or compares the record or its `params` with
`==`.

**ADR.** This needs its own record, the fifth ADR in the slice 0 pending file
(`sql-read-out`). It is slice 2's scope.

### 11.7 A worked example: `ActivatedSql`

`api/src/agilearn/api/metrics.bynk` today keeps the statement in a `const` and
the parameters in a list shared by nine statements:

```bynk,fragment
const ActivatedSql: String = """sql
	INSERT INTO daily_counts (day, metric, subject, value)
	SELECT date(?1 / 1000, 'unixepoch'), 'activated', '', count(DISTINCT d.learner)
	FROM statements d
	WHERE d.verb = 'lesson-completed' AND d.stored_at >= ?1 AND d.stored_at < ?2
	AND NOT EXISTS (
		SELECT 1 FROM statements p
		WHERE p.learner = d.learner AND p.verb = 'lesson-completed' AND p.stored_at < ?1
	)
	HAVING count(*) > 0
	"""

// … in rollupStatements:
//   let day = [Integer(start), Integer(end)]
//   SqlStatement { sql: ActivatedSql, params: day }
```

It becomes a function that states what it needs. `start` is bound three times
and `end` once, as `?1` and `?2` were used, so the statement has four holes:

```bynk,fragment
fn activatedSql(start: Int, end: Int) -> Sql {
	sql"""
	INSERT INTO daily_counts (day, metric, subject, value)
	SELECT date(\(start) / 1000, 'unixepoch'), 'activated', '', count(DISTINCT d.learner)
	FROM statements d
	WHERE d.verb = 'lesson-completed' AND d.stored_at >= \(start) AND d.stored_at < \(end)
	AND NOT EXISTS (
		SELECT 1 FROM statements p
		WHERE p.learner = d.learner AND p.verb = 'lesson-completed' AND p.stored_at < \(start)
	)
	HAVING count(*) > 0
	"""
}
```

What each part of this track does for it:

- **Checking.** The body is a single `sql` literal, so the compiler follows
  the function (§11.5, 1) and prepares the lowered text against the migrations:
  `sql_invalid`, `sql_param_count` (four holes against `?1…?4`) and the rest
  apply as they did to the `const`. No check is lost.
- **Lowering for D1.** The text is `… date(?1 / 1000, 'unixepoch') … >= ?2 …
  < ?3 … < ?4 …` and the values `[Integer(start), Integer(start), Integer(end),
  Integer(start)]`. The reuse of `?1` becomes three bound parameters, well under
  the 100 of §11.3.
- **The call site.** `rollupStatements` returns `List[Sql]` and lists
  `activatedSql(start, end)` among the others; `D1.batch` takes the list
  (§11.1, 4). The shared `day` list is no longer needed for this statement.
- **A test.** `expect activatedSql(0, 86400000).asD1().params == [Integer(0),
  Integer(0), Integer(86400000), Integer(0)]` states the binding order, and
  `activatedSql(0, 86400000).asD1().sql` can be snapshotted (§11.6).
- **The hint and the fix.** The `"""sql` `const` draws the slice 6 hint
  suggesting `fn activatedSql(…) -> Sql`. `--fix` does not rewrite it: its
  parameters are a shared list built elsewhere (`day`), so the change is
  suggestion-only (§11.5, 2).

### 11.8 What each slice takes from this

- **Slice 1** (lexer, parser, formatter) is unchanged.
- **Slice 2** gains the desugar of §11.1; the inline-no-object lowering of
  §11.2; a diagnostic for more than 100 holes (§11.3); the Q-C mitigation, the
  following of a function whose body is a single `sql` literal (§11.5, 1); and
  the read-out methods of §11.6.
- **Slice 6** is not narrowed: the hint fires on a `"""sql` `const` and
  suggests the function form, and `--fix` is machine-applicable only for a
  literal text with a list-literal `params` at the call (§11.5, 2).
- **Slice 0's own ADRs** are in `design/pending/claude-d7-5495-sql-s0.md`: five,
  with `sql-read-out` the fifth.
