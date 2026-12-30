---
title: Refined-type API
---
A refined type is a base type plus one or more predicates:

```bynk
type Age = Int where InRange(0, 150)
type Username = String where MinLength(3) && MaxLength(20)
```

Predicates are combined with `&&`. A refined type emits a branded type plus a
constructor object with `.of` — its only runtime constructor. A value
enters the type through `.of` (checked) or compile-time literal admission; there
is no `.unsafe` escape hatch (that is opaque-only).

## Predicates

Every argument below is a literal of the type it names, or a constant under one
rule (see [Constants](/reference/constants/)): the constant is declared exactly that type
(not a refined one), is bound to a literal or to another such constant, and may
come from a commons the unit `uses`. The compiler replaces it with its literal
before the refinement is read, so `InRange(1, MaxQty)` with `const MaxQty: Int = 100`
checks, admits and rejects as `InRange(1, 100)` does. A constant that does not meet
the rule is `bynk.refine.bound_not_literal`. A computed bound (`MaxQty + 1`) is not
supported.

### Int

| Predicate | Holds when |
|---|---|
| `NonNegative` | value ≥ 0 |
| `Positive` | value > 0 |
| `InRange(lo, hi)` | lo ≤ value ≤ hi (inclusive) |
| `AtLeast(lo)` | value ≥ lo (inclusive) |
| `AtMost(hi)` | value ≤ hi (inclusive) |

These apply to `Int`, `Float`, `Decimal` and `Duration`. The `InRange`, `AtLeast`
and `AtMost` bounds are literals of the base's own type: `0`, `0.0`, `0.00d` or,
for a `Duration`, `1.second`; a bound of another type is
`bynk.types.no_numeric_coercion`. `AtLeast` and `AtMost` state a one-sided limit
without inventing the other end; they overlap `NonNegative` (`AtLeast(0)`) as
`InRange` already does, and an `AtLeast` above an `AtMost` is
`bynk.types.empty_refinement`.

