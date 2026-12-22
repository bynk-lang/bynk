---
title: Operators & built-ins
---
## Operators

| Operator | Arity | Operands | Result | Notes |
|---|---|---|---|---|
| `+` `-` `*` `/` | binary | `Int` (or `Float`; or `Decimal` for `+` `-` `*`) | `Int` | arithmetic; no `%` (a `%` is the error `bynk.parse.no_remainder_operator`, which points at `Int.rem` and `Int.mod`, [below](#remainder)); `/` on `Int` truncates and on `Float` divides, but is not defined on `Decimal` ([below](#decimal-arithmetic)); on `Int`, a result past ±(2^53 − 1) faults ([below](#int-overflow)) |
| `-` | unary | `Int` (or `Decimal`) | `Int` | negation |
| `==` `!=` | binary | same equality-supporting type (compared structurally) | `Bool` | non-associative |
| `<` `<=` `>` `>=` | binary | two operands of the same [`Ord`](/reference/types/#ordering-your-own-types) type | `Bool` | comparison; IEEE on `Float` (`NaN < x` is `false`) |
| `&&` `\|\|` | binary | `Bool` | `Bool` | logical |
| `!` | unary | `Bool` | `Bool` | logical not |
| `implies` | binary | `Bool` | `Bool` | logical implication (`P implies Q` ≡ `!P \|\| Q`, directional); lowest precedence; in invariant predicates ([invariants](/reference/agent-invariants/)) |
| `is` | binary | sum value + pattern | `Bool` | variant test, may bind ([guide](/book/guides/type-system/narrow-with-is/)) |
| `?` | postfix | `Result` | unwraps `Ok` | propagates `Err`; only in a `Result`-returning fn |
| `<-` | bind | `Effect[T]` | `T` | sequences an effect in a `let` |

There is no string concatenation operator: `+` requires numeric operands.

## Precedence

Lowest to highest:

1. `expect` (in expression position)
2. `implies` *(lowest-precedence operator; predicate language)*
3. `||`
4. `&&`
5. `==` `!=` `is` *(non-associative — no chaining)*
6. `<` `<=` `>` `>=`
7. `+` `-`
8. `*` `/`
9. unary `-` `!`
10. postfix: `?`, `.field`, `.method(…)`, calls

So `expect x == 1` parses as `expect (x == 1)`, and `a + b * c` as `a + (b * c)`.

## Remainder {#remainder}

Bynk has no `%` operator. Writing one is the error `bynk.parse.no_remainder_operator`,
which names the two methods that do the work (`Int.rem` and `Int.mod`):

| Write | Sign of the result | Same as |
|---|---|---|
| `a.rem(b)` | the dividend's (`(-7).rem(2)` is `-1`) | C, Java and JavaScript's `%` |
| `a.mod(b)` | the divisor's (`(-7).mod(2)` is `1`) | Python's `%` |

When both operands are plain names or integer literals, the error offers a quick fix (never applied automatically, since only `Int` has `rem`) that
rewrites `n % 2` to `n.rem(2)`; check that you wanted the dividend's sign, and change
it to `.mod` for a cyclic index. Any other operand, such as `(a + b) % size`, gets the
explanation without a fix.

## Int overflow {#int-overflow}

An `Int` holds every whole number from −9007199254740991 to 9007199254740991
(±(2^53 − 1)). A `+`, `-` or `*` whose result is outside that range faults:

```text
Int overflow: 9007199254740991 + 1 is past the safe Int range
```

The same holds for `Duration` and `Instant`, which are whole milliseconds, and
for the running total of a `sum`. A fault ends the handler as any other does: an agent
handler stores nothing, an HTTP route answers `500`, a cron run is recorded as failed,
and a queue message is retried. The log names it `BynkIntOverflow`, with the operation
and its operands.

An agent never stores an `Int`, `Duration` or `Instant` outside the range, because storing
one faults too.

Most programs never get near the limit. One that multiplies values it does not
bound can. `bynk check --int-overflow`
[lists those multiplications](/reference/tooling/bynk-cli/#finding-multiplications-that-can-overflow).
Three ways to deal with one:

- give an operand a refined type, such as `Int where InRange(0, 1000)`, so an
  out-of-range value is refused where it enters;
- in a hash or a checksum, take `.mod(m)` after each step rather than at the end,
  with an `m` below 2^26 or so, so that the product of two remainders fits;
- use `Decimal` when the number really is that large, or `Float` when an
  approximate answer will do.

## Decimal arithmetic

`Decimal` is exact base-10 arithmetic. Its operand and result rules:

| Expression | Result | Notes |
|---|---|---|
| `Decimal + Decimal`, `Decimal - Decimal` | `Decimal` | exact; the result has the larger of the two scales |
| `Decimal * Decimal` | `Decimal` | exact; the result's scale is the sum of the two |
| `-Decimal` | `Decimal` | exact |
| `Decimal / Decimal` | rejected | `bynk.types.decimal_division_unscaled`: a quotient has no exact answer, so write `a.div(b, scale, RoundingMode.<mode>)` |
| `Decimal == Decimal`, `<`, `<=`, `>`, `>=` | `Bool` | by numeric value, so `1.20d == 1.2d` |
| `Decimal` with `Int` or `Float`, in any operator | rejected | `bynk.types.no_numeric_coercion`; use `Decimal.fromInt(n)` or a decimal literal |

See [Decimal](/reference/types/#decimal) for rounding, parsing and the wire
form.

## Duration & Instant arithmetic

`Duration` (a span) and `Instant` (an absolute point in time) compose through a
fixed operator surface; every other numeric mix between them — or with `Int` — is a
`bynk.types.no_numeric_coercion` error.

| Expression | Result | Notes |
|---|---|---|
| `Duration ± Duration` | `Duration` | subtraction is unclamped (may go negative) |
| `Duration * Int` / `Int * Duration` | `Duration` | scalar scaling |
| `Duration` vs `Duration` (`<` `<=` `>` `>=`) | `Bool` | comparison |
| `Instant ± Duration` | `Instant` | advance / retreat |
| `Instant - Instant` | `Duration` | the span between |
| `Instant` vs `Instant` (`<` `<=` `>` `>=`) | `Bool` | chronological ordering |

`Instant` is **orderable** (so `sortBy`/`min`/`max` key on it) but **not numeric**
(`sum`/`average` reject it). Timestamp math goes through `Instant` —
`Clock.now() + 5.minutes` is `Instant + Duration`. There is no `Int + Duration ->
Int` clock-math coercion; mixing `Instant` with `Int`
is an error. Convert explicitly with `d.toMillis()` / `Duration.millis(n)` and
`t.toEpochMillis()` / `Instant.fromEpochMillis(n)`, and to RFC 3339 text through
`t.toIso()` / `Instant.fromIso(s)`. See [types](/reference/types/#duration).

## Other expression forms

| Form | Meaning |
|---|---|
| `if c { … } else { … }` | conditional expression; branches share a type |
| `match e { … }` | exhaustive pattern match ([types](/reference/types/#matching)) |
| `let x = e` / `let x: T = e` | binding; `let x <- e` binds an effect |
| `T.of(…)` | refined/opaque checked construction; `T.unsafe(…)` is opaque-only ([refined types](/reference/refined-types/)) |
| `name := e` | write a `store Cell` field; committed at handler end ([agents](/reference/agents/)) |

## Built-in types

`Int`, `Float`, `String`, `Bool`, `Duration`, `Instant`, the unit `()`, and the
generics `Result[T, E]`, `Option[T]`, `Effect[T]`, `HttpResult[T]`, `Stream[T]`,
`Query[T]`. See the [type system reference](/reference/types/).
