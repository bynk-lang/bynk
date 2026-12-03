# Collection length refinements — `MaxLength`, `MinLength`, `Length` and `NonEmpty` on `List`, `Map`, `Set` and `Bytes`

- **Status:** Settled (2 December 2026). The maintainer ruled that the length
  refinements on collections are resolved for v1, and ruled all seven open
  questions on 2 December 2026, each as recommended (§14). Slice 0 (the ADRs)
  is next. Spine issue: #3806, which carries the live slice status.
- **Realises:** the refined-type surface
  (`site/src/content/docs/reference/refined-types.md`) for the four bases that
  have a length and no way to bound it: `List`, `Map`, `Set` and `Bytes`. It
  extends the length predicates string refinements already use, and reports
  the bound where the wire contract and the OpenAPI document already report a
  string's.
- **Posture:** Feature track per
  [ADR 0076](../decisions/0076-feature-track-posture.md), run per
  [ADR 0167](../decisions/0167-feature-tracks-run-github-native.md). It
  qualifies on two axes (§1.2): it spans several increments, and it changes the
  wire contract at the boundary.
- **Governing records:**
  [ADR 0144](../decisions/0144-one-predicate-surface.md) (one predicate
  grammar, which this track reuses rather than extending),
  [ADR 0714](../decisions/0714-boundary-refinement-entailment.md) (a stronger
  refinement is accepted where a weaker one is expected, by interval
  containment),
  [ADR 0182](../decisions/0182-refined-no-user-unsafe.md) (`.of` is the only
  runtime constructor),
  [ADR 0168](../decisions/0168-refined-types-inherit-base-kernel-methods.md)
  (refined types inherit the base's read-only kernel). Two ADRs landed up front
  (§12): `collection-length-predicates` and `collection-bounds-on-the-wire`.

## 1. The theme

### 1.1 What this track settles

At v0.884.8 a `List`, `Map`, `Set` or `Bytes` cannot be bounded. A boundary type
cannot say "at most 100 lines", and nothing rejects an oversized request at the
boundary the way a `400 RefinementViolation` rejects a long `String`. Tools
cannot tell a deliberately small collection from an unbounded one: the
`bynk.event.unbounded_payload` warning (§2.6) tells an author to bound a
collection with `MaxLength(n)` and gives them no way to write it.

This track settles six things:

1. **The surface.** Which bases take which predicates, and where a `where`
   clause may be written (§3, §4).
2. **The counts.** What "length" means for each base (§5).
3. **The checks.** Where a bound is enforced, in what order, and what a
   violation looks like (§6, §7).
4. **The contract.** How the bound is reported in `bynk/wireContract`,
   `bynk/refinedTypeModel`, the OpenAPI document, the JSON Schema and the AI
   schema, and how a change of bound is classified (§8).
5. **The compatibility.** Whether a project whose boundary lists are unbounded
   today is affected, and whether a default limit is a breaking change (§9).
6. **The slices** that deliver it (§11).

### 1.2 Why a track (the ADR 0076 trigger)

- **It spans several increments.** The checker, the codecs, the contract
  surfaces, `Bytes`, and the editor each ship separately (§11).
- **Its surface was not settled.** The issue names three decisions; the code
  raises more (§4, §6, §9), among them how a collection type is declared at all.
- **It changes a wire contract.** A bound on a request list rejects input the
  server accepted before; a bound on a response narrows what clients receive.
  Both are classified by the existing compatibility rules (§8.3).

It is not a security boundary in the sense of `api-keys.md`. It is a
validation surface, and §10 says what it does and does not defend against.

## 2. What's true today

Every claim below was read from the code at `origin/main` (v0.884.8).

### 2.1 The length predicates are `String`-only

`pred_applies_to` (`bynk-check/src/checker/refinements.rs`) lists
`MinLength`, `MaxLength`, `Length` and `NonEmpty` against `BaseType::String`
and nothing else. `predicate_base_help` says so in prose ("this predicate
applies to `String` only"). The issue's summary says the predicates apply to
`String` "(and `Bytes`)". They do not: `Bytes where MaxLength(n)` is
`bynk.types.predicate_base_mismatch` today, and `BaseType::Bytes` takes no
predicate at all (the consistency check lists it with `Instant` as a base that
"takes none").

### 2.2 A refinement's base is a primitive

`TypeBody::Refined { base: BaseType, base_span, refinement }`
(`bynk-syntax/src/ast.rs`) holds a `BaseType`, the closed set `Int`, `String`,
`Bool`, `Float`, `Duration`, `Instant`, `Bytes` and `Decimal`. The parser
reads a refined type's right-hand side with `parse_base_type`, so
`type Lines = List[Line] where MaxLength(3)` is
`bynk.parse.expected_base_type` at `List`, before the checker runs. There is no
collection-based `type` declaration at all, refined or not: `type Lines =
List[Line]` fails the same way.

`TypeBody::Refined` is matched at 122 sites across the workspace (the checker,
the resolver, the symbol tables, the wire model, the property generators, the
IDE and the emitter), so how it is widened (§4.2) is a real cost decision.

### 2.3 An inline field refinement needs a base

A record field is `name: type-ref (where refinement)?`, and the parser accepts a
`where` on any field. The checker then asks `field_base_type` for the field's
base, which is a `TypeRef::Base`, or a `TypeRef::Named` that resolves to a
`TypeBody::Refined`. A `List`, `Map`, `Set` or `Option` field gets none, and the
field is `bynk.types.field_refinement_not_base`, whose explanation says to
"declare a refined type and use its name". For a collection there is no such
type to declare (§2.2).

### 2.4 Collections are encoded by instantiation, not by declaration

The wire reference (`bynk-check/src/wire_format/reference.rs`) fixes:

| Type | Wire form |
|---|---|
| `List[T]` | an array |
| `Set[T]` | an array, insertion-ordered; a duplicate element is refused |
| `Map[K, V]` | an array of `[key, value]` pairs, insertion-ordered; a duplicate key is `DuplicateKey`. A `String`-keyed map is also read from a JSON object, and a plain-JSON route writes it that way |
| `Bytes` | standard padded base64 (`__bynkBytesToBase64`) |

The generated codecs are keyed by instantiation: `__deserialise_List_<elem>`,
`__deserialise_Set_<elem>` and the `Map` pair
(`bynk-emit/src/emitter/serialisation/generics.rs`). Each guards that the value
is an array, loops over its elements and decodes each. Nothing in that path
knows about a declaration, so a bound has nowhere to attach: it must be added
to the codec of a *named* refined collection (§6) or to the record codec that
holds the field (§6.2).

`Bytes` has a dedicated named codec (`emit_bytes_named_codec`) whose comment
records "there are no `Bytes` refinement predicates, so there is no `.of`
re-validation to thread". The `Base64Decode` revalidation mode already exists
and takes a dedicated path before the owned or consumed split.

### 2.5 How a string length violation reaches the client

A refined `String` field is checked by `emit_inline_pred_check`, which builds
the condition and the message from one shared mapping
(`pred_condition_and_message`, `bynk-ts/src/predicate.rs`), so the owner side
and the boundary side cannot disagree. A failure is a `400` whose body is
`{"kind": "RefinementViolation", "path": …, "violation": {"field", "message",
"rule": {"kind": "MaxLength", "limit": n}}}`. The in-memory
`ValidationError` also holds the offending `value`, which the `400` body never
carries (#4278). `ValidationRule` already has `NonEmpty`, `MinLength`,
`MaxLength` and `Length` variants (#3952), and nothing in them is
string-specific.

String lengths count code points everywhere (#3949), and a bound may be a
constant under ADR 0826's rule (#3951); both are closed.

### 2.6 The consumers that already expect a bound

- **`bynk.event.unbounded_payload`** (`bynk-check/src/event_payload_size.rs`)
  warns on an event whose payload reaches a `Bytes`, or a `List`, `Map` or `Set`
  of a non-scalar type. Its function `unbounded` says "a refinement on
  the collection (`MaxLength(n)`) bounds it", but it returns no warning for
  *any* refinement (`refinement.is_some()`), and its doc comment says "any
  refinement counts as a bound". Its note tells the author to bound the
  collection with `MaxLength(n)`. Both are unreachable today (§2.3), so the
  branch has never been exercised, and it is not correct as written: once a
  collection can be refined, `where NonEmpty` or `where MinLength(1)` would
  silence a warning about a collection that nothing bounds from above (§11,
  slice 3). A `Bytes` "takes no length refinement, so it always warns".
- **The body cap.** Every body-taking route has a 1 MiB cap by default (#3921),
  raised or lowered by `@limit(maxBody:)` or a service's `limits { maxBody }`.
  A list is therefore bounded in bytes on every HTTP route, and unbounded in
  count.
- **The entailment domain.** `bynk-check/src/entailment.rs` already has a
  `Domain::Length(Interval<i128>)` and decides containment by interval, so
  `MaxLength(4)` entails `MaxLength(8)` and `NonEmpty` is `MinLength(1)`. The
  domain is keyed by predicate, not by base.
- **The contract compatibility rules.** `contract_compat.rs` classifies a
  narrowed request refinement as breaking, and a narrowed response refinement as
  compatible, by that same domain.
- **Stored state.** A narrowed predicate on an agent's stored field draws
  `bynk.agent.refinement_changed` and bumps the state schema version
  (`schema_registry.rs`), read position by position inside a record.

### 2.7 What the wire contract reports

`bynk/wireContract` carries a refined scalar's predicates as strings
(`MaxLength(20)`, from `PredKind`), and the JSON Schema and OpenAPI writers map
them to `minLength`, `maxLength` and the rest (`json_schema.rs`,
`bynk/src/openapi.rs`). A `List` is `{"type": "array", "items": …}`, a `Set`
adds `"uniqueItems": true`, a `Map` is an array of two-item arrays (or, on a
plain route, an object with `additionalProperties`), and a `Bytes` is
`{"type": "string", "contentEncoding": "base64"}`. None carries a bound.

## 3. Goals and non-goals

**Goals.**

- A boundary type can bound the count of a `List`, `Map`, `Set`, and the octets
  of a `Bytes`, and a request over the bound is a `400 RefinementViolation`.
- The same bound is checked by `.of`, by `Json.decode`, by `is`, and at every
  boundary a generated codec crosses (an HTTP body, a context call, an event,
  a queue message, an agent's stored state).
- The bound is visible to tools: the wire contract, the OpenAPI document, the
  JSON Schema, the AI schema, hover, and the `unbounded_payload` warning.
- A project that adds no bound sees no change at all.

**Non-goals.**

- A new predicate grammar, or element predicates (`All(…)`). The issue's
  DECISION B stands: an element keeps its own type's refinement (§5.4).
- A default limit on boundary collections (§9.3).
- A size bound in bytes for a collection (`MaxBytes`). The body cap and the
  event warning already bound size; a count is what a type can state.
- Aliases. `type Lines = List[Line]` with no predicate is not added (§4.3).
- Changes to production code generation beyond the checks. Dev and production
  emit the same codecs.

## 4. The surface

### 4.1 Predicates and bases

**[DECISION D1] Reuse the length predicates (Recommended).** `NonEmpty`,
`MinLength(n)`, `MaxLength(n)` and `Length(n)` apply to `List[T]`, `Map[K, V]`,
`Set[T]` and `Bytes`, with the meanings in §5. This is the issue's DECISION A
and ADR 0144's one-predicate-surface rule: no new vocabulary.

Options:

| Option | Cost |
|---|---|
| **Reuse the four (recommended).** | `ValidationRule`, `x-bynk-refinements`, the entailment domain, the `Length` property generators, the explain entries and the editor's completion table are all keyed by these names and keep working. A reader learns nothing new. |
| New names (`MaxItems`, `MaxSize`, `MaxOctets`). | Reads better at a collection, and doubles `ValidationRule`, the contract strings, the entailment domain and the docs. `NonEmpty` would be spelled twice. Rejected. |
| Reuse and alias (`MaxItems` as a synonym). | Two spellings of one predicate, which the formatter must then normalise. Rejected by ADR 0144's spirit. |

The predicate-base table gains four rows. `Matches`, `IsoDate` and `Cron` stay
`String`-only, and the numeric predicates stay numeric, so
`List[Int] where Positive` remains `bynk.types.predicate_base_mismatch` and
`predicate_base_help` gains a sentence for each family.

### 4.2 Where a collection refinement is written

Two places, as for a scalar:

```bynk
type Lines = List[Line] where MaxLength(100)

type Order = {
	id: String,
	lines: List[Line] where MinLength(1) && MaxLength(100),
	tags: Set[String] where MaxLength(10),
	attrs: Map[String, String] where MaxLength(20),
	receipt: Bytes where MaxLength(1_048_576),
}
```

Not allowed, as for a scalar: a `where` on a parameter, a return type or a
`let` annotation (a refinement belongs to a type declaration or a record
field), and a `where` through an `Option` (`Option[List[T]] where …` stays
`bynk.types.field_refinement_not_base`; write `Option[Lines]`).

**[DECISION D2] How the AST carries a collection base (Recommended: a new
`TypeBody` variant).**

| Option | Cost |
|---|---|
| **A new variant, `TypeBody::RefinedCollection { shape: TypeRef, refinement }` (recommended).** | `Refined` keeps meaning "refined scalar" at all 122 sites, so nothing that reasons about a scalar base is touched. The risk is the other way: a `match` on `TypeBody` with a `_ =>` arm silently ignores the new variant. The first slice therefore audits every wildcard match on `TypeBody` and lists each as handled or not applicable. |
| Widen `Refined.base` to `RefinedBase::{Scalar(BaseType), Collection(TypeRef)}`. | Every one of the 122 sites changes, and the many that read `base` as a `BaseType` (the wire model, the generators, the ordering and key rules) gain a branch they have no use for. Larger blast radius for the same result. |
| Make `BaseType` carry the collection kinds. | `BaseType` is `Copy` and closed, and `is_ordered_numeric`, the key rules and the generators match it exhaustively. A `List[T]` is not a `Copy` leaf. Rejected. |

The record-field path needs no new variant: `field_base_type` gains a second
result, "a collection" (the field's own `TypeRef::List`, `Map` or `Set`, or a
`Named` that resolves to the new variant), and `check_refinement` takes the
collection as the base.

### 4.3 Is a collection type without a predicate allowed?

**[DECISION D3] Require a predicate (Recommended).** `type Lines =
List[Line]` stays an error, with a dedicated diagnostic
(`bynk.types.collection_type_needs_refinement`) that says to add a predicate or
to use `List[Line]` directly.

A scalar `type Id = Int` is a named, branded type with a total `.of`. A named
collection with no predicate would be the first nominal `List`, and would force
the questions of whether it inherits the kernel, how it compares with
`List[Line]`, and what a literal means. None of that is the issue's subject,
and each is additive later. Ruled as recommended (Q5, §14).

### 4.4 The in-memory value

A refined collection is branded as a refined scalar is, and constructed only
by `.of` (ADR 0182), so `Lines.of(xs)` is `Result[Lines, ValidationError]`.
It inherits the base's read-only kernel (ADR 0168), and a read that leaves the
refined type yields the base type: `lines.append(l)` is a `List[Line]`, not
a `Lines`. This is the rule arithmetic on a refined `Int` already follows, and
it is what keeps the bound honest, since `append` could break it.

**[DECISION D4] No literal admission in v1 (Recommended).** Literal admission
admits integer, string, boolean and unit literals. A list literal `[a, b]`
where a `Lines` is expected is not admitted; the author writes `Lines.of([a,
b])`. A literal whose count is known at compile time could be admitted later,
additively. Ruled as recommended (Q6, §14).

`xs is Lines` runs the count check (`emitter/lower/is.rs`) and narrows `xs`
in the guarded branch, as `n is Quantity` does for an `Int`.

## 5. The counts

### 5.1 What each predicate counts

| Base | `Length` counts | Notes |
|---|---|---|
| `List[T]` | elements | |
| `Set[T]` | elements | A wire duplicate is already refused, so the array's length is the set's size. |
| `Map[K, V]` | entries | An entries array's length is the map's size, since a duplicate key is refused. A plain-JSON object counts its keys after `JSON.parse`, which has already collapsed a repeated key (§6.4). |
| `Bytes` | octets | Not the base64 length (§5.3). |

`NonEmpty` is `MinLength(1)` for all four, as for a string.

### 5.2 Consistency rules

The checks that string refinements already have extend unchanged: a negative
argument is `bynk.types.negative_length`, and predicates that admit no value
(`MinLength(5) && MaxLength(3)`, `Length(2) && MinLength(3)`) are
`bynk.types.empty_refinement`. A bound may be a constant (#3951). These run
through the same `Domain::Length` interval, so one implementation covers both
families.

### 5.3 `Bytes` counts octets, and the wire bound is derived

Standard padded base64 writes `n` octets as exactly `4 * ceil(n / 3)`
characters, and the decoder already requires `length % 4 == 0` and `={0,2}`
padding. The octet count of a valid string therefore follows from its length
and its trailing `=` count, with no decoding: `3 * (len / 4) - padding`. The
contract states the octet bound in its own terms (§8). The base64
`maxLength` it implies is derived, not authored, and it is a *necessary*
condition only, not a sufficient one: `n` octets need at most `4 * ceil(n / 3)`
characters, but that many characters can carry up to `3 * ceil(n / 3)` octets,
so `MaxLength(4)` gives 8 characters, which can encode 6 octets. The `minLength`
direction is loose the same way (4 characters carry 1 to 3 octets). This is the
amendment's point that the two numbers differ.

### 5.4 Elements keep their own refinements

`List[Email] where MaxLength(10)` bounds the count; each element is still an
`Email`, checked by its own codec. This is the issue's DECISION B. A nested
bound is written through a named type:

```bynk
type Row = List[Int] where MaxLength(10)
type Grid = List[Row] where MaxLength(10)
```

An element's violation reports the element's path (`lines[3].qty`); the
collection's own violation reports the collection's path (`lines`).

## 6. Checking

### 6.1 Order: the count is checked before any element is decoded

A decoder that loops first and counts after would decode a million elements to
refuse the million-and-first. Both `emit_inline_pred_check` and the string
rules already put the cheap check first (a string's length predicates are
"always checked before `Matches`"). The collection codec does the same:

1. the array-shape guard (a non-array is `StructuralMismatch`);
2. the count predicates, against `json.length`;
3. the element loop.

This is not a memory defence (§10): the body is already read under its cap, and
`JSON.parse` has built the array. It spares the element decoders, which can be
costly (a refined element runs its own `.of`, a `Matches` runs a regex).

For `Bytes` the check runs on the string before it is decoded (§5.3), so an
oversized upload is refused without allocating its octets.

### 6.2 Where each check lives

| Position | Check |
|---|---|
| `.of` on a named refined collection | the count predicates over the in-memory list, via `emit_refined_checks` |
| The codec of a named refined collection | the codec the owner already emits per refined type: the shape guard, the count predicates, then a call to the instantiation's element loop (`__deserialise_List_<elem>`), which repeats the cheap shape guard. The instantiation codecs are shared across every use of that element type and stay unchanged. |
| An inline field refinement | `emit_inline_pred_check` before the field's own codec is called, in the record's deserialiser |
| `Json.decode`, an event, a queue message, an agent's stored value, a context call | the same generated codec; nothing separate |
| `is` | the count check in `emitter/lower/is.rs` |
| The generated TypeScript client | the types are unchanged; the client's decoder for a response reuses the codec |

A consumed transparent type re-checks inline (`Revalidation::Inline`) and a
consumed opaque type is structural only (`StructuralOnly`), exactly as for a
scalar. There is no opaque collection in this track (§4.3).

### 6.3 The error shape

A violation is a `400` with the existing body:

```json
{
  "kind": "RefinementViolation",
  "path": "lines",
  "violation": {
    "field": "lines",
    "message": "lines must have at most 100 elements",
    "rule": { "kind": "MaxLength", "limit": 100 }
  }
}
```

The `rule` is the existing `ValidationRule`, so a client already handling
`MaxLength` for a string handles it for a list. The message (for example the one above) is generated from
the rule and names the unit (elements, entries, octets); the rule carries no
unit, since the field's type already gives it. The offending value is never
echoed: for a collection it would be the whole oversized payload, and #4278
already keeps it out of every `400`.

### 6.4 The plain-JSON object form of a `Map`

A `String`-keyed map read from a JSON object has its keys deduplicated by
`JSON.parse`, so the count the check sees is the number of distinct keys. A
payload with a million repeated keys decodes as one. This is the rule the wire
reference already states ("a key repeated in the text keeps its last value"),
and it needs no new wording beyond saying the bound counts the decoded entries.

### 6.5 Stored state

A bound on a stored field is checked wherever a refinement on a stored field is checked today. A bound added
to existing stored state is a narrowed predicate, and the existing
`bynk.agent.refinement_changed` warning and schema version bump apply (§9.4).
Whether a stored value that exceeds a newly added bound is refused on read is
the same question for strings, and this track does not change the answer: it
extends the machinery's comparison to the new predicates (§11, slice 4).

## 7. Subtyping across a context boundary

**[DECISION D5] Subtyping as for strings (Recommended).** This is the issue's
DECISION C. A `List[T] where MaxLength(4)` is accepted where a `MaxLength(8)`
is expected on a `consumes` argument or a service return, and `NonEmpty` is
`MinLength(1)`, by interval containment on the existing `Domain::Length`. The
reverse is `bynk.boundary.structural_mismatch`. The element type must match
structurally as it does today.

Inside a context, two named types stay distinct:
`type Short = List[T] where MaxLength(4)` is not assignable to
`type Long = List[T] where MaxLength(8)`, as the reference already says for
strings.

A bare `List[T]` against a bounded `List[T]`: a bounded value is accepted where
an unbounded one is expected (the weaker), and an unbounded value is refused
where a bounded one is expected. This is the string rule, since an unrefined
`String` is the whole interval.

## 8. The contract

### 8.1 `bynk/wireContract` and `bynk/refinedTypeModel`

The wire model's collection instantiations (`List`, `Set`, `Map`) gain an
optional predicate list, and a `Bytes` ref gains the same. The strings are the
existing form, `MaxLength(100)`, from the one `PredKind` rendering in
`bynk-lsp/src/wire_contract_request.rs`. An unbounded collection serialises
exactly as before (§9.2).

`bynk/refinedTypeModel` (`bynk-lsp/src/refined_request.rs`) powers the
extension's "Try values…" panel for a refined type. For a collection it is out
of scope for v1: the model reports the predicates and says examples are not
offered, as it does for any base it cannot enumerate. Ruled as recommended (Q7, §14).

### 8.2 OpenAPI, JSON Schema and the AI schema

| Source | Written |
|---|---|
| `List[T]` | `minItems`, `maxItems` |
| `Set[T]` | `minItems`, `maxItems`, beside `uniqueItems` |
| `Map[K, V]`, entries form | `minItems`, `maxItems` on the outer array (the inner two-item array is unchanged) |
| `Map[String, V]`, plain-route object form | `minProperties`, `maxProperties` |
| `Bytes` | `x-bynk-refinements: ["MaxLength(n)"]` carrying the octet bound, and the derived base64 `maxLength` of `4 * ceil(n / 3)` (a `minLength` likewise), beside the existing `contentEncoding: base64` |

`x-bynk-refinements` is the extension key a scalar already uses for what JSON
Schema cannot say, so the octet bound is stated once in the contract's own
terms. The derived `maxLength` and `minLength` are necessary conditions only
(§5.3): a validator that ignores the extension rejects what is plainly too long
or too short, and still admits up to two octets past a `MaxLength` that is not a
multiple of three. The octet bound is enforced by the check, not by the
derived keyword, and the schema's `description` says so. The AI schema (`ai_schema.rs`) carries `maxItems`
and `minItems` for the structured-output schema a model is held to, on the
same keywords.

The OpenAPI prose tables in `bynk/src/openapi.rs` and the reference page gain
the rows.

### 8.3 Classification of a changed bound

`contract_compat.rs` already classifies by `Domain::Length`: narrowing a
request bound is breaking, widening it is compatible, and a response is the
reverse. Adding a bound to a collection that had none is a narrowing in the
request direction, so it is reported as breaking, which is right: an existing
client may send more. No new rule is written; the domain is extended to the
new bases, and the existing tests for string bounds are the model for the
collection ones.

## 9. Compatibility

### 9.1 Syntax and semantics

Both new places are errors today (§2.2, §2.3), so no program that compiles
today changes meaning. No keyword is added.

### 9.2 Contracts and hashes

A project that adds no bound produces the same wire contract, the same OpenAPI
document and the same contract hashes. This is an acceptance criterion of the
contract slice: the hash of every program in the existing fixtures is
byte-identical after the change. The new optional field is omitted when empty,
as `x-bynk-refinements` already is on an unrefined scalar.

### 9.3 Is a default limit a breaking change?

**[DECISION D6] No default limit (Recommended).** A boundary collection stays
unbounded until its author bounds it.

| Option | Consequence |
|---|---|
| **No default (recommended).** | Nothing changes for any project. The existing 1 MiB body cap (#3921) already bounds every route's list in bytes, and `unbounded_payload` already covers events. |
| A default element cap on every boundary list (say 1,000). | **Breaking.** A project whose boundary lists are unbounded today and legitimately hold more starts answering `400`. The number is arbitrary, a type's honest limit is domain knowledge, and a default hides the fact that a list is unbounded rather than surfacing it. It would need a way to opt out, which is the unbounded spelling this track is adding in reverse. Rejected. |
| A warning on an unbounded request-body collection (`bynk.boundary.unbounded_collection`). | Not breaking (a warning), and it teaches authors to bound lists. It is noisy on day one (almost every list field fires), and the only silence is a bound, which this track now provides. Ruled out of this track (Q4, §14); it can be proposed separately. |

So the compatibility answer is: a project with unbounded boundary lists is not
affected, a default limit would be a breaking change and is not proposed, and
the one pre-existing consumer that already expects a bound
(`unbounded_payload`) becomes satisfiable.

### 9.4 Stored state

A bound added to an agent's stored collection field is a narrowed predicate:
the existing `bynk.agent.refinement_changed` warning fires, and the state
schema version is bumped, read position by position inside a record. The slice
that adds the bound extends that comparison to the new predicates and adds a
test beside `a_refinement_inside_a_record_is_read_position_by_position`.

### 9.5 Skew

An older client against a newer server that has added a bound sees a `400` only
for a payload over it. A newer client against an older server is unaffected.
The generated TypeScript client's types do not change, and the extension's
platform-limit hints can read the bound from `bynk/wireContract` to stop
treating a bounded collection as unbounded (vscode-bynk #225).

### 9.6 Version

The change is additive language surface. Each slice carries one pending file
whose level the slice's PR sets; no version is edited by hand.

## 10. Threat model

A bound is a validation, not a resource defence, and the doc is explicit about
which it is.

- **What it stops.** An oversized collection reaching a handler, an agent's
  state, a D1 or KV write, or a queue message (§2.6). A handler can state "at
  most 100 lines" and rely on it, as it relies on a `String`'s length.
- **What it does not stop.** Memory exhaustion by a large body. The body is read
  under `maxBody` before any predicate runs, and `JSON.parse` has built the
  array by the time the count is checked. The cap is the defence, and the
  count check is ordered first only to spare element decoding (§6.1).
- **Amplification.** A refined element is decoded, and may run a regex, once per
  element. The count bound caps that product, which is a real, if modest,
  reduction in per-request CPU for a list of refined strings.
- **Information.** A violation never echoes the value (§6.3), and the contract
  publishes the limit, which is not a secret.
- **A bypass.** The only route to a refined collection is `.of` or a generated
  codec (ADR 0182), and there is no `.unsafe`. A kernel method on a refined
  collection yields the base type, so a bound cannot be broken by appending.

## 11. Slices

Each slice is an ordinary increment proposal, opened as a sub-issue of #3806
and citing this doc. Acceptance criteria are what the slice's PR must show.

### Slice 0 — the ADRs

Done (#4854). Two ADRs, landed before any code (§12): `collection-length-predicates` (§4, §5,
§9.3) and `collection-bounds-on-the-wire` (§6, §8). The stamp numbers an ADR when it merges, so this
doc names them by slug until the numbers are on `main`.

### Slice 1 — the surface and the gate

The slice splits the track's first plan (agreed with the coordinator while building it): the
**surface** and the **gate** are slice 1, and the type-level semantics that need the emitter move to
the start of slice 2.

- `TypeBody::RefinedCollection` (D2), the parser (`type Lines = List[Line] where …`, read with the
  ordinary type parser, so a nested element parses as it does anywhere), the formatter, and the
  checker's rules for a `List`, `Map` or `Set`: only the four length predicates apply
  (`bynk.types.predicate_base_mismatch` otherwise), a negative argument and an empty range are
  refused through the same interval the string rules use, a bound may be a constant (#3951), a
  refinement on a collection takes no annotation, a collection type cannot be generic, and its
  element types must resolve.
- `field_base_type`'s sibling for a collection field, so `lines: List[Line] where MaxLength(3)` and
  `lines: Lines where MinLength(1)` check. A `where` through an `Option` stays
  `bynk.types.field_refinement_not_base`, and `Bytes` stays `bynk.types.predicate_base_mismatch`
  until slice 5.
- `bynk.types.collection_type_needs_refinement` (D3) and the explain entries for it and for the gate.
- `bynk.event.unbounded_payload` requires an upper bound (§12, ADR `collection-bounds-on-the-wire`
  item 5), done here because the named-collection arm needed it; slice 3 has nothing left for it.
- The audit of every `match` on `TypeBody`, in §11.1.
- **A gate.** Until slices 2, 3 and 4 have all landed, the checker refuses a collection refinement
  in every position it checks (a `type` declaration and a record field; an `event`'s fields are not
  validated at all today, see §11.1) with `bynk.types.collection_refinement_unavailable` ("length refinements on
  collections are not available yet"). The syntax parses and formats, but no released compiler lets an
  author write a bound whose enforcement, contract entry, compatibility class and state schema are not
  all in place. Without the gate, slice 2 alone would let a bound reject requests and stored values
  while the contract, its hash, the compatibility check and the state schema version all said nothing
  had changed (§8.3, §9.4).
- **The internal switch.** The gate is a field of the checker's stability policy,
  `collection_refinements`, `false` in every policy a project or the editor builds. Only a function that
  exists in the checker's own test build, `with_collection_refinements`, sets it, through
  `testkit::analyse_with`. No manifest key (`[unstable] allow` included), no flag and no editor setting
  reaches it, and a unit test and a CLI test over the real binary say so. The slice that lifts the gate
  deletes the field.

What the first plan had in slice 1 and this slice leaves out:

- **To slice 2:** `.of`, the brand, the inherited kernel and `is` narrowing, at the type level (a
  `NamedKind::RefinedCollection` that today is a nominal type with no base to widen to).
- **To the PR that lifts the gate:** the tree-sitter grammar (`grammar.js` and the regenerated parser)
  and its conformance case. Regenerating the parser needs the `tree-sitter` CLI, which the environment
  this slice was built in could not fetch. Until then the editor's grammar reads a collection base as a
  syntax error where the compiler reads it as the gated refusal; both are red, and no program can use
  the form before the gate lifts.

Acceptance, as built: with the internal switch on, `type Lines = List[Line] where MaxLength(3)` and the
field forms check; `List[Int] where Positive`, a negative length, an empty refinement, a generic
collection type, an unresolved element and a `where` through an `Option` each produce the named
diagnostic; a constant bound resolves; a collection that names itself terminates; with the gate on (the
shipped default) every collection refinement is `bynk.types.collection_refinement_unavailable` and
nothing else; no manifest key or flag turns the gate off; every existing fixture is unchanged.

#### 11.1 The audit of `match`es on `TypeBody`

Slice 1 adds a variant, so every `match` on `TypeBody` or `NamedKind` was visited. Each is one of:

- **Handled:** the collection is walked as a field type (reachability, recursion, names, renaming,
  ordering, keying, equality) or reported as the refined type it is.
- **Neutral:** a rule about scalars, columns or members, where a collection has nothing to say.
- **Deferred, failing closed:** the site would drop the bound or has no wire form yet, so it refuses
  or panics with a named message rather than carry on without the bound.

The deferred sites are the checklist the gate-lifting PR closes:

| Site | Today | Closed in |
|---|---|---|
| `wire::wire_type` | closed in slice 3: `WireBody::Collection`, the collection's instantiation under its predicates, read by the JSON Schema, OpenAPI, AI schema, `bynk/wireContract` and MCP writers | slice 3 |
| `wire_default` (two arms) | a default of a refined collection type is refused, now with its reason: a refined collection has no literal form (ADR decision 6), and `Lines.of(...)` is no closed-form value, so no initialiser can be one | closed in slice 2 (a deliberate refusal, not a gap) |
| `emitter`: types, codecs, comparison, typed and HTTP client, `Val`, property and collection generators (`refined_collection_not_emitted`) | the type, the codec, the clients, the comparator and the property and collection generators are emitted (the generators draw a count within the bound; the helper is gone). `Val[Lines]` is refused by the checker (`bynk.val.unsupported_kind`, as `Val[List[T]]` is) and its mock arm answers `None` | closed: slice 2 (types, codecs, comparison, clients), slice 3 (generators, `Val`) |
| `checker`: `can_mock_bare`, the `Val` pin reason, `prop_binding_generable`, the zero value | `prop_binding_generable` and its pin reason follow the collection's elements; `Val` and the zero value stay refused, as for a `List` | closed: slices 2 and 3 |
| `NamedKind::RefinedCollection` (`scalar_base`, kernel methods, ordering, equality) | a nominal type with no base to widen to | slice 2 |
| `contract_compat::shape` | `Shape::Bounded` carries the collection's own shape under its predicates (a changed element is classified as any collection's is, a changed bound by the length interval); an inline bound on a collection field is classified too; the text form reads back (`Bd`, and `St`, which was written and never read) | closed in slice 3 |
| `bynk-model` (`entry`, `lower`) | shown as the named type; the IR carries the shape, which no consumer needs more of | closed in slice 3: no change needed |
| `contract::paths_in` (stored schema) | the collection's bound is the node's inline refinement, recorded at its own path in the lock; `bynk.agent.refinement_changed` fires on an added, tightened, loosened or removed bound and the state schema version bumps, as for a string (pinned by `collection_refinements_state`) | closed in slice 4: the comparison was already position by position; one gap fixed, a field of a named collection type carrying its own bound now records both the type's and the field's (they were replaced by the type's alone) |
| an `event` field's refinement | validated from #4879 (#4904); a collection field's bound meets the same checks as a record's, and `Events.emit` counts it with the record-construction check (`lower_call/record_bounds.rs`) | closed in the lifting PR: #4904's drop of an event's collection refinements is gone, and a record literal and an emission count a bounded collection field as they check a scalar one |
| record construction | a record literal or an emitted event holding an inline collection bound was never counted (`field_bound` answered `Unbounded`) | closed in the lifting PR: a collection field answers `Runtime`, and the emitter counts `.length` or `.size` where the record is built |
| `Bytes` (`pred_applies_to`, the named codec, inline fields, `unbounded_payload`) | `bynk.types.predicate_base_mismatch` for every predicate; a `Bytes` always warned in an event | closed in slice 5: the four length predicates apply and count octets (`__bynkBase64OctetCount`, from the wire string's length and padding, before the decode), `field_bound`'s sibling `WireField.octets` routes an inline bound, the schema derives `4 * ceil(n / 3)` beside the exact octet bound, and an upper bound quiets `unbounded_payload` |
| tree-sitter grammar | not updated | closed: the grammar and its corpus case landed after the lifting PR (#4951) |
| the gate (`bynk.types.collection_refinement_unavailable`, `StabilityPolicy::collection_refinements`, the `corpus-collection-refinements` feature and `BYNK_CORPUS_COLLECTION_REFINEMENTS`) | refused every collection bound | deleted in the lifting PR, with the explain entry, the diagnostics page and route, the compiled-pair fixtures, the CLI gate test and the xtask feature test |

Handled and neutral sites are not listed: the compiler's exhaustive matches found each, and none is
reachable with a bound behind the gate.

### Slice 2 — runtime: the type, `.of`, codecs, the boundary

- **First, the type-level work slice 1 left:** `.of`, the brand, the inherited kernel and `is`
  narrowing for a refined collection, and the `NamedKind::RefinedCollection` semantics that go with
  them (`scalar_base`, kernel methods, ordering and equality), replacing the nominal placeholder.
- `.of`, `is`, the named-collection codec, the inline field check, and the
  count-before-elements order (§6.1) for `List`, `Set` and `Map`; `wire::wire_type` and
  `wire_default` for a refined collection; the emitter's types, codecs, comparison and client, in place of
  the panics.
- Behaviour fixtures for lists and maps; a workerd system test that posts an
  over-bound body and reads the `400` body in §6.3.

Acceptance (with slice 1's internal switch on): the issue's Done-when holds for `List`: a `List[T] where
MaxLength(n)` field rejects an oversized body with `400 RefinementViolation`
and the rule in §6.3, `.of` returns `Err` past the bound, `Json.decode`
refuses it, and an element's own violation still reports its element path.
A test pins that an over-bound payload with an invalid element reports the
count, not the element (§6.1). The deferred rows of §11.1 marked slice 2 are closed.

### Slice 3 — the contract surfaces

- `bynk/wireContract`, the entailment and compatibility domain, the JSON
  Schema, OpenAPI and AI schema writers, the property and `Mock` generators
  (a generated collection respects its bound), and `bynk/refinedTypeModel`'s
  "not offered" answer.
- `unbounded_payload` already requires an *upper* bound (done in slice 1): a collection is
  bounded only by a `MaxLength` or `Length`, not by any refinement.

Acceptance: every existing contract hash and OpenAPI golden is byte-identical;
a bounded collection's OpenAPI carries `minItems`, `maxItems` (and the Map and
Set forms of §8.2); a request bound added in a compatibility fixture is
breaking and a response bound is compatible; `bynk/wireContract` reports the
bound.

### Slice 4 — stored state and agents

- `bynk.agent.refinement_changed` for a collection predicate, a schema version
  bump, and a state-schema-lock test beside the record case.

Acceptance: adding, tightening and loosening a bound on a stored collection
field behaves as the string case does. Slices 2, 3 and 4 may land in any
order behind the gate; the PR that lands the last of them lifts the gate, and
its acceptance is that the three criteria above all hold on `main`.

### Slice 5 — `Bytes`

- The octet predicates (§5.3), the `Base64Decode` path checking the count on the
  string before decoding, the contract's octet bound and derived base64 limit,
  and the removal of the "a `Bytes` always warns" rule in
  `unbounded_payload`, so that a `Bytes` is bounded only by an upper bound
  (`Bytes where MinLength(1)` still warns). `Bytes` stays behind its own
  `bynk.types.predicate_base_mismatch` until this slice lands, so it needs no
  second gate.

Acceptance: `type Avatar = Bytes where MaxLength(1048576)` is checked by
`.of`, `Json.decode` and the HTTP boundary; an oversized upload is refused
before it is decoded; the contract states the octet bound and the derived
`maxLength`; the 4/3 arithmetic is pinned at 0, 1, 2, 3 and 4 octets, including
the case the derived keyword cannot catch: with `MaxLength(4)`, an 8-character
string that encodes 6 octets passes the derived `maxLength` and is refused by
the check.

### Slice 6 — the editor and the docs

- **Hover** shows the bound. **Completion** offers the predicates after `where`
  on a collection or `Bytes` base. **Semantic tokens** and **signature help**
  are unchanged. (The ADR 0156 tooling delta.)
- The reference's refined-types page gains a "Collections" table; the wire
  reference, the OpenAPI notes and the `bynk.types.*` explain entries are
  current.

Acceptance: the docs build, the diagnostics pages regenerate, and the
extension reads the bound from the contract.

Slices 2, 3 and 4 are independent of one another and land behind slice 1's
gate; slice 5 follows the gate's lifting or rides with it, since a `Bytes`
bound needs the same enforcement, contract and state work.

## 12. ADRs to land up front

1. **Collection length predicates.** D1–D4: the reuse, the AST shape, the
   predicate requirement, no literal admission, and the counts of §5. This is
   the hard-to-reverse part: the spelling and the meaning of a predicate
   cannot change once programs use it.
2. **Collection bounds on the wire.** §6.1, §6.3 and §8: the order of checks,
   the error shape, the contract and schema keywords, and the `Bytes` octet
   statement. A change to a published keyword or an error body is a breaking
   contract change.

D6 (no default limit) is recorded in the first ADR as a rejected alternative so
the question does not reopen without a new argument.

## 13. Docs delta

- `reference/refined-types.md`: a "Collections" table beside the `String` table;
  the length note says what each base counts.
- `reference/types.md`: the `ValidationRule` note that the length rules apply to
  collections and `Bytes`.
- The wire reference (`wire_format/reference.rs`): the bound in the composite
  and `Bytes` rows.
- The OpenAPI notes in `bynk/src/openapi.rs`.
- The explain entries for `bynk.types.predicate_base_mismatch` and the new
  `collection_type_needs_refinement`.
- The `bynk.event.unbounded_payload` note: the advice becomes reachable.

## 14. Decided: the maintainer's answers (2 December 2026)

The seven questions this doc raised were ruled on 2 December 2026, each as
recommended. The text above already reads as decided.

| Q | Question | Ruling |
|---|---|---|
| Q1 | Is `Set` in scope? | Yes. `Set` takes the length predicates beside `List` and `Map`. |
| Q2 | Is `Bytes` in this track? | Yes, as slice 5 (octets, §5.3). |
| Q3 | Is exact `Length(n)` wanted on `Map` and `Set`? | Yes, for uniformity with `String`. |
| Q4 | An unbounded-collection warning? | None in this track. No default limit (D6) and no `bynk.boundary.unbounded_collection`; either can be proposed separately. |
| Q5 | A collection `type` with no predicate? | A collection `type` must carry a predicate in v1 (D3). Plain named collections stay additive later, which keeps the alias-or-nominal choice open. |
| Q6 | Admit a list literal where a refined collection is expected? | No in v1 (D4). `Lines.of([…])` is the way in. |
| Q7 | "Try values…" for a collection? | Not offered in v1 (§8.1). |

D1, D2, D5 and D6 were not asked as separate questions. They are recommendations
that stand as written, and merging this doc settles direction under ADR 0167;
a maintainer who disagrees with one raises it in review of this PR or of the
slice that builds it. The issue's own decisions A, B and C are D1, §5.4 and D5.

## 15. Risks

- **A wildcard match swallows the new variant** (D2). Mitigated by the slice 1
  audit, and by the "every existing fixture unchanged" criterion; a missed
  site shows as a collection whose bound is silently ignored, so slice 2's
  runtime test per position is the backstop.
- **A hash drift for an unbounded program** (§9.2). Mitigated by the
  byte-identical criterion on the existing fixtures.
- **A bound that cannot be tested at scale.** A test of a 100,000-element body
  is slow in a unit test; the system test uses the smallest bound that
  exercises the rule, and the order test (§6.1) uses a failing element past the
  bound to show the count wins.
- **Message wording per unit.** "elements", "entries" and "octets" must be right
  in each message; a table-driven test pins all four.

## 16. Decisions index

| Id | Decision | Recommendation | Status |
|---|---|---|---|
| D1 | Reuse `NonEmpty`, `MinLength`, `MaxLength`, `Length` on collections and `Bytes` | Reuse | Settled, as recommended |
| D2 | AST: a new `TypeBody::RefinedCollection` variant | New variant | Settled, as recommended |
| D3 | A collection `type` needs a predicate | Required in v1 | Ruled (Q5) |
| D4 | No literal admission of a list in v1 | None | Ruled (Q6) |
| D5 | Subtyping by interval containment, as for strings | As strings | Settled, as recommended |
| D6 | No default limit on boundary collections | None | Settled, as recommended (Q4 ruled no warning either) |
| Issue A | Reuse the length predicates | = D1 | Settled |
| Issue B | Element refinements stay separate | §5.4 | Settled |
| Issue C | Subtyping as for strings | = D5 | Settled |