A `Duration` is compared in milliseconds, so `type Ttl = Duration where AtLeast(60.seconds)`
admits `30.days` and refuses `30.seconds` when the program compiles, and `Ttl.of(d)` gives a
`ValidationError` for a computed span under a minute. The `bynk.cloudflare` KV types
`KvTtl` and `KvCacheTtl` are such refinements ([KV](/reference/bynk-capabilities/#metadata-expiry-and-binary-values)).

### String

| Predicate | Holds when |
|---|---|
| `NonEmpty` | length ≥ 1 |
| `MinLength(n)` | length ≥ n, counted in code points |
| `MaxLength(n)` | length ≤ n, counted in code points |
| `Length(n)` | length = n, counted in code points |
| `Matches(regex)` | the whole string matches `regex` (anchored), in Unicode mode; may open with `(?i)` or `(?s)` |
| `IsoDate` | a calendar date, exactly `YYYY-MM-DD` (years 0000-9999), and a date that exists |
| `Cron` | a valid Cloudflare cron schedule: five fields separated by exactly one space ([cron](/reference/cron/)) |

A `String`'s predicate length is in **code points**, so an emoji counts once; it agrees with
`chars()` and with the `maxLength` of the published OpenAPI. `s.length()` is different: it counts
UTF-16 code units, so `"🙂".length()` is `2`.

`IsoDate` is the date half of RFC 3339 and the date rule `Instant.fromIso`
applies: months and days must exist (`2028-02-29` and `2000-02-29` do,
`2026-02-29`, `1900-02-29`, `2026-02-30` and `2026-13-01` do not), and nothing
but zero-padded `YYYY-MM-DD` is accepted. A string literal is checked at compile
time; `.of`, `Json.decode` and the HTTP boundary (a `400 RefinementViolation`)
apply the same rule. A `Day` stays a `String` everywhere else. For the day's
first instant, `Instant.fromIso("\(day)T00:00:00Z")` is always `Some`.

`Cron` admits exactly the schedules Cloudflare's cron triggers accept, which a
`Matches` regex cannot express (a range must run low to high, a step must be at
least one, `L`, `W` and `#` appear only in certain fields). A literal is checked
at compile time, and `.of`, `Json.decode` and the HTTP boundary apply the same
rule. The prelude type `CronSchedule = String where Cron` names it. OpenAPI
exports `Cron` as `type: string` with `x-bynk-format: cron`.

A predicate must apply to the base type (`bynk.types.predicate_base_mismatch`).
An `InRange` with `lo > hi` is rejected (`bynk.types.inverted_range`), as is a set
of predicates that admit no value (`bynk.types.empty_refinement`) or a negative
length (`bynk.types.negative_length`). An invalid regex is
`bynk.types.invalid_regex`.

A `Matches` pattern is the same dialect as the [`String` regex methods](/reference/types/#regular-expressions):
it runs as a JavaScript `RegExp` in **Unicode mode** (`u`), so `Matches(r"[\p{L}\p{M}' -]+")` admits an
internationalised name and `Matches(".")` admits one astral character, not half of one. `\w`, `\d` and `\b`
stay ASCII (use `\p{L}` and `\p{Nd}`). The pattern may open with one flag group, `(?i)` or `(?s)`, each at most
once, which becomes the `RegExp` flags (`Matches(r"(?i)[a-z]{3}-\d{4}")`); `(?m)` means nothing when the whole string
is tested and is `bynk.types.invalid_regex`, as is a pattern invalid under `u`. A flag group inside the pattern,
such as `(?i:…)`, or a group name used twice fails on Node 22 and draws the warning `bynk.types.regex_needs_newer_node`. The `RegExp` is built once, not on every check.
In the published OpenAPI a `(?i)` pattern is written out letter by letter (`[aA]`); one that cannot be
(a property escape under `i`) is left out and the schema's `description` says so, so a published pattern never disagrees
with the check.

A `Matches`, `IsoDate` or `Cron` refinement may be followed
by `@example("…")`, a test witness for `Val` that the compiler checks against
the refinement ([`@example`](/reference/testing/#val-example)). The emitted boundary check runs a `Matches` regex
under the platform's backtracking `RegExp`, on untrusted input, so the compiler
rejects a regex that can match the same text along many paths (a
denial-of-service risk):

- `bynk.types.catastrophic_regex`: exponential ambiguity, such as nested
  repetition (`(a+)+`), overlapping alternatives (`(a|a)+`, `(\d|\d\d)+`) or a
  bounded repeat inside a loop or of an ambiguous body (`(a{2,3})+`,
  `(?:a|a){0,24}`). It also covers a regex the
  compiler cannot analyse, such as a backreference inside an unbounded repeat.
  Nesting alone is not the test: a repeated group that must open with a
  character the preceding repetition cannot match is unambiguous and accepted,
  as in the slug `[a-z]+(-[a-z]+)*`, `[a-z0-9]+(\.[a-z0-9]+)*` and
  `\d+(,\d{3})*`. An optional separator (`[a-z]+(-?[a-z]+)*`) is ambiguous
  and refused.
- `bynk.types.polynomial_regex`: two repetitions that can split the same text
  (`\d*\d*`). With a `MaxLength`, `Length` or `IsoDate` (ten characters) predicate in the same refinement
  small enough for the pattern's degree (at most 3,162 characters for two
  overlapping repetitions, 215 for three) it is only a warning,
  `bynk.types.polynomial_regex_capped`, because length predicates are always
  checked before `Matches`.

`(foo|foobar)+` is accepted: its alternatives overlap, but each text splits into
them only one way.

### List, Set and Map

A `List`, a `Set` or a `Map` carries the four length predicates, counting what it holds:

| Predicate | Holds when |
|---|---|
| `NonEmpty` | at least one element (or entry) |
| `MinLength(n)` | count ≥ n |
| `MaxLength(n)` | count ≤ n |
| `Length(n)` | count = n |

A `List` and a `Set` count elements and a `Map` counts entries. A bound is written on a named type
or on a record field, and the two forms are checked alike:

```bynk
type Line = { sku: String, qty: Int }

type Lines = List[Line] where MaxLength(100)
type Tags = Set[String] where NonEmpty && MaxLength(10)

type Order = {
	lines: Lines,
	attrs: Map[String, String] where Length(2),
}
```

A `type` declared over a collection must carry a predicate
([`bynk.types.collection_type_needs_refinement`](/reference/diagnostics/bynk.types.collection_type_needs_refinement/));
to use a collection as it is, write `List[Line]` where it is used. A bound is a literal, or a constant under
the rule above. A named collection type is not generic, and a bound through an `Option`
(`Option[List[Line]] where MaxLength(3)`) is not a base the predicate can apply to
(`bynk.types.field_refinement_not_base`).

A named collection is built with `.of`, which returns a `Result[Lines, ValidationError]`, and a value is
narrowed with `is`, as for a refined scalar. There is no list literal for it: `[a, b]` is a `List[Line]`,
and `Lines.of([a, b])` is a `Lines`. A `Lines` reads through the `List` methods, and a read that
leaves it (`lines.append(l)`) is a `List[Line]`, since the result may no longer be inside the bound. A
`Lines` is accepted wherever a `List[Line]` is, and a `List[Line]` becomes a `Lines` only through `.of`
or `is`.

A record literal checks a bounded collection field as it builds the record, as it does a scalar field, and a
bound on an `event` field is checked when the event is emitted. A violation faults the handler with the
decode's `RefinementViolation`.

At the boundary the count is checked **before** any element is decoded, so an oversized payload costs a
length read, not a decode of every element, and an oversized payload with an invalid element reports the
count. A request over its bound is refused with a `400 RefinementViolation` at the collection's own path (`field` is the type's name for a named collection, such as `Lines`, and the field's own name for an inline bound):

```json
{
  "kind": "RefinementViolation",
  "path": "$.lines",
  "violation": {
    "field": "Lines",
    "message": "must have at most 100 elements",
    "rule": { "kind": "MaxLength", "limit": 100 }
  }
}
```

The rule is the one a `String` bound reports, and the rejected value is never echoed. `Json.decode`, `.of`
and a typed client's decode of a response apply the same rule. A `Map` with a `String` key that is read from a
JSON object counts its keys after the text has been parsed, so a key repeated in the text counts once.

The bound is part of the contract. JSON Schema, OpenAPI and the structured-output schema a model is held to
write it as `minItems` and `maxItems` (`uniqueItems` as well for a `Set`, and `minProperties` and
`maxProperties` for a `Map` sent as a JSON object), `bynk/wireContract` reports the predicates, and a
bound added to a request is a breaking change where one added to a response is not. A bound on a stored
field is part of an agent's stored-state schema, so adding, tightening, loosening or removing it warns
`bynk.agent.refinement_changed` and bumps the schema version, as it does for a `String`. A value `for all` draws
stays inside the bound. An `event` whose collection field has an upper bound
(`MaxLength` or `Length`) does not draw `bynk.event.unbounded_payload`; a lower bound alone says nothing about
how large it can grow.

### Bytes

A `Bytes` takes the same four length predicates, counting **octets**:

```bynk
type Avatar = Bytes where MaxLength(1048576)
type Digest = Bytes where Length(32)

type Upload = { name: String, body: Bytes where NonEmpty && MaxLength(65536) }
```

`Avatar.of(b)` checks `b.length()`, `is` narrows by it, and `Json.decode` and the HTTP boundary
check it too. On the wire a `Bytes` is a standard padded base64 string, and `n` octets are exactly
`4 * ceil(n / 3)` characters, so the octet count of a valid string follows from its length and its
trailing `=` count with no decoding: `3 * (length / 4) - padding`. The decoder reads that count first,
so an oversized upload is refused with the same `400 RefinementViolation` as a collection (the rule
`MaxLength` with its `limit`, the message `must have at most 1048576 octets`, the value never echoed)
without decoding a single octet. A string the decoder would refuse, such as one whose length is no
multiple of four, one with a character outside the standard alphabet (the URL-safe `-` and `_`
included) or one with misplaced padding, has no octet count, so no bound is broken: it is refused as
the invalid base64 it is (`StructuralMismatch`), however long it is.

The contract states the octet bound, and derives the string limit it implies. A published schema
writes `x-bynk-refinements: ["MaxLength(1048576)"]` beside `contentEncoding: base64`, and
`maxLength` of `4 * ceil(1048576 / 3)` (`minLength` likewise for a lower bound). The derived keyword is
necessary, not sufficient: `MaxLength(4)` derives `maxLength: 8`, but eight characters can encode six
octets, so a validator that reads only the keyword admits what the check refuses, and the schema's
`description` says so. `x-bynk-refinements` is the source of truth: the octet bound is the exact one, and
is what the compatibility check compares:
a bound added to a request is a breaking change and one added to a response is not.

An `event` carrying a `Bytes` is warned of (`bynk.event.unbounded_payload`) unless it is bounded above
(`MaxLength` or `Length`) by a size that fits one queue message once base64-encoded, 95,250 octets or fewer
(`Bytes where MaxLength(1048576)` is a bound, but one that cannot be sent, and warns that it is too large);
`Bytes where MinLength(1)` still warns. A `Bytes` has no literal form, so a
default for one is refused, and a `Val` of a bounded `Bytes` draws within its bound. Any other
predicate on a `Bytes`, `Matches` or `Positive` for instance, is `bynk.types.predicate_base_mismatch`.

## `.of` — checked construction

```bynk,fragment
Age.of(value)   // Result[Age, ValidationError]
```

`.of` returns a `Result` whenever the type has predicates. A named type with no
predicate (`type Id = Int`) has nothing to check, so `Id.of(n)` returns `Id`
directly; add a `where` clause later and every call site that can now fail
becomes a type error until it handles the failure. Use `.of` for values not
known at compile time (input, variables). See
[Define a refined type and validate untrusted input](/book/guides/type-system/define-and-validate/).

> **Tip.** In VS Code, hover a refined type and follow **Try values…** to see
> example values and check your own against the predicate, with the failing
> clause named. See [editor support](/reference/tooling/editor-and-tooling/editor-support/).

## Literal admission

A literal written where a refined type is expected is checked **at compile time**
and admitted directly (lowering to an inline brand cast), with no `Result`.
Admission applies in these positions:

- return position (block tail);
- a `let` with a type annotation;
- an `Ok`/`Some`/`Err` payload;
- a refined-typed call argument.

A literal that violates the predicate is a compile error
([`bynk.refine.literal_violates`](/reference/diagnostics/bynk.refine.literal_violates/)).
**Opaque types are excluded** from admission. Admitted literals are compile-time
literals only — integers, strings, booleans, and `()` — not arithmetic
expressions or identifiers.

See [The refined-literal admission model](/book/concepts/type-system/refined-literal-admission/)
for the rationale.

## Across a context boundary

A value crossing a context boundary (a `consumes` call argument, or a service's
return value) is compared structurally, and a refinement on the sending side is
admitted where the receiving side expects a weaker one: `String where
MaxLength(4)` is accepted where `MaxLength(8)` is expected, `Positive` where
`NonNegative` is, and an `InRange(1, 5)` where `InRange(0, 10)` is. The reverse
is `bynk.boundary.structural_mismatch`. Order and spelling do not matter
(`NonEmpty` is `MinLength(1)`), and the numeric and length predicates are decided
by interval containment; `Decimal` bounds compare by value. `Matches` is only
equal to an identical pattern.

This is a boundary rule. Inside a context, `type Short = String where
MaxLength(4)` is still not assignable to `type Long = String where MaxLength(8)`:
named types stay distinct.

## Narrowing with `is`

A runtime value can be narrowed to a refined type with `is`. `value is Refined`
runs the type's predicates at runtime and yields a `Bool`; where that truth gates
the branch (an `if` body, the right of `&&`), the value is narrowed to the refined
type — so it can be passed where the refined type is expected, without going
through `.of`:

```bynk
commons demo

type Quantity = Int where InRange(1, 100)

fn double(q: Quantity) -> Int {
  2
}

fn classify(n: Int) -> Int {
  if n is Quantity {
    double(n)        // n : Quantity here
  } else {
    0
  }
}
```

- The value must be an **identifier** to be narrowed (a `let` binding or a
  parameter); `f(x) is Quantity` is a valid check but narrows nothing.
- The refined type's base must match the value's
  ([`bynk.types.is_base_mismatch`](/reference/diagnostics/bynk.types.is_base_mismatch/)).
- This is the flow-sensitive counterpart to `.of`: `.of(v)` returns a `Result`
  for the untrusted case; `is` narrows in a guard. Refinements are **not**
  preserved through arithmetic (`a + b` of two refined `Int`s is a plain `Int`)
  or through an inherited base method (see below): a read that leaves the refined
  type yields the base type.

See [Narrow and bind with `is`](/book/guides/type-system/narrow-with-is/).

## Inherited base methods

A refined type inherits its base type's **read-only kernel methods**. Calling one
on a refined value type-checks exactly as it does on the base, and the result is
the **base type** — never the refined type:

```bynk
commons demo

type Name = String where NonEmpty

fn shout(n: Name) -> String {
	n.toUpper()
}  // n.toUpper() : String

fn size(n: Name) -> Int {
	n.length()
}  // n.length()  : Int

fn tag(n: Name) -> String {
	"user:".concat(n)
}  // a refined arg widens too
```

This is the same rule refinement already follows for arithmetic, comparison, and
ordering keys: a refined value widens to its base wherever it is *read*, so no new
mental model is needed. The inherited set is each base's entire kernel — the
String, numeric (`Int`, `Float`, `Decimal`), `Duration`, `Instant`, and `Bytes` kernels defined in the
[static semantics](/reference/spec/static-semantics/). `Bool` has no kernel, so a
`Bool`-based refinement inherits nothing.

Two boundaries:

- **Declared methods win.** If the refined type declares an instance method, it
  takes precedence; the inherited kernel is consulted only when the type declares
  no method of that name.
- **Opaque types do not inherit.** An `opaque` type deliberately does not widen to
  its base, so a kernel call on it stays `bynk.types.method_not_found`. Reach its
  base through the type's own methods (or `.raw`, inside the defining commons).
