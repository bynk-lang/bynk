---
title: Syntax & grammar
---
The annotated grammar reference: every Bynk construct, with its production, what
it means, the diagnostics that govern it, and an example. The verbatim machine
grammar — every production in one block — is the
[complete grammar appendix](/reference/grammar-appendix/).

## Notation & conventions

Productions are written in EBNF:

`"x"` a literal token · `/x/` a regular expression · `( … )?` optional ·
`( … )*` zero or more · `( … )+` one or more · `a | b` choice · `ε` empty.

- **Nonterminals** are the unquoted names; each is defined by its own entry on
  this page. Names are the *display* names of the grammar rules: a leading
  underscore (an internal helper rule) is dropped and trivial wrappers are
  collapsed, so productions read as language rather than parser internals. The
  raw rules and the byte-exact grammar live in the
  [appendix](/reference/grammar-appendix/).
- Every production on this page is **generated** from the `tree-sitter-bynk`
  grammar, so it cannot drift from that grammar; a cross-parser conformance test
  keeps that grammar in agreement with the compiler's own parser.
- A production says what *parses*. A **Static semantics** block lists the
  `bynk.*` diagnostics that constrain a construct beyond parsing; each links by
  code to the [diagnostic index](/reference/diagnostics/). A construct with no such
  diagnostics says so.

## Lexical grammar

The terminals: identifiers, literals, comments, and the trivia ignored between
tokens.

### identifier {#rule-identifier}

{{#grammar identifier}}

A name: a letter followed by letters, digits, or underscores. Used for
declarations, parameters, fields, and bindings. A reserved word is an
`identifier` only where the name is a label: a field name followed by `:`, or a
member name on the same line as the `.` before it
([reserved words as field names](/reference/types/#keyword-field-names)).
This is a lookahead the editor grammar leaves to the compiler.

**Static semantics.**
{{#grammar-semantics identifier}}

### constant_name {#rule-constant_name}

{{#grammar constant_name}}

An upper-case-initial name, used for sum-type variants and enum constants.

### number_literal {#rule-number_literal}

{{#grammar number_literal}}

A non-negative integer literal.

**Static semantics.**
{{#grammar-semantics number_literal}}

### float_literal {#rule-float_literal}

{{#grammar float_literal}}

A `Float` literal: a fraction with a digit required on both sides of the `.`
(`1.0`, `0.5` — `1.` and `.5` are rejected), an exponent (`1e10`, `1.5e-3`),
or both. A literal that does not fit a finite 64-bit float (`1e999`) is
rejected at lex time.

**Static semantics.**
{{#grammar-semantics float_literal}}

### decimal_literal {#rule-decimal_literal}

{{#grammar decimal_literal}}

A `Decimal` literal: digits with an optional fraction (a digit required on both
sides of the `.`) and a trailing `d` (`1.20d`, `5d`, `0.005d`). There is no
exponent form. The scale is the number of fraction digits as written.

**Static semantics.**
{{#grammar-semantics decimal_literal}}

### string_literal {#rule-string_literal}

{{#grammar string_literal}}

A string literal, in one of three forms:

- **Ordinary**, `"…"`, on one line. The escapes are `\n`, `\r`, `\t`, `\0`,
  `\"`, `\\` and `\u{…}` (1 to 6 hex digits naming a Unicode scalar value;
  `"\u{1F600}"` is 😀, `"\u{00A0}"` a no-break space). A surrogate
  (`\u{D800}`) or a value above `10FFFF` is `bynk.lex.bad_unicode_escape`.
- **Raw**, `r"…"` or `r#"…"#` (use more `#` when the text holds `"#`). There are
  no escapes and no interpolation: `r"\d+\.\d+"` is the characters `\d+\.\d+`,
  and `r"C:\Users"` needs no doubled backslash. Write the `r` directly against
  the quote; `r "x"` is an identifier and a string.
- **Multi-line**, `"""` followed by a newline, the text, and a closing `"""` on
  a line of its own; `r"""…"""` is the raw variant. The closing delimiter's
  indentation is stripped from every line, so the source can be indented
  without changing the value, and a line indented less is
  `bynk.lex.multiline_indent`. The value's line endings are always `\n`,
  whatever the file's; write `\r\n` explicitly.
- **Language tag**: a multi-line string may name its text's language
  directly after the opening delimiter, `"""sql` or `r"""regex`, so editors
  highlight the body as that language. The tag is `[a-z][a-z0-9_-]*` with no
  space before it, and is not part of the value. An unknown tag is a plain
  string.

```bynk,fragment
fn statusLine() -> String { "HTTP/1.1 200 OK\r\n" }
fn digits() -> String { r"\d+\.\d+" }
fn query() -> String {
	"""sql
	SELECT id, total
	  FROM orders
	 WHERE customer = ?
	"""
}
```

Ordinary and multi-line strings may also contain `\(expr)` interpolation holes
see `string_interpolation`. Raw strings are accepted wherever a string
literal is required: a `Matches` or regex-method pattern, a SQL statement, a
message template.

**Static semantics.**
{{#grammar-semantics string_literal}}

### raw_string {#rule-raw_string}

{{#grammar raw_string}}

A raw string literal: `r"…"` or `r#"…"#` on one line, or the multi-line
`r"""…"""`. The single-line forms and the `r"""` opener are tokens of the
external scanner, because the number of `#`s is not regular. The multi-line
form's opening line is `multiline_opener_rest`, so it may carry a language tag,
and its body is `raw_string_body`, opaque text up to the closing `"""`.

### html_string {#rule-html_string}

{{#grammar html_string}}

A typed-HTML fragment: `html"…"` on one line, or `html"""…"""` on several. The
`html` is a prefix of the opening quote, like the `r` of a raw string, so the body is a
string's, with its escapes and `\(expr)` holes. `html "x"` with a space is an identifier and a
string, and `"""html` is still a plain string with a language tag (it draws the hint
`bynk.lex.prefix_form_tag`). The value is `Html`,
and each hole is escaped for the context the markup puts it in. Experimental, behind
`bynk.html.typed`. See [Html fragments](/reference/bynk-capabilities/#html-fragments).

### sql_string {#rule-sql_string}

{{#grammar sql_string}}

An `sql"…"` statement on one line, or `sql"""…"""` on several. The `sql` is a prefix
of the opening quote, as `html` is, so the body is a string's, with its escapes and `\(expr)`
holes. `sql "x"` with a space is an identifier and a string, and `"""sql` is still a plain string
with a language tag. Its value is a `Sql`, and each hole is a bound parameter, not text spliced
into the statement. Experimental, behind `bynk.sql.typed`. Editors colour the body as SQL.

### multiline_opener_rest {#rule-_multiline_opener_rest}

{{#grammar _multiline_opener_rest}}

The rest of a multi-line string's opening line: a newline directly after
the `"""`, or a `string_tag`, optional spaces or tabs, and a newline. No space
may sit between the `"""` and the tag.

### string_tag {#rule-string_tag}

{{#grammar string_tag}}

A multi-line string's language tag: `sql` in `"""sql`. It names the
language of the body for editors (tree-sitter's `injections.scm`, the TextMate
grammars) and is not part of the value. Any tag is accepted; an editor with no
grammar for it shows a plain string.

### string_body {#rule-string_body}

{{#grammar string_body}}

The text of an ordinary multi-line string, a node of its own so a
language injection can name it. Its escapes and interpolation holes are its
children.

### escape_sequence {#rule-escape_sequence}

{{#grammar escape_sequence}}

One escape inside an ordinary or multi-line string literal: `\n`, `\r`,
`\t`, `\0`, `\"`, `\\`, or `\u{…}` with 1 to 6 hex digits. Whether a `\u{…}`
names a Unicode scalar value (not a surrogate, at most `10FFFF`) is checked by
the compiler, not the grammar. A raw string has no escapes.

### string_interpolation {#rule-string_interpolation}

{{#grammar string_interpolation}}

An interpolation hole `\(expr)` inside a string literal. The body is an
ordinary expression; the hole's parentheses balance, so `\(f(x))` takes `f(x)`.
A bare `\(` is not otherwise a valid escape; `\\(` is an escaped backslash
followed by a literal `(`. The hole-typing rule
is in [§5.2 well-typedness](/reference/spec/static-semantics/#52-well-typedness).

### boolean_literal {#rule-boolean_literal}

{{#grammar boolean_literal}}

The two `Bool` values, `true` and `false`.

### unit_literal {#rule-unit_literal}

{{#grammar unit_literal}}

The unit value `()` — the single value of the unit type.

### line_comment {#rule-line_comment}

{{#grammar line_comment}}

A comment from `//` to end of line, anywhere on a line. Comments are
trivia: ignored between tokens. There is no prefix `/`, so `//` needs no
whitespace rule, and `--` is two `-` operators: `a--b` is `a - -b`
(spec [§3.3.1](/reference/spec/lexical-grammar/#331-line_comment)). The older spellings
are errors with a machine-applicable fix, and `bynk fmt` rewrites
them: a `--` comment is `bynk.lex.legacy_comment`, a `--|` doc line is
`bynk.lex.legacy_doc_line`, and a Rust-style `///` doc is `bynk.lex.slash_doc`.

A `--- … ---` **doc-block** is an external token attached to the following
declaration; its markers are lines of **three or more** hyphens, and the closing
marker has **as many hyphens as the opening one**, so a `----` block can hold
`---` lines. There is no standalone `---` divider (an unclosed marker is
`bynk.lex.unclosed_doc_block`), and a block whose content, outside Markdown code
fences, parses as declarations is `bynk.parse.doc_block_contains_code`.

A **one-line doc**, `--- text`, is an external token too: a marker of three or
more hyphens, at least one space, then text, **first on its line**. An optional
closer, a final run of exactly the opener's hyphens after whitespace, is not
part of the doc (`--- The repository. ---`). A doc of either shape documents
the declaration below it and also a record field, a sum variant, a variant's
payload field or a `messages` entry
(spec [§3.3.2](/reference/spec/lexical-grammar/#332-doc-blocks)).

```bynk
--- A full commit SHA.
type Commit = String

type Outcome = enum {
	--- Every canary check passed. ---
	Pass,
	Fail,
}
```

A declaration or member has one doc: two directly above it is
`bynk.parse.multiple_docs`, so a doc of more than one line is a block. For which
shape to use, see
[Document your code](/book/guides/program-structure/document-your-code/).
Doc-blocks, one-line docs, whitespace, and line comments are the trivia ignored
between tokens (see the appendix's [Tokens & trivia](/reference/grammar-appendix/#tokens--trivia)).

**See also.** [Keywords](/reference/keywords/).

## Top-level & modules

A source file is a `commons` (pure, shareable code) or a `context` (an isolated
bounded context), or test declarations. The helper *fragment* rules are entry
points the tooling uses to parse incomplete input; they are not written
directly.

### source_file {#rule-source_file}

{{#grammar source_file}}

A whole file: one or more top-level declarations, or a fragment (used by editor
tooling).

**Example.**
```bynk
commons shop {
	type Status =
		| Pending
		| Shipped(tracking: String)
		| Cancelled(reason: String)

	fn describe(s: Status) -> String {
		match s {
			Pending => "awaiting shipment",
			Shipped(tracking: t) => t,
			Cancelled(reason: r) => r,
		}
	}
}
```

**See also.** [How a Bynk program is shaped](/book/concepts/program-structure/how-a-program-is-shaped/) · [Lay out a project](/book/guides/projects-build-and-deployment/layout/).

### item_fragment {#rule-_item_fragment}

{{#grammar _item_fragment}}

A tooling entry point: a single body item parsed in isolation. Not written by
hand.

### expr_fragment {#rule-_expr_fragment}

{{#grammar _expr_fragment}}

A tooling entry point: statements and/or an expression parsed in isolation. Not
written by hand.

### commons_decl {#rule-commons_decl}

{{#grammar commons_decl}}

A `commons` module: pure, dependency-free declarations (types, functions,
capabilities) shareable across contexts. Body braces are optional at file scope.

### context_decl {#rule-context_decl}

{{#grammar context_decl}}

A `context`: a bounded context with its own services, agents, and provided
capabilities, isolated behind its boundary.

**Example.**
```bynk
context reaper

service sweeper from cron {
	on schedule("*/5 * * * *") (at: Instant) -> Effect[Result[(), String]] {
		Ok(())
	}
}
```

**Static semantics.**
{{#grammar-semantics context_decl}}

**See also.** [How a Bynk program is shaped](/book/concepts/program-structure/how-a-program-is-shaped/).

### adapter_decl {#rule-adapter_decl}

{{#grammar adapter_decl}}

An `adapter`: the host boundary. It co-locates a capability contract with a
non-Bynk `binding`, declaring capabilities, boundary types, inline pure helpers,
and external (bodiless) providers. The only place host code may enter a program.

**Example.**
```bynk,fragment
adapter tokens {
	binding "./tokens.binding.ts" requires { "jose": "^5" }
	exports capability { Jwt }
	exports transparent { Claims }

	type Claims = {
		sub: String,
		exp: Int,
	}

	capability Jwt {
		fn sign(claims: Claims, secret: String) -> Effect[String]
	}

	provides Jwt = JoseJwt
}
```

**Static semantics.**
{{#grammar-semantics adapter_decl}}

**See also.** [Adapters](/reference/adapters/) · [Wrap a library as an adapter](/book/guides/effects-and-capabilities/wrap-a-library/).

### suite_decl {#rule-suite_decl}

{{#grammar suite_decl}}

A `suite` block targeting a `commons` or `context`, holding its `case`s and
`stub` clauses. An optional `as <tier>` classifier — `unit`, `integration`, or
`system` — records the test level (the tier words are contextual, not keywords).

**Static semantics.**
{{#grammar-semantics suite_decl}}

**See also.** [Testing](/reference/testing/) · [Write tests and stub collaborators](/book/guides/testing/write-tests/).

### commons_body_item {#rule-_commons_body_item}

{{#grammar _commons_body_item}}

The declarations allowed in a `commons` (no `consumes` or `exports`).

### context_body_item {#rule-_context_body_item}

{{#grammar _context_body_item}}

The declarations allowed in a `context`, including `consumes` and `exports`.

### adapter_body_item {#rule-_adapter_body_item}

{{#grammar _adapter_body_item}}

The declarations allowed in an `adapter`: a `binding` clause, capabilities,
boundary types, inline pure helpers and `uses`, external providers, and
`exports` (no `consumes`).

### test_body_item {#rule-_test_body_item}

{{#grammar _test_body_item}}

The declarations allowed in a `suite` block, including `stub` and `env` clauses and
`case`s. A commons suite may also declare a suite-local capability instance,
`capability Archive = Kv`: a second double of a kind its commons selects (see
[Capability parameters](/reference/capabilities/#capability-parameters)).

### qualified_name {#rule-qualified_name}

{{#grammar qualified_name}}

A dotted name, e.g. `shop.orders` — used to name modules and reference them.

### uses_decl {#rule-uses_decl}

{{#grammar uses_decl}}

Imports a `commons` so its public names are in scope. Three forms, as `consumes` has:

```bynk
uses lib.x                                    // the whole commons: every public name, bare
uses lib.y as Y                               // reached qualified: Y.Status, Y.describe(…)
uses lib.money { Money, format as formatMoney }  // only these names, any renamed with `as`
```

A braced list may rename a function, constant, asset or embed as well as a type; renaming a
type leaves its variants' names as they are. Two commons that declare one name can be used
together: writing the name bare is `bynk.uses.ambiguous_name`, which lists the qualified
spellings, so alias one (`uses lib.y as Y`) or select the one you mean, which outranks the same
name from a whole `uses` (two selections of one name are still ambiguous). A commons' full name
(`lib.y.Status`) qualifies as well as an alias does. Every spelling of a declaration
(`Status`, `Y.Status`, `lib.y.Status`) is the one declaration.

**Static semantics.**
{{#grammar-semantics uses_decl}}

**See also.** [Define sum, record, and opaque types](/book/guides/type-system/define-types/).

### consumes_decl {#rule-consumes_decl}

{{#grammar consumes_decl}}

Declares that a context depends on another context's (or adapter's) services or
capabilities — whole and qualified, aliased (`as`), or with selected
capabilities flattened to bare names (`{ Cap, … }`). The braces may also name a
type the unit exports, and rename it for this file with `T as Alias`
(`consumes bynk.crypto { Crypto, Digest as CryptoDigest }`): the type is then in
scope only under the alias, so it does not clash with a local or `uses` type
of the same name. Only a type can be aliased, not a capability, and a type takes one alias. In a context split across files an alias is in scope
only in the file that writes it.

A suite is not a consuming context, so an alias is not in scope in a suite's
cases: a case that writes the alias is `unknown name`. A suite names a consumed
type by the name its unit declares (`Digest`, not `CryptoDigest`). The one place a
suite may read the alias is a `stub` pattern, which resolves in the context under
test.

Imports are per file. A name from another unit is in scope in a file only if
that file's own `consumes` brings it in, so each file of a context states what it
uses: `consumes bynk { TimedOut }` in one file does not bring `TimedOut` into a
sibling file (`bynk.consumes.type_not_selected`). The context's dependencies (its
wiring, deploy order and `consumes` graph) are the union of its files' `consumes`,
so files may repeat an aliased clause or a `{ Cap }` selection another file
states; the same clause twice in one file is still an error. An alias names one
unit, and a unit is consumed under one alias across the context:
`consumes shop.payment as Payment` in one file and `as Pay` in another is
`bynk.consumes.alias_conflict`. The alias is nonetheless in scope only in the
files that write it. A unit may also be consumed unaliased, by its qualified
name, beside its alias.

**Static semantics.**
{{#grammar-semantics consumes_decl}}

**See also.** [Consume another context's services](/book/guides/program-structure/consume-services/).

### binding_decl {#rule-binding_decl}

{{#grammar binding_decl}}

Names an adapter's TypeScript binding module (resolved relative to the adapter's
source file) and, optionally, the npm dependencies it requires. Pinned version
ranges only.

**Static semantics.**
{{#grammar-semantics binding_decl}}

**See also.** [Adapters](/reference/adapters/).

### binding_requirement {#rule-binding_requirement}

{{#grammar binding_requirement}}

One `"package": "range"` entry in a binding's `requires { … }` map; folded into
the generated `package.json`.

### consumes_item {#rule-consumes_item}

{{#grammar consumes_item}}

One name in a braced `consumes` list: a capability or exported type, optionally
renamed with `as` (types only).

### exports_decl {#rule-exports_decl}

{{#grammar exports_decl}}

Controls a context's boundary: which types are exported opaquely or
transparently, and which capabilities are exported.

**Static semantics.**
{{#grammar-semantics exports_decl}}

**See also.** [Share a capability across contexts](/book/guides/effects-and-capabilities/share-across-contexts/).

## Types & refinements

Type declarations and the type references that appear in signatures.

### type_decl {#rule-type_decl}

{{#grammar type_decl}}

Names a type as a record, sum, enum, opaque, or refined type, optionally followed
by a `derives` clause: `derives Ord` makes the type orderable, in declaration
order. See [Ordering your own types](/reference/types/#ordering-your-own-types).

**Example.**
```bynk
type Status =
  | Pending
  | Shipped(tracking: String)
  | Cancelled(reason: String)
```

**Static semantics.**
{{#grammar-semantics type_decl}}

**See also.** [Type system](/reference/types/) · [Define sum, record, and opaque types](/book/guides/type-system/define-types/) · [The type-system philosophy](/book/concepts/type-system/philosophy/).

### type_body {#rule-_type_body}

{{#grammar _type_body}}

The right-hand side of a `type` declaration: one of the five type forms.

### opaque_type {#rule-opaque_type}

{{#grammar opaque_type}}

A type whose representation is hidden outside its defining module; constructed
and inspected only through its API.

**See also.** [Define sum, record, and opaque types](/book/guides/type-system/define-types/).

### refined_type {#rule-refined_type}

{{#grammar refined_type}}

A base or named type narrowed by a `where` refinement, e.g. `Int where
Positive`.

**Example.**
```bynk
type Quantity = Int where InRange(1, 100)
```

**Static semantics.**
{{#grammar-semantics refined_type}}

**See also.** [Refined-type API](/reference/refined-types/) · [Define and validate untrusted input](/book/guides/type-system/define-and-validate/).

### refined_collection_type {#rule-refined_collection_type}

{{#grammar refined_collection_type}}

A `List`, `Set` or `Map` narrowed by a length refinement, e.g. `List[Line]
where MaxLength(100)`. The checker requires the `where`.

### record_type {#rule-record_type}

{{#grammar record_type}}

A product type: named fields, each with a type and optional refinement and
default.

**Static semantics.**
{{#grammar-semantics record_type}}

### record_field {#rule-record_field}

{{#grammar record_field}}

One field of a record: a name, a type, an optional inline refinement, an optional
`replaces <old>` clause naming the name the field was renamed from, and an
optional default value.

**Static semantics.**
{{#grammar-semantics record_field}}

### sum_type {#rule-sum_type}

{{#grammar sum_type}}

A tagged union of variants, each optionally carrying a payload.

**Static semantics.**
{{#grammar-semantics sum_type}}

**See also.** [Type system](/reference/types/).

### sum_variant {#rule-sum_variant}

{{#grammar sum_variant}}

One variant of a sum type: a constant name with an optional payload.

### variant_payload_field {#rule-variant_payload_field}

{{#grammar variant_payload_field}}

A named field in a sum-variant payload, optionally preceded by `@name` annotations.

### variant_annotation {#rule-_variant_annotation}

{{#grammar _variant_annotation}}

The annotation before a sum variant or an enum tag: `@<name>` or `@<name>(<args>)`,
shown as a [`store_annotation`](#rule-store_annotation). It is a rule of its own so that the
parser state after it is not shared with a field's annotations, where an identifier follows, and
a capitalised variant name is read as one. The checker admits only `@name("…")`.

### enum_type {#rule-enum_type}

{{#grammar enum_type}}

A sum type whose variants all have no payload.

### refinement {#rule-refinement}

{{#grammar refinement}}

One or more predicates joined by `&&`, narrowing a **type** to the values that
satisfy them. This is the closed **type-refinement catalogue** — a fixed set of
built-in predicates ([`predicate_name`](#rule-predicate_name)), not user
expressions.

> **The three `where` / predicate tiers.** `where` (and the other predicate
> positions) look uniform but come in three tiers with different vocabularies:
>
> 1. **Type refinement** — `type T = Base where <catalogue>`
>    ([`refined_type`](#rule-refined_type), this rule). A *closed grammar*: the
>    built-in `predicate_name`s joined by `&&`. No user expressions.
> 2. **Actor claim** — `actor A = Base where <predicate>`
>    ([`actor_decl`](#rule-actor_decl)). A full expression that a static-semantics
>    rule restricts by the base: over `Bearer` or `Oidc` an ordinary pure `Bool`
>    expression over `identity` and `claims`; over `Caller`, `Producer` or `Sender`
>    a closed descriptor (`IsContext`, `Dmarc`) composed with `&&` / `||` / `!`.
> 3. **Boolean contracts & tests** — a function `requires` / `ensures`, an agent
>    `invariant` / `transition`, a test `expect` (the "one predicate
>    surface"). The *open* tier: any pure `Bool` expression over `is` / `implies`
>    / the operators / pure value methods.
>
> Tier 1 is closed in the *grammar*; tier 2 is closed by *static semantics* over a
> parsed expression; tier 3 is open. The "one predicate surface" is
> tier 3 — the two closed catalogues (1 and 2) are deliberately narrower.

**Static semantics.**
{{#grammar-semantics refinement}}

**See also.** [The refined-literal admission model](/book/concepts/type-system/refined-literal-admission/).

### refinement_pred {#rule-_refinement_pred}

{{#grammar _refinement_pred}}

A single refinement predicate: a predicate call or a bare predicate.

### pred_call {#rule-pred_call}

{{#grammar pred_call}}

A predicate with arguments, e.g. `InRange(1, 100)` or `Matches("…")`.

### predicate_name {#rule-predicate_name}

{{#grammar predicate_name}}

The built-in refinement predicates.

**Static semantics.**
{{#grammar-semantics predicate_name}}

### pred_arg {#rule-_pred_arg}

{{#grammar _pred_arg}}

An argument to a predicate: a number or string literal.

### base_type {#rule-base_type}

{{#grammar base_type}}

The primitive types `Int`, `String`, `Bool`, `Float`, and `Duration`. `Duration`
is a span of time in milliseconds, written with a literal
`<int>.<unit>` (`5.minutes`, `30.days`); its closed unit set is `milliseconds`,
`seconds`, `minutes`, `hours`, `days`, written singular with `1` (`1.hour`) and
plural with every other number (`bynk.duration.unit_agreement`); an integer
literal followed by any other word is `bynk.duration.unknown_unit`.

**Static semantics.**
{{#grammar-semantics base_type}}

### type_ref {#rule-_type_ref}

{{#grammar _type_ref}}

A type as it appears in a signature: a base type, a unit, a validation-error
type, a generic application, or a named type.

### unit_type {#rule-unit_type}

{{#grammar unit_type}}

The unit type `()`.

### validation_error_type {#rule-validation_error_type}

{{#grammar validation_error_type}}

`ValidationError` — the error produced when refined-type validation fails.

### generic_type_ref {#rule-generic_type_ref}

{{#grammar generic_type_ref}}

A generic type applied to arguments: `Result[T, E]`, `Option[T]`, `Effect[T]`,
`HttpResult[T]` or `HttpResult[T, E]` (the element a `Streaming` body carries), or `Stream[T]`.

**Static semantics.**
{{#grammar-semantics generic_type_ref}}

**See also.** [Work with `Result` and optional values](/book/guides/type-system/result-and-optionals/).

### applied_type_ref {#rule-applied_type_ref}

{{#grammar applied_type_ref}}

An application of a **user-declared generic type** to bracketed type
arguments: `Paginated[User]`, `Keyed[String, Int]`. The head is a user type
name declared `type Name[T, …] = { … }`; the built-in generics have their own
[`generic_type_ref`](#rule-generic_type_ref). A generic type must be applied to
exactly its declared number of arguments, and a generic record is a
**non-boundary** value — it cannot appear in a record field, sum payload,
handler signature, agent state, or JSON codec target.

**Static semantics.**
{{#grammar-semantics applied_type_ref}}

### qualified_type_ref {#rule-qualified_type_ref}

{{#grammar qualified_type_ref}}

A type named through a `uses` clause: `Y.Status` by an alias, or
`lib.y.Status` by the commons' full name. The same names qualify a function or
constant in an expression (`Y.describe(t)`), which parses as the call it reads as.
A one-segment commons name (`uses keys`) is no qualifier; only an alias is.

### function_type_ref {#rule-function_type_ref}

{{#grammar function_type_ref}}

A function type: `Int -> Int`, `(Int, String) -> Bool`, `() -> Int`.
The arrow is **right-associative** (`A -> B -> C` is `A -> (B -> C)`), and a
function type is effectful exactly when its return type is `Effect[_]` — the
same structural rule that classifies function declarations. Function types are
confined to **non-boundary** positions: fn/lambda parameters, returns, and
locals; they are rejected in record fields, sum payloads, handler and
capability signatures, agent state, and anything else that would serialise or
cross a boundary.

**Static semantics.**
{{#grammar-semantics function_type_ref}}

## Functions, capabilities & providers

Pure functions and methods, the capability interfaces an effectful program
depends on, and the providers that implement them.

### fn_decl {#rule-fn_decl}

{{#grammar fn_decl}}

A function or method: a name, an optional type-parameter list (each parameter
may carry bounds), parameters, a return type, an optional `where` clause, and a
block body.

**Example.**
```bynk
commons demo {
	type Id = Int

	fn add(a: Int, b: Int) -> Int {
		a + b
	}
}
```

**Static semantics.**
{{#grammar-semantics fn_decl}}

A function may call itself. A direct self call in tail position runs as a loop,
in constant stack, for pure and `Effect` functions alike; mutual recursion,
non-tail recursion and a function with an `ensures` clause keep direct recursion,
bounded by the host's stack. See
[Recursion and iteration](/book/concepts/type-system/recursion-and-iteration/).

**See also.** [Operators & built-ins](/reference/operators/).

### type_param {#rule-type_param}

{{#grammar type_param}}

A type parameter of a `fn`, `type` or capability operation, with optional bounds:
`T`, `T: Eq`, `T: Ord`, `T: Key`. The constraints are `Eq`, `Ord` and `Key`
(`bynk.generics.unknown_constraint` otherwise). See [Generics and bounds](/reference/generics/).

**Example.**
```bynk
commons demo {
	fn same[T: Eq](a: T, b: T) -> Bool {
		a == b
	}
}
```

**Static semantics.**
{{#grammar-semantics type_param}}

### where_clause {#rule-where_clause}

{{#grammar where_clause}}

A method's `where` clause: bounds on the receiver type's type parameters, between
the return type and any contract clause (`fn Box.has(self, x: A) -> Bool where A:
Eq`).

**Static semantics.**
{{#grammar-semantics where_clause}}

### where_bound {#rule-where_bound}

{{#grammar where_bound}}

One `A: Eq` entry of a `where` clause.

### requires_clause {#rule-requires_clause}

{{#grammar requires_clause}}

A function **precondition**: `requires <name>: <predicate>`, between the
return type and the body. A pure `Bool` predicate over the parameters — the one
predicate surface. Checked at every call in the dev/test build and used to filter
the runner's generated arguments; `result` is not in scope
(`bynk.contract.result_in_requires`).

**See also.** [Contracts](/reference/testing/#contracts).

### ensures_clause {#rule-ensures_clause}

{{#grammar ensures_clause}}

A function **postcondition**: `ensures <name>: <predicate>`. A pure
`Bool` predicate over the parameters **and** `result` (the return value; the
awaited element for an `Effect`). Checked at every call in the dev/test build and
generated against by the runner (a contract is a property that is always on). A
`case`/`property` that merely restates it is flagged
(`bynk.contract.restated_by_test`). A function with an `ensures` clause is not
rewritten into a loop when it calls itself in tail position (a loop has one frame
to check), so it keeps direct recursion and the host's stack limit.

**See also.** [Contracts](/reference/testing/#contracts).

### method_name {#rule-method_name}

{{#grammar method_name}}

A method name, `Type.method`, defining a method on a named type.

### params {#rule-_params}

{{#grammar _params}}

A parameter list: an optional `self` parameter followed by named parameters.

### self_param {#rule-self_param}

{{#grammar self_param}}

The `self` receiver of a method or handler.

### param {#rule-param}

{{#grammar param}}

One parameter: a name and a type.

**Static semantics.**
{{#grammar-semantics param}}

### capability_decl {#rule-capability_decl}

{{#grammar capability_decl}}

A capability: an interface of effectful operations a context can depend on.

**Example.**
```bynk
context demo

capability Logger {
	fn info(message: String) -> Effect[()]
}

capability Greeter {
	fn greet() -> Effect[()]
}

provides Logger = ConsoleLogger {
	fn info(message: String) -> Effect[()] {
		Effect.pure(())
	}
}

provides Greeter = PoliteGreeter given Logger {
	fn greet() -> Effect[()] {
		let _ <- Logger.info("hello")
		Effect.pure(())
	}
}
```

**Static semantics.**
{{#grammar-semantics capability_decl}}

**See also.** [Capabilities & providers](/reference/capabilities/).

### capability_op {#rule-capability_op}

{{#grammar capability_op}}

One operation in a capability: a name, parameters, and a return type (no body).

**Static semantics.**
{{#grammar-semantics capability_op}}

### messages_decl {#rule-messages_decl}

{{#grammar messages_decl}}

A message bundle for one locale: `messages
"<tag>" @reference { "code" => "template" ... }`. `tag` is a string literal
— its `LocaleTag` refinement is a checker concern, not a grammar one.
Annotations reuse the same `@name(args)` shape as a `store` field's
(`store_annotation`); the parser stays permissive on their count (`@reference`
appears zero or more times syntactically) — exactly one per bundle is a
checker rule (`bynk.messages.missing_reference` / `multiple_reference`), not a
parse error. Commons-only placement is likewise checked, not parsed: this rule
is syntactically admitted inside a `context` or `adapter` body too, the same
way `service_decl`/`agent_decl` are admitted inside an `adapter` — the checker
reports `bynk.messages.outside_commons` precisely instead.

### message_entry {#rule-message_entry}

{{#grammar message_entry}}

One `"code" => "template"` entry inside a `messages` block. Both sides are
plain string literals — a template's `{name}` placeholders are resolved by a
compile-time string scan during lowering, not parsed as expressions.

### event_decl {#rule-event_decl}

{{#grammar event_decl}}

`event Name = { fields }` — a typed fact a context
may emit and other contexts' subscriber services may receive, via the
`Events` capability (`Events.emit[Name](...)`) and `from Events(Name)`.
Record body only. Context-only placement is a checker concern
(`bynk.event.outside_context`), not a grammar one — this rule is
syntactically permitted in a `commons`/`adapter` body too, the same way
`service_decl`/`agent_decl` are. An optional `@schema(N)` annotation reuses `store_annotation`; `N`'s legality (a positive `Int` literal,
`@schema` alone, at most once) is a checker concern, not a grammar one.

**See also.** [Understand events](/book/concepts/events/understand-events/).

### asset_decl {#rule-asset_decl}

{{#grammar asset_decl}}

`asset name = "path"` — one static file the platform serves beside a
Worker, public by construction. `name` is a value of the built-in type `Asset`,
whose `.url` is the file's content-hashed URL. The path is a plain string
literal, relative to the project root, naming a file in its `assets/` folder.
An optional `at "/path"` serves it at that fixed URL path instead of a
content-hashed one (`at` is contextual, matched only here).
Placement (a context or commons, never an adapter) and the path rules (not
empty, not absolute, no `..` segment, inside `assets/`, the file exists) are
checker concerns, not grammar ones: this rule is admitted in every body, like
`event_decl`. `asset` is a contextual keyword, so it remains usable as an
ordinary identifier elsewhere.

### embed_decl {#rule-embed_decl}

{{#grammar embed_decl}}

`embed name = "path"` — one project file's text, compiled into the
code as a `String` constant and never served. The path is a plain string
literal, relative to the project root, naming a file in its `embeds/` folder.
Placement (a context or commons, never an adapter) and the path rules (not
empty, not absolute, no `..` segment, inside `embeds/`) are checker concerns,
not grammar ones: this rule is admitted in every body, like `asset_decl`.
`embed` is a contextual keyword, so it remains usable as an ordinary
identifier elsewhere.

### template_decl {#rule-template_decl}

{{#grammar template_decl}}

`template name: Fields = "path"` or `template name = "path"` — an HTML file from
`embeds/` whose `\(name)` placeholders are checked against the record `Fields` and escaped
for their contexts; experimental, behind `bynk.html.typed`. The path follows an embed's rules.
`template` is a contextual keyword, matched only at item position before a name, so a binding,
field or function named `template` keeps parsing as an identifier. See
[Templates](/reference/embeds/#templates).

### const_decl {#rule-const_decl}

{{#grammar const_decl}}

`const Name: Type = <expr>` — a named constant of the declared type,
usable wherever an expression of that type is. The type annotation is
required. The grammar admits any expression as the initialiser and a `const` in
every body, like `embed_decl`; placement (a context or commons, never an
adapter), the upper-camel name, the closed set of static initialisers and the
cycle rule are checker concerns. `const` is a contextual keyword, so it remains
usable as an ordinary identifier elsewhere.

{{#grammar-semantics const_decl}}

### visibility_modifier {#rule-visibility_modifier}

{{#grammar visibility_modifier}}

`private`, written immediately before a `type`, `fn`, `messages`,
`asset`, `embed` or `const` declaration, makes it unit-private: visible across its own
unit's files and to that unit's suites, never through `uses`. `private` is a
contextual keyword, recognised only in that position, so
`@cache(scope: private)` and a binding named `private` are ordinary
identifiers. Placement (a commons or context, never an adapter, and never on a
service, agent, capability, provider, actor or event) is a checker concern,
not a grammar one (`bynk.visibility.private_not_allowed`).

**See also.** [Design a library's public surface](/book/guides/program-structure/design-a-public-surface/).

### provider_decl {#rule-provider_decl}

{{#grammar provider_decl}}

A `provides` block implementing a capability, optionally `given` other
capabilities it depends on.

**Static semantics.**
{{#grammar-semantics provider_decl}}

**See also.** [Compose a provider from other capabilities](/book/guides/effects-and-capabilities/compose-a-provider/).

### provider_op {#rule-provider_op}

{{#grammar provider_op}}

One operation implementation in a provider: a capability operation with a body.

**Static semantics.**
{{#grammar-semantics provider_op}}

### given_clause {#rule-given_clause}

{{#grammar given_clause}}

Declares the capabilities a handler or provider may use.

**Static semantics.**
{{#grammar-semantics given_clause}}

### capability_parameter {#rule-capability_parameter}

{{#grammar capability_parameter}}

A commons free function's capability parameter, `given Store: Kv`: a name for the
instance each caller binds, bounded by an instantiable kind the commons selects
(experimental). See [Capability parameters in a commons](/reference/capabilities/#capability-parameters).

## Actors {#actors-v045}

An `actor` is a nominal *boundary contract* — a closed, compiler-known
authentication scheme plus an optional sealed identity. A handler consumes one
on its `by` clause; the boundary verifies the scheme and mints the identity
before the body runs.

### actor_decl {#rule-actor_decl}

{{#grammar actor_decl}}

A boundary contract: `actor Name { auth = <Scheme> }`, optionally
`, identity = <Type>` (a context-ownable, sealed identity type) and any number of
[`envelope`](#rule-envelope_field) clauses (experimental). Entries are separated by commas or new lines. The **refinement
form** `actor Admin = Base where <predicate>` narrows a base actor by an
admission predicate — e.g. `actor Admin = User where claims.getBool("admin") == Some(true)`. The
predicate is a full expression (like a function contract), restricted by a
static-semantics rule to the vocabulary of its base: an ordinary pure `Bool` expression over
`identity` and `claims` over a `Bearer` or `Oidc` base, a closed descriptor over `Caller`, `Producer` or
`Sender`, and an expression over the envelope over a `Signature` base that has one
(`bynk.actor.refinement_predicate_unsupported` / `…refinement_base_unsupported`). The retired
claim catalogue is `bynk.actor.claim_predicate_retired`.
This is one of the three `where` predicate tiers (see
[refinement](#rule-refinement)). Actors are context-only.

### envelope_field {#rule-envelope_field}

{{#grammar envelope_field}}

A header that a `Signature` actor names and types, read once its signature is verified:
`envelope event: String = Header("X-GitHub-Event")`. `Header` is the only source. Experimental, behind
`bynk.actor.envelope`. See [Envelope](/reference/actors/#envelope).

### scheme {#rule-scheme}

{{#grammar scheme}}

The closed authentication-scheme set: `None` (anonymous; identity `()`),
`Internal` (in-system/platform trust), `Bearer` (a JWT in `Authorization`),
and `Signature` (an HMAC over the request body, for webhooks). The
authenticated schemes carry a [`scheme_config`](#rule-scheme_config).

### scheme_config {#rule-scheme_config}

{{#grammar scheme_config}}

The keyed-args config an authenticated scheme carries — `Bearer(secret = "<ENV>")`
or `Signature(secret = "<ENV>", header = "<Header>", (timestamp = "<Header>",
tolerance = <seconds>)?)`. The checker validates which keys each scheme admits.

### scheme_arg {#rule-scheme_arg}

{{#grammar scheme_arg}}

One `key = value` pair in a [`scheme_config`](#rule-scheme_config); the value is a
string or integer literal (e.g. an integer `tolerance` in seconds), a
[`scheme_duration`](#rule-scheme_duration), or a bare identifier naming a variant
(`sameSite = Lax`).

### scheme_duration {#rule-scheme_duration}

{{#grammar scheme_duration}}

A duration in a scheme config, `<int>.<unit>` (`ttl = 12.hours`), the same literal the
expression grammar reads. Only `SignedCookie` takes one.

### by_clause {#rule-by_clause}

{{#grammar by_clause}}

`by <binder>: <Actor>` on a handler, after the return type and alongside `given`. The verified actor binds to
`<binder>`; its identity is
`<binder>.identity`. The **binder is optional**: `by <Actor>` verifies the
contract fail-closed but captures no identity (anonymous / verify-and-discard) —
the canonical form for an identity-less scheme like `Signature` (`by Webhook
(body: T)`). Omitting `by` entirely inherits the protocol's default actor — except
on HTTP, where `by` is required (`bynk.actor.missing_by_on_http`).

## Services & handlers

A `service` groups the handlers that respond to calls and external triggers.

### service_decl {#rule-service_decl}

{{#grammar service_decl}}

A service: a named group of handlers inside a context. The header may carry
service-level `by`/`given` **defaults**, after the protocol clause — the
ambient contract every handler inherits unless it declares its own. A handler's
own `by` (or `given`) overrides the default outright; it does not merge.

**Example.** The `Visitor` default is stated once; the second route overrides it.
```bynk
context notes

service api from http by Visitor {
	on GET("/ping") () -> Effect[HttpResult[String]] {
		Ok("pong")
	}

	on GET("/notes/:id") (id: String) -> Effect[HttpResult[String]] {
		NotFound
	}
}
```

**Static semantics.**
{{#grammar-semantics service_decl}}

### service_protocol {#rule-service_protocol}

{{#grammar service_protocol}}

The `from <protocol>` header clause: `from http`, `from cron`,
`from queue("<name>")`, `from websocket(in: I, out: O)` (binding the
inbound/outbound frame types), or `from Events(E)`,
optionally filtered by a structural [`event_pattern`](#rule-event_pattern)
and/or a [`schema_dispatch_clause`](#rule-schema_dispatch_clause).
Absent ⇒ a contract-mediated, `on call`-only service.

### event_pattern {#rule-event_pattern}

{{#grammar event_pattern}}

The structural delivery filter on a `from Events(E { field: value, .. })`
subscription header: on Workers the
publishing Worker evaluates it before sending, so an emission of `E` it
excludes is never sent to the subscriber, and on every target
the subscriber's own generated handler evaluates it again as a runtime guard
before running its body — the handler's parameter is not narrowed to the
matched values. A trailing `..` is required whenever any field is listed;
`from Events(E)` (no braces) is the unfiltered form.

### event_pattern_field {#rule-event_pattern_field}

{{#grammar event_pattern_field}}

One `name: value` entry in an [`event_pattern`](#rule-event_pattern).

### event_pattern_value {#rule-event_pattern_value}

{{#grammar event_pattern_value}}

The value a pattern field is matched against: an `Int`/`String`/`Bool`
literal, or a nullary sum-type variant reference, bare (`Domestic`) or
qualified (`Region.Domestic`). A variant that carries a payload is rejected
by the checker — no nested sub-patterns.

### schema_dispatch_clause {#rule-schema_dispatch_clause}

{{#grammar schema_dispatch_clause}}

`via schema(N)` on a `from Events(...)` subscription header, after the closing `)` — dispatch by the envelope's
`schemaVersion` rather than the payload, parallel to
[`event_pattern`](#rule-event_pattern) but independent of it (a service may
carry either, both, or neither). Nested inside the `Events` protocol arm, so
`via` on `http`/`cron`/`queue`/`websocket` is a syntax error, not a checker
diagnostic. It filters delivery as an `event_pattern` does: on Workers the
publisher evaluates it before sending, and it is one more
independently-evaluated guard inside the subscriber's own generated
handler — sibling subscribers with the same or overlapping `N` are not
diagnosed as ambiguous. `N`'s legality (a positive `Int` literal) is a
checker concern (`bynk.event.bad_schema_dispatch`), not a grammar one. The
argument is also an inclusive range (`via schema(2..4)`, `(2..)`, `(..4)`), the
same [`int_range`](#rule-int_range) a `match` pattern uses, or `_`, which matches every version.

**See also.** [Understand events](/book/concepts/events/understand-events/).

### cors_policy {#rule-cors_policy}

{{#grammar cors_policy}}

The optional cross-origin (CORS) policy of a `from http` service, in
header position before the handlers. `cors` is a contextual keyword (like
`store`/`key`), so it stays an ordinary identifier elsewhere.

**Example.**
```bynk
context api

service api from http {
	cors {
		origins: ["https://app.example.com"],
		credentials: false,
		maxAge: 1.hour,
	}

	on GET("/ping") () -> Effect[HttpResult[String]] by v: Visitor {
		Ok("pong")
	}
}
```

The checker validates the closed field set (`origins`/`headers`/`credentials`/
`maxAge`) and rejects `credentials: true` with the wildcard origin `["*"]`
([§5.7.1](/reference/spec/static-semantics/#cors)). `Access-Control-Allow-Methods` is
derived from the routes, not declared.

### cors_field {#rule-cors_field}

{{#grammar cors_field}}

One `name: value` field inside a `cors { }` policy.

### security_policy {#rule-security_policy}

{{#grammar security_policy}}

The optional security-headers policy of a `from http` service, in header
position beside `cors`. `security` is a contextual keyword, so it stays an
ordinary identifier elsewhere.

**Example.**
```bynk
context api

service api from http {
	security {
		hsts: 180.days,
		nosniff: true,
	}

	on GET("/ping") () -> Effect[HttpResult[String]] by v: Visitor {
		Ok("pong")
	}
}
```

`X-Content-Type-Options: nosniff` is stamped by default on every response;
`hsts` opts in to `Strict-Transport-Security`. The checker validates the closed
field set (`hsts`/`nosniff`) and requires the section be on a `from http` service
([§5.7.3](/reference/spec/static-semantics/#security)).

### security_field {#rule-security_field}

{{#grammar security_field}}

One `name: value` field inside a `security { }` policy.

### limits_policy {#rule-limits_policy}

{{#grammar limits_policy}}

The optional request-limits policy of a `from http` service, in header
position beside `cors` and `security`. `limits` is a contextual keyword, so it
stays an ordinary identifier elsewhere.

**Example.**
```bynk
context api

service api from http {
	limits {
		maxBody: 1_048_576,
	}

	on GET("/ping") () -> Effect[HttpResult[String]] by v: Visitor {
		Ok("pong")
	}
}
```

The checker validates the closed field set and requires the section be on a
`from http` service.

### limits_field {#rule-limits_field}

{{#grammar limits_field}}

One `name: value` field inside a `limits { }` policy.

### json_policy {#rule-json_policy}

{{#grammar json_policy}}

The optional response-JSON policy of a `from http` service, in header
position after `limits`. `json` is a contextual keyword, so it stays an ordinary
identifier elsewhere.

**Example.**
```bynk
context api

service api from http {
	json {
		options: plain,
	}

	on GET("/ping") () -> Effect[HttpResult[Option[String]]] by v: Visitor {
		Ok(None)
	}
}
```

The checker validates the closed field set (`options`: `tagged` or `plain`) and
requires the section be on a `from http` service.

### json_field {#rule-json_field}

{{#grammar json_field}}

One `name: value` field inside a `json { }` policy.

### errors_policy {#rule-errors_policy}

{{#grammar errors_policy}}

The optional error-body policy of a `from http` service, in header
position after `json`. `errors` is a contextual keyword, so it stays an ordinary
identifier elsewhere.

**Example.**
```bynk
context api

service api from http {
	errors {
		format: problem,
	}

	on GET("/ping") () -> Effect[HttpResult[String]] by v: Visitor {
		Conflict("busy")
	}
}
```

The checker validates the closed field set (`format`: `bynk` or `problem`) and
requires the section be on a `from http` service.

### errors_field {#rule-errors_field}

{{#grammar errors_field}}

One `name: value` field inside an `errors { }` policy.

### delivery_policy {#rule-delivery_policy}

{{#grammar delivery_policy}}

The optional delivery policy of a `from queue` service, in header
position after `json`. `delivery` is a contextual keyword, so it stays an
ordinary identifier elsewhere.

**Example.**
```bynk
context mail

type EmailJob = {
	to: String,
}

service outbox from queue("outbound-email") {
	delivery {
		retries: 5,
		retryDelay: 30.seconds,
		deadLetter: "outbound-email-dlq",
	}

	on message(job: EmailJob) -> Effect[QueueResult] by Producer {
		Ack
	}
}
```

The checker validates the closed key set, the value ranges and that the section
is on a `from queue` service.

### delivery_field {#rule-delivery_field}

{{#grammar delivery_field}}

One `name: value` field inside a `delivery { }` policy.

### fallback_policy {#rule-fallback_policy}

{{#grammar fallback_policy}}

The optional fallback of a `from email` service, in header position after
`delivery`. `fallback` is a contextual keyword, so it stays an ordinary identifier
elsewhere.

**Example.**
```bynk,allow=bynk.email
context shop.support

consumes bynk.cloudflare { InboundEmail, EmailVerdict }

service support from email("support@shop.example") {
	fallback {
		forward: "ops@shop.example",
	}

	on message(mail: InboundEmail) -> Effect[EmailVerdict] by Sender {
		Accept
	}
}
```

The checker validates the closed key set (`forward`), that its value is an address and
that the section is on a `from email` service. Experimental behind `bynk.email`, as the
service is.

### fallback_field {#rule-fallback_field}

{{#grammar fallback_field}}

One `name: value` field inside a `fallback { }` policy.

### handler {#rule-handler}

{{#grammar handler}}

A handler: a call, HTTP, cron, queue, WebSocket (`on open`/`on close`, with
`on message` shared with the queue form), or Events (`on event`) entry point.

**Static semantics.**
{{#grammar-semantics handler}}

### call_handler {#rule-call_handler}

{{#grammar call_handler}}

`on call` — an in-process entry point, callable across contexts. The
operation name applies to agents only; a service's `on call` takes no name.

### http_handler {#rule-http_handler}

{{#grammar http_handler}}

`from http` — an HTTP route handler returning `Effect[HttpResult[T]]`.

**Static semantics.**
{{#grammar-semantics http_handler}}

**See also.** [HTTP](/reference/http/) · [Handle an HTTP request](/book/guides/entry-points/http/).

### rejected_handler {#rule-rejected_handler}

{{#grammar rejected_handler}}

`from http` — renders the router's own rejections (`400`, `405`, `413`, `415`) in
the service's shape, as a `RawError` of the rejection's status.

**Static semantics.**
{{#grammar-semantics rejected_handler}}

**See also.** [Rendering rejections](/reference/http/#rendering-rejections).

### http_method {#rule-http_method}

{{#grammar http_method}}

The HTTP methods a route may handle.

**Static semantics.**
{{#grammar-semantics http_method}}

### cron_handler {#rule-cron_handler}

{{#grammar cron_handler}}

`from cron` — a scheduled handler returning `Effect[Result[(), E]]`.

**Static semantics.**
{{#grammar-semantics cron_handler}}

**See also.** [Cron](/reference/cron/) · [Run a task on a schedule](/book/guides/entry-points/cron/).

### queue_handler {#rule-queue_handler}

{{#grammar queue_handler}}

`from queue` — a queue-message handler returning `Effect[Result[(), E]]`.

**Static semantics.**
{{#grammar-semantics queue_handler}}

**See also.** [Queue](/reference/queue/) · [Process a queued message](/book/guides/entry-points/queue/).

### batch_handler {#rule-batch_handler}

{{#grammar batch_handler}}

`from queue` — `on batch(items: List[Queued[T]])`, a handler taking the whole
decoded batch and returning `Effect[BatchResult]`.

### trace_handler {#rule-trace_handler}

{{#grammar trace_handler}}

`from tail` — `on trace(events: List[TraceEvent])`, the handler of a Tail Worker
consumer, returning `Effect[()]`. Experimental behind `bynk.tail`.

### timer_handler {#rule-timer_handler}

{{#grammar timer_handler}}

`on timer` — work an agent instance schedules for itself. The handler returns
`Effect[()]`, and only the runtime runs it. Agents only. Experimental behind
`bynk.agent.timers`. See [Timers](/reference/agents/#timers).

**Static semantics.**
{{#grammar-semantics timer_handler}}

### ws_open_handler {#rule-ws_open_handler}

{{#grammar ws_open_handler}}

`from websocket` — the upgrade handshake. Exactly one per service; it
names its actor with `by` and receives an owned `connection: Connection[out]` it
must dispose. The inbound-frame handler reuses the `on message` (queue) form.

### ws_close_handler {#rule-ws_close_handler}

{{#grammar ws_close_handler}}

`from websocket` — fires when the connection ends; disposes the stored
connection.

**See also.** [WebSocket](/reference/websocket/) · [Handle a WebSocket connection](/book/guides/entry-points/websocket/).

### event_handler {#rule-event_handler}

{{#grammar event_handler}}

`from Events(E)` — a subscriber's one handler,
`on event(e: E) -> Effect[()]`. Same generic shape as every other handler
form (params/`by`/`given`/body all uniform); the checker verifies the
parameter's type against the header's event type.

**See also.** [Understand events](/book/concepts/events/understand-events/).

## Agents

An `agent` is a keyed, stateful entity: its state lives in `store` fields that
handlers read by name and write with `:=`.

### agent_decl {#rule-agent_decl}

{{#grammar agent_decl}}

An agent: a key, `store` fields, and handlers that read and write them (writes
commit atomically at handler end).

**Example.**
```bynk
context counters

type CounterId = opaque String

agent Counter {
	key id: CounterId

	store count: Cell[Int]

	on call current() -> Effect[Int] {
		count
	}

	on call increment() -> Effect[Int] {
		let next = count + 1
		count := next
		next
	}
}
```

**Static semantics.**
{{#grammar-semantics agent_decl}}

**See also.** [Agents](/reference/agents/) · [Build a stateful agent](/book/guides/agents-and-state/stateful-agent/) · [The agent model](/book/concepts/agents-and-state/the-agent-model/).

### key_decl {#rule-key_decl}

{{#grammar key_decl}}

The agent's identity: a key field whose value names an instance.

### store_field {#rule-store_field}

{{#grammar store_field}}

A `store` field: `store <name>: <Kind>[…] [@annotations] [replaces <old>] [= <init>]`
— an access-pattern slot of a declared storage kind. `replaces <old>` renames a `Cell` field from `<old>`. `store` is a contextual
keyword (also a valid identifier elsewhere). It is the agent's sole state surface; there is no `state { }` block.

> **`Cell`, `Map`, `Set`, `Cache`, and `Log` are functional.** A `Cell[T]`
> reads by bare name (implicit deref) and writes with `:=`; a `Map[K, V]` is a storage map with effectful entry methods (`put`/`get`/`update`/
> `upsert`/`remove`/`contains`/`size`); a `Set[T]` is a storage
> set with effectful membership methods (`add`/`remove`/`contains`/`size`); a
> `Cache[K, V]` is a `Map` with per-entry TTL expiry, requiring
> `@ttl(<duration>)` and `given Clock` on its handlers (eviction reads the clock);
> a `Log[T]` is an append-only, time-indexed sequence whose
> `append` stamps `Clock.now()` (`given Clock`) and whose reads are lazy `Query[T]`
> time-window builders (`since`/`before`/`between`/`recent`/`reversed`), with an
> optional `@retain(<duration>)`. All write ops are awaited with `<-` and commit
> atomically at handler end with the invariant gate. The storage-kind
> **catalogue is closed at these five** — there is no `Queue` storage kind: a queue
> is a delivery concern reached through the `from queue` protocol, not agent state.

### store_kind {#rule-store_kind}

{{#grammar store_kind}}

A storage kind applied to its element type(s): `Cell[Int]`, `Map[K, V]`. The head
is the kind name; the checker restricts it to the storage-kind catalogue.

### store_annotation {#rule-store_annotation}

{{#grammar store_annotation}}

A storage-field annotation: `@<name>` or `@<name>(<args>)`,
between the kind and the initialiser — `@ttl(5.minutes)`, `@indexed(by: orderId)`.
The name is matched against the closed registry (`@indexed`/`@ttl`/`@retain`/
`@bounded`); an unknown name, a wrong-kind use, or an annotation that the field's kind does not accept is a checker diagnostic.

### annotation_arg {#rule-annotation_arg}

{{#grammar annotation_arg}}

One annotation argument: an optional `label:` then a value expression — `by: id`
(labelled, as in `@indexed`) or `5.minutes` (positional, as in `@ttl`). Arguments
are compile-time metadata, restricted to literals (and the `@indexed` field-name
labels) by the checker.

### invariant_decl {#rule-invariant_decl}

{{#grammar invariant_decl}}

An agent invariant: `invariant <name>: <predicate>`. A universally-quantified,
pure `Bool` predicate over the agent's `store` fields, runtime-checked at each
commit boundary. Invariants form a phase between the `store` fields and the
handlers.

**See also.** [Agent invariants](/reference/agent-invariants/).

### transition_decl {#rule-transition_decl}

{{#grammar transition_decl}}

An agent step invariant: `transition <name>: <predicate over old/new>`. A pure
`Bool` predicate over the `old`/`new` committed-state pair, runtime-checked at the
commit boundary (from the second commit onward). Transitions sit in the same phase
as invariants, between the `store` fields and the handlers.

**See also.** [Step invariants](/reference/agent-invariants/#step-invariants).

### migrate_decl {#rule-migrate_decl}

{{#grammar migrate_decl}}

An agent migration step: `migrate from N (old: T) { … }`. Carries a stored record
from schema version `N` to the agent's current shape when it next loads. `old`
names a record type declaring the version-`N` fields the step reads; the body
assigns current fields with `:=`, binds locals with `let`, and discards fields with
`drop`. Steps sit in the same phase as invariants.

**See also.** [Migrations](/reference/agents/#migrations).

### removed_agent_decl {#rule-removed_agent_decl}

{{#grammar removed_agent_decl}}

`removed agent <Name>` — a context item declaring that the agent class `Name` is
gone: its stored data is deleted at the next deploy, after a named confirmation.
`agent New replaces Old` (an optional `replaces` after an agent's name) is the
rename counterpart.

**See also.** [Renaming and removing an agent](/reference/agents/#renaming-and-removing-an-agent).

### migrate_drop {#rule-migrate_drop}

{{#grammar migrate_drop}}

`drop <field>` inside a `migrate` step: discards that stored field's value on
purpose.

## Expressions

Bynk is expression-oriented: a block's value is its final expression. Operators
follow the usual precedence (see [Operators & built-ins](/reference/operators/)).

### expression {#rule-_expression}

{{#grammar _expression}}

Any expression: control flow, refinement checks, operators, or a primary.

### primary {#rule-_primary}

{{#grammar _primary}}

The atomic and postfix expressions: literals, names, calls, field and method
access, constructors, and parenthesised expressions.

### if_expr {#rule-if_expr}

{{#grammar if_expr}}

A conditional expression; both branches must have the same type.

**Static semantics.**
{{#grammar-semantics if_expr}}

### match_expr {#rule-match_expr}

{{#grammar match_expr}}

Pattern-matches a value against variants; must be exhaustive.

**Example.**
```bynk,fragment
match s {
  Pending => "awaiting shipment"
  Shipped(tracking: t) => t
  Cancelled(reason: r) => r
}
```

**Static semantics.**
{{#grammar-semantics match_expr}}

**See also.** [Pattern-match with `match`](/book/guides/type-system/match/).

### is_expr {#rule-is_expr}

{{#grammar is_expr}}

A refinement/variant check that also narrows the value's type in the `true`
branch. A variant pattern's **nested payload patterns are structural tests too**:
`r is Rejected(RefinementViolation(_))` tests the outer tag *and* the inner one,
the same tests a `match` arm applies. A payload bound to a plain name (`is Ok(x)`)
or a wildcard (`is Ok(_)`) adds no nested test — it only narrows.

**Static semantics.**
{{#grammar-semantics is_expr}}

**See also.** [Narrow and bind with `is`](/book/guides/type-system/narrow-with-is/).

### binary_expr {#rule-binary_expr}

{{#grammar binary_expr}}

The binary operators, in precedence order from `||` to `*`/`/`.

**Static semantics.**
{{#grammar-semantics binary_expr}}

**See also.** [Operators & built-ins](/reference/operators/).

### unary_expr {#rule-unary_expr}

{{#grammar unary_expr}}

Logical negation `!` and numeric negation `-`.

### method_call {#rule-method_call}

{{#grammar method_call}}

Calls a method on a value: `receiver.method(args)`.

**Static semantics.**
{{#grammar-semantics method_call}}

### field_access {#rule-field_access}

{{#grammar field_access}}

Reads a field of a record or agent state: `value.field`.

**Static semantics.**
{{#grammar-semantics field_access}}

### call {#rule-call}

{{#grammar call}}

Calls a function or constructs a variant: `name(args)`. A call to a commons
function with capability parameters ends its arguments with their bindings,
`name(args, given Store = Sessions)` (experimental).

**Static semantics.**
{{#grammar-semantics call}}

### _call_arguments {#rule-_call_arguments}

{{#grammar _call_arguments}}

A call's arguments, then its capability bindings: `f(x, y)`, `f(x, given S = A)`,
`f(given S = A)`.

### capability_bindings {#rule-capability_bindings}

{{#grammar capability_bindings}}

The bindings after a call's ordinary arguments, behind `given`. No trailing comma
follows the last.

### capability_binding {#rule-capability_binding}

{{#grammar capability_binding}}

One binding, `Parameter = Capability`: the callee's capability parameter, and a
capability in the caller's own `given` of the parameter's kind.

### record_construction {#rule-record_construction}

{{#grammar record_construction}}

Builds a record value: `Type { field: value, … }`.

**Static semantics.**
{{#grammar-semantics record_construction}}

### field_init {#rule-field_init}

{{#grammar field_init}}

One field in a record construction: `name: value`, or shorthand `name`.

### record_spread {#rule-record_spread}

{{#grammar record_spread}}

Builds a record from an existing one, overriding some fields: `{ ...base, field:
value }`.

**Static semantics.**
{{#grammar-semantics record_spread}}

### question_expr {#rule-question_expr}

{{#grammar question_expr}}

The `?` operator: unwraps a `Result`, propagating the error on failure.

**Static semantics.**
{{#grammar-semantics question_expr}}

**See also.** [Work with `Result` and optional values](/book/guides/type-system/result-and-optionals/).

### ok_expr {#rule-ok_expr}

{{#grammar ok_expr}}

The `Ok` constructor of `Result` (or `HttpResult`).

**Static semantics.**
{{#grammar-semantics ok_expr}}

### err_expr {#rule-err_expr}

{{#grammar err_expr}}

The `Err` constructor of `Result`.

**Static semantics.**
{{#grammar-semantics err_expr}}

### some_expr {#rule-some_expr}

{{#grammar some_expr}}

The `Some` constructor of `Option`.

**Static semantics.**
{{#grammar-semantics some_expr}}

### none_expr {#rule-none_expr}

{{#grammar none_expr}}

The `None` constructor of `Option`.

**Static semantics.**
{{#grammar-semantics none_expr}}

### effect_pure_expr {#rule-effect_pure_expr}

{{#grammar effect_pure_expr}}

`Effect.pure(x)` — lifts a pure value into an `Effect`.

### val_expr {#rule-val_expr}

{{#grammar val_expr}}

`Val[T]` — fabricates a valid inhabitant of type `T` (drawn from its refinement
domain), optionally pinned to a specific value with `Val[T](v)`. Valid only in
test bodies. Replaces the retired `Mock[T]`.

**Static semantics.**
{{#grammar-semantics val_expr}}

**See also.** [Write tests](/book/guides/testing/write-tests/).

### val_arg {#rule-val_arg}

{{#grammar val_arg}}

The pin arguments to a `Val[T]`: positional values or a record of field pins.

### wire_expr {#rule-wire_expr}

{{#grammar wire_expr}}

`Wire(<String>)` — a raw, pre-validation argument to a `system`-tier service
address (testing-the-boundary). The inner `String` is the wire form the boundary
receives *unvalidated* — a body's JSON text or a path segment — so a `case` can
drive the router with input the type system forbids and observe the rejection.
Valid only as a service-address argument in a `system`-tier `case`; the router
validates it, so no refined value is ever minted from a `Wire`.

### lambda_expr {#rule-lambda_expr}

{{#grammar lambda_expr}}

A lambda: `(o) => o.paid`, `(acc, t) => acc + t`, `() => 0`, or with a
block body `(o) => { … }`. Always parenthesised; `=>` is the **value** arrow
(shared with `match` arms), `->` stays the type arrow. Parameter annotations
are optional where an expected function type supplies them — and required
otherwise. A lambda may close over and call a `given` capability; its
effectfulness is read off its body (an effect operation makes it effectful,
wrapping the result in `Effect`).

**Static semantics.**
{{#grammar-semantics lambda_expr}}

### lambda_param {#rule-lambda_param}

{{#grammar lambda_param}}

One lambda parameter: a name with an optional type annotation, or an
irrefutable [`record_pattern`](#rule-record_pattern) in the name's place,
`(Item { qty, .. }) => qty`. A pattern parameter takes no annotation.

The name may also be `_`: a parameter that binds nothing, as in a
pattern: `r.mapErr((_) => 0)`, `(a, _) => a`, `(_: Int) => 1`. It takes its
type from the expected function type like a named parameter, `_` may repeat in
one list, and the body cannot refer to it (`_` is not an expression). `_reason`
is still an ordinary identifier lexed after `_`, so it is not a parameter name.

**Static semantics.**
{{#grammar-semantics lambda_param}}

### lambda_record_pattern {#rule-_lambda_record_pattern}

{{#grammar _lambda_record_pattern}}

The record pattern a [`lambda_param`](#rule-lambda_param) admits: the type name,
fields, and the required trailing `..` of a [`record_pattern`](#rule-record_pattern),
with each field restricted to the forms that cannot fail.

### lambda_record_field {#rule-_lambda_record_field}

{{#grammar _lambda_record_field}}

A field of a lambda parameter's record pattern: a bare name, `name: binding`,
`name: _`, or a nested [lambda record pattern](#rule-_lambda_record_pattern). The
grammar cannot see capitalisation, so a field naming a variant (`status: Paid`)
parses here and is refused by the compiler
(`bynk.parse.lambda_pattern_refutable`).

### list_literal {#rule-list_literal}

{{#grammar list_literal}}

A `List` literal: `[1, 2, 3]`, with an optional trailing comma. A
*leading* `[` only — type application (`name[T](…)`) stays a postfix form on
a callee identifier, and its `[` must sit on the same line as the callee.
Elements check against the expected element type when one is supplied; an
empty `[]` needs an expected type to infer its element type from.

**Static semantics.**
{{#grammar-semantics list_literal}}

### paren_expr {#rule-paren_expr}

{{#grammar paren_expr}}

A parenthesised expression, for grouping.

### self_expr {#rule-self_expr}

{{#grammar self_expr}}

`self` — the receiver inside a method or agent handler.

**Static semantics.**
{{#grammar-semantics self_expr}}

## Patterns & matching

The patterns used in `match` arms and `is` checks.

### match_arm {#rule-match_arm}

{{#grammar match_arm}}

One arm of a `match`: a pattern, an optional `if` guard over the pattern's
bindings, `=>`, and a result expression. A guarded arm never satisfies
exhaustiveness (its guard may fail at runtime). `refined_pattern` is
admitted only here — a match arm's top-level pattern — not through `pattern`
generally, so it is never reachable from `is` or from a nested payload
position; a match arm's pattern is always followed by a fixed terminator
(`if`/`=>`), unlike an expression position, where `refinement`'s own
`&&`-joined predicate list would be ambiguous with the surrounding grammar.

**Static semantics.**
{{#grammar-semantics match_arm}}

**See also.** [Pattern-match with `match`](/book/guides/type-system/match/).

### pattern {#rule-_pattern}

{{#grammar _pattern}}

A pattern: a wildcard, a literal, an integer range, a binding, a variant pattern, a record or
list pattern, an or-pattern, or a parenthesized pattern. A lowercase-led identifier is a
binding (it matches anything and binds the value); an uppercase-led one is a
nullary variant — in the concrete grammar both parse as `variant_pattern`.

### variant_pattern {#rule-variant_pattern}

{{#grammar variant_pattern}}

Matches a sum-type variant, optionally binding its payload fields. The
payload list's `(` must sit on the same line as the variant name, as a call's
does, in every pattern position: a `(` that opens a new line is not part of
the pattern. So `expect r is None` above a `()` line is a nullary pattern and
a unit, not `None()`, and a match arm's `Settled` above `(amount) =>` is a
parse error.

**Static semantics.**
{{#grammar-semantics variant_pattern}}

### wildcard_pattern {#rule-wildcard_pattern}

{{#grammar wildcard_pattern}}

`_` — matches anything, binding nothing.

### literal_pattern {#rule-literal_pattern}

{{#grammar literal_pattern}}

Matches a primitive scrutinee (`Int`/`String`/`Bool`/`Decimal`, or a refinement
over one) by value equality — an integer (optionally negated), a string, a
boolean, or a `Decimal` literal (`20.0d`, `-1.5d`), which matches by value at any
scale. A literal-pattern `match` needs a wildcard `_` arm to be exhaustive, except
over `Bool`, which is complete once both `true` and `false` appear. A `Float`
literal parses so that the checker can say why it is refused
([`bynk.types.float_literal_pattern`](/reference/diagnostics/bynk.types.float_literal_pattern/)).

### or_pattern {#rule-or_pattern}

{{#grammar or_pattern}}

`p₁ | p₂` — matches if either alternative matches, left-associative
(`p₁ | p₂ | p₃` is `(p₁ | p₂) | p₃`). Every alternative must bind the same
set of names, a name shared across alternatives must have the same type
(including refinement) in each, and every alternative must match the same
value type. `|` is a pattern-position operator only, distinct from boolean
`||`.

**Static semantics.**
{{#grammar-semantics or_pattern}}

**See also.** [Pattern-match with `match`](/book/guides/type-system/match/).

### as_pattern {#rule-as_pattern}

{{#grammar as_pattern}}

`pattern as name` — binds `name` to the whole value the pattern matched,
at the pattern's type: `Some(Order { status: Paid, .. } as paid)`. It never
changes what the pattern matches, so exhaustiveness is unchanged. `as` binds
tighter than `|`: `A | B as x` is `A | (B as x)`, and `(A | B) as x` binds either
alternative. `_ as x` is [`bynk.match.as_on_wildcard`](/reference/diagnostics/bynk.match.as_on_wildcard/),
a warning.

**Static semantics.**
{{#grammar-semantics as_pattern}}

**See also.** [Pattern-match with `match`](/book/guides/type-system/match/).

### paren_pattern {#rule-paren_pattern}

{{#grammar paren_pattern}}

Parentheses around a pattern — transparent grouping, most useful around an
or-pattern for readability (`is (Held(...) | Confirmed(...))`). Optional:
`is` already parses one whole pattern, `|`-chain included, without them.
Never admits a `refined_pattern` inside — see below.

### record_pattern {#rule-record_pattern}

{{#grammar record_pattern}}

`TypeName { f1, f2: pattern, .. }` — matches a
record by its fields. The type name is required; a bare field binds it to a local
of the same name, `f: p` matches it against a sub-pattern. Always open: the
trailing `..` is required (`bynk.parse.record_pattern_without_rest`), so adding a
field to a record never breaks a pattern. After `is` it must be parenthesised
(`bynk.parse.record_pattern_in_is_unparenthesised`). See
[Match on a record's fields](/book/guides/type-system/match-on-a-records-fields/).

### list_pattern {#rule-list_pattern}

{{#grammar list_pattern}}

`[]`, `[p₁, …, pₙ]`, `[p₁, …, pₙ, ..]` and `[p₁, …, pₙ, ..rest]` — matches a `List` by its length and elements. The
[`list_rest`](#rule-list_rest) is last, and an element is any pattern. A `[`
begins no other pattern, so a list pattern needs no parentheses after `is`. See
[Match on a list's shape](/book/guides/type-system/match-on-a-lists-shape/).

**Static semantics.**
{{#grammar-semantics list_pattern}}

### list_rest {#rule-list_rest}

{{#grammar list_rest}}

The `..` that ends a [`list_pattern`](#rule-list_pattern), with the optional
name that binds the remaining elements (`..rest`). After `..`, a lowercase name
or nothing makes a rest marker (a capitalised name is reserved); an integer
makes the bound of a [range pattern](#rule-int_range) instead (`[..9]`). Anything
after the rest is `bynk.parse.list_rest_not_last`.

### int_range {#rule-int_range}

{{#grammar int_range}}

`lo..hi`, `lo..` and `..hi` — an inclusive
integer range, each bound an optionally negative number literal. A pattern in a
`match` arm, a list element, a variant payload or a `let`, and the argument of
`via schema(...)` ([`schema_dispatch_clause`](#rule-schema_dispatch_clause)). A
bare `..` is never a range. The tree-sitter grammar does not admit a range
directly after `is`, which the checker rejects anyway
(`bynk.types.is_range_pattern`). See
[Match on a range of numbers](/book/guides/type-system/match-on-a-range-of-numbers/).

**Static semantics.**
{{#grammar-semantics int_range}}

### record_pattern_field {#rule-record_pattern_field}

{{#grammar record_pattern_field}}

One field of a [`record_pattern`](#rule-record_pattern): a bare name, or
`name: pattern`.

### refined_pattern {#rule-refined_pattern}

{{#grammar refined_pattern}}

`p 'where' predicate` — a runtime guard on a pattern, reusing the
closed refinement-predicate catalogue a `type X = Base where P` declaration
uses ([`refinement`](#rule-refinement)). v1 admits only `_ where predicate` —
the compiler rejects any other inner form (`bynk.parse.refined_pattern_inner`).
Admitted only against a literal-kind scrutinee (`Int`/`String`); a guard, not
a narrowing — matching a refined arm does not change any static type. Like an
`if` guard, a refined arm alone is never exhaustive, and it is `match`-only —
one on the right of `is` is rejected (`bynk.types.is_refined_pattern`).
Composes with an or-pattern only as the whole thing's outer wrapper —
`(p₁ | p₂) where predicate` refines the alternation as a unit — never as one
alternative among others (`match_arm`'s pattern field is a single
`choice($._pattern, $.refined_pattern)`, not a repetition, so a refined
pattern can never appear as one `|`-separated alternative alongside others).

**See also.** [Pattern-match with `match`](/book/guides/type-system/match/).

### pattern_binding {#rule-_pattern_binding}

{{#grammar _pattern_binding}}

A binding within a variant pattern: a named binding, or a full sub-pattern
matched against the payload field. A lowercase-led identifier binds the field, an
uppercase-led one discriminates a nested nullary variant (`Err(PollClosed)`), `_`
ignores it, and a nested variant recurses (`Some(Ok(x))`).

### named_binding {#rule-named_binding}

{{#grammar named_binding}}

Binds a payload field by name, matching it against a sub-pattern: `field: name`
(or `field: _` to ignore).

## Statements

A block is a sequence of statements ending in an optional value expression.

### block {#rule-block}

{{#grammar block}}

A braced sequence of statements with an optional trailing expression, which is
the block's value.

### statement {#rule-_statement}

{{#grammar _statement}}

A statement: a `let`, an effectful `let`, a `let … else`, a `:=` store write, an
async send, or an assertion.

### let_stmt {#rule-let_stmt}

{{#grammar let_stmt}}

Binds a pure value: `let name = expr`.

**Static semantics.**
{{#grammar-semantics let_stmt}}

### effect_let_stmt {#rule-effect_let_stmt}

{{#grammar effect_let_stmt}}

Binds the result of an effect: `let name <- effect`. In a test `case` body it may
carry a trailing [`call_site_actor`](#rule-call_site_actor) clause naming the
principal the case acts as when the effect drives a service handler.

**Static semantics.**
{{#grammar-semantics effect_let_stmt}}

### call_site_actor {#rule-call_site_actor}

{{#grammar call_site_actor}}

The test-body `by <Actor>(<identity>)` clause: names the actor a `case`
acts as when it drives a service handler, and supplies the identity value. Written
`by User("bob")` for an identity-carrying actor, or `by Visitor` (no argument) for
a unit-identity actor. It trails an effect-let's value, or sits between a fault
claim's call and `faults` ([`faults_expr`](#rule-faults_expr)). Distinct
from [`by_clause`](#rule-by_clause), the handler
form, which binds an actor and admits a sum but carries no identity argument.

### let_else_stmt {#rule-let_else_stmt}

{{#grammar let_else_stmt}}

Matches a value against a pattern, binding its names for the rest of the block,
with a fallback for the values it does not match: `let Ok(x) = r else { … }`, or
`let Ok(x) <- effect else { … }` for an effect's result. The `else` is
what the enclosing block produces instead of its remaining statements, so it has
that block's type. It is a [`block`](#rule-block) or a
[`let_else_match`](#rule-let_else_match).

The `else` may be omitted when the pattern is an irrefutable
[`record_pattern`](#rule-record_pattern): `let Item { sku, qty, .. } = item`
binds `sku` and `qty` for the rest of the block, and `<-` works the same way. A
record pattern with a refutable field (`status: Paid`) still needs its `else`
(`bynk.parse.let_pattern_without_else`). See
[Destructure a record with `let`](/book/guides/type-system/destructure-a-record-with-let/).

**Static semantics.**
{{#grammar-semantics let_else_stmt}}

### let_else_match {#rule-let_else_match}

{{#grammar let_else_match}}

The `else match { arms }` form of a `let … else`: [`match_arm`](#rule-match_arm)s
over the values the `let` pattern does not cover, so an arm can bind them
(`Err(why) => …`).

### let_pattern {#rule-_let_pattern}

{{#grammar _let_pattern}}

The patterns that may follow `let` in a `let … else`: a literal, a parenthesised
pattern, or a variant written with a payload or a qualifier. A bare name after
`let` is always a binding, so a nullary variant is written `Status.Done` or
`(Done)`. A [`record_pattern`](#rule-record_pattern) (`Item { sku, .. }`) also
opens a `let` pattern: a capitalised name followed by `{`. So does a
[`list_pattern`](#rule-list_pattern) (`[head, ..]`), which begins with `[`, and an
[`int_range`](#rule-int_range) (`0..9`, `..9`).

### let_variant_pattern {#rule-_let_variant_pattern}

{{#grammar _let_variant_pattern}}

A [`variant_pattern`](#rule-variant_pattern) that cannot be mistaken for a
binding name: qualified (`Status.Done`, `Status.Shipped(at)`) or with a payload
(`Ok(x)`, `Shipped(at)`).

### let_or_pattern {#rule-_let_or_pattern}

{{#grammar _let_or_pattern}}

An [`or_pattern`](#rule-or_pattern) after `let`, whose first alternative opens as
a [`let_pattern`](#rule-_let_pattern): `let Ok(x) | Err(x) = r else { … }`.

### let_as_pattern {#rule-_let_as_pattern}

{{#grammar _let_as_pattern}}

An [`as_pattern`](#rule-as_pattern) after `let`, whose pattern opens as a
[`let_pattern`](#rule-_let_pattern): `let [first, ..] as all = xs else { … }`.

### lambda_as_pattern {#rule-_lambda_as_pattern}

{{#grammar _lambda_as_pattern}}

An [`as_pattern`](#rule-as_pattern) as a lambda parameter, over the irrefutable record
pattern a parameter admits: `(Item { sku, .. } as item) => …`.

### is_pattern {#rule-_is_pattern}

{{#grammar _is_pattern}}

The pattern after `is`: a [`pattern`](#rule-_pattern) without a
[`record_pattern`](#rule-record_pattern) at its tail, at the top level or as an
or-alternative, because there the `{` would also open the `if`'s block. A record
pattern is written in parentheses (`x is (T { f, .. })`) or nested in a variant
payload.

### is_base_pattern {#rule-_is_base_pattern}

{{#grammar _is_base_pattern}}

The single patterns an [`is_pattern`](#rule-_is_pattern) is built from.

### is_as_pattern {#rule-_is_as_pattern}

{{#grammar _is_as_pattern}}

An [`as_pattern`](#rule-as_pattern) after `is`, over an
[`is_base_pattern`](#rule-_is_base_pattern): `x is Shipped(at) as s`. A record
pattern keeps its parentheses, `x is (T { f, .. } as t)`.

### is_or_pattern {#rule-_is_or_pattern}

{{#grammar _is_or_pattern}}

An [`or_pattern`](#rule-or_pattern) after `is`, whose alternatives are
[`is_base_pattern`](#rule-_is_base_pattern)s.

### let_paren_record_pattern {#rule-_let_paren_record_pattern}

{{#grammar _let_paren_record_pattern}}

A [`record_pattern`](#rule-record_pattern) in parentheses after `let`
(`let (Item { sku, .. }) = item`). The parentheses are redundant and the
formatter drops them.

### do_stmt {#rule-do_stmt}

{{#grammar do_stmt}}

Performs an effect as a statement: `do effect`. The
binder-free spelling of `let _ <- effect` — the effect runs and joins the
handler, its result discarded. Legal only in an effectful body; the operand
must be an `Effect[T]` whose `T` is not a `Result`. To await and discard a
`Result`, write `let _ <- effect`, so dropping an `Err` stays visible.

**Static semantics.**
{{#grammar-semantics do_stmt}}

### assign_stmt {#rule-assign_stmt}

{{#grammar assign_stmt}}

`name := expr` — a `Cell` store write. The unconditional
write form; `.update(fn)` is the read-modify-write form.

### advance_stmt {#rule-advance_stmt}

{{#grammar advance_stmt}}

`advance Clock by <Duration>` moves the test case's harness clock
forward. `advance` is contextual: it opens a statement only before
`<Cap> by`. See [Time in tests](/reference/testing/#time-in-tests).

**Static semantics.**
{{#grammar-semantics advance_stmt}}

### seed_stmt {#rule-seed_stmt}

{{#grammar seed_stmt}}

`seed <instance> raw <json>` and `seed <instance> at <N> { field: value, … }` write an
agent instance's stored record before the test case first touches it. `seed`, `raw` and `at` are
contextual: `seed` opens a statement only before an identifier. See
[Seeding an agent's stored record](/reference/testing/#seeding-agent-state).

**Static semantics.**
{{#grammar-semantics seed_stmt}}

### fire_stmt {#rule-fire_stmt}

{{#grammar fire_stmt}}

`fire <instance>.<timer>(<payload>)` runs an agent's timer now, in a test case. `fire`
is contextual: it opens a statement only before an identifier. See
[Testing an agent's timers](/reference/testing/#testing-timers).

**Static semantics.**
{{#grammar-semantics fire_stmt}}

### anon_record {#rule-anon_record}

{{#grammar anon_record}}

`{ field: value, … }` is an anonymous record: it names no type, so the compiler's parser reads
it only where a typed `seed … at N { … }` expects a value, and the lock's structural type for that
version says what it is. Anywhere else it is `bynk.parse.expected_expression`. Every field
is written in full. See [Seeding an agent's stored record](/reference/testing/#seeding-agent-state).

**Static semantics.**
{{#grammar-semantics anon_record}}

### anon_field {#rule-anon_field}

{{#grammar anon_field}}

One `name: value` field of an anonymous record.

**Static semantics.**
{{#grammar-semantics anon_field}}

### par_stmt {#rule-par_stmt}

{{#grammar par_stmt}}

`par { … }` is a concurrent binding block: it issues every effect it holds
before awaiting any, and completes when all have settled. `par` is contextual: it
opens a statement only before `{`. See
[Joining independent effects](/reference/capabilities/#par).

**Static semantics.**
{{#grammar-semantics par_stmt}}

### par_statement {#rule-_par_statement}

{{#grammar _par_statement}}

What a [`par_stmt`](#rule-par_stmt) may hold in the grammar: every statement but a
`let … else`. The compiler narrows it to `let x <- e` and `do e`.

### expect_expr {#rule-expect_expr}

{{#grammar expect_expr}}

`expect` — checks a `Bool` predicate in a `case`, observes a capability seam
([`observation_expr`](#rule-observation_expr)), or claims a fault
([`faults_expr`](#rule-faults_expr)).

**Static semantics.**
{{#grammar-semantics expect_expr}}

### observation_expr {#rule-observation_expr}

{{#grammar observation_expr}}

An observation over a capability seam, inside a `case`: a `Cap.op` subject (named,
not called) and a matcher — `called` (optionally `once` / `<n> times`, optionally
`with <predicate>`), `never called`, or `before Cap.op`. Calls are recorded
automatically at the seam in the test build, so no setup is needed. The matcher
words are contextual keywords.

**See also.** [Observation](/reference/testing/#observation).

### snapshot_expr {#rule-snapshot_expr}

{{#grammar snapshot_expr}}

A snapshot claim, inside a `case`: `expect <value> matches snapshot "<name>"`
compares the value's canonical JSON with the snapshot stored for the case and name.
`matches` and `snapshot` are contextual: ordinary identifiers elsewhere.

**See also.** [Snapshots](/reference/testing/#snapshots).

### faults_expr {#rule-faults_expr}

{{#grammar faults_expr}}

A fault claim, inside a `case`: `expect <call> faults` holds when awaiting the
call throws (an injected `stub … fails`, a real provider's failure, an invariant
violation) rather than returns. The subject is the call itself, not a value bound
from it. An optional [`call_site_actor`](#rule-call_site_actor) between the call
and `faults` supplies the caller identity the addressed handler reads.
`faults` is a contextual keyword. `expect <call> violates <name>` takes the
same position and holds only when the named invariant, transition or `@unique`
constraint refused the call's commit; `violates` is contextual too, and the name is
a dotted path (`name`, `Agent.name` or `field.index`).

**See also.** [Claiming a fault](/reference/testing/#faults),
[Claiming a refused commit](/reference/testing/#violates).

### violates_name {#rule-violates_name}

{{#grammar violates_name}}

The name a [`faults_expr`](#rule-faults_expr) claim `violates`: an invariant or
transition (`name`, or `Agent.name` when two agents declare it) or a `@unique`
constraint, named by its field and key (`customers.email`). The first `identifier`
is the name; each further one narrows it.

**See also.** [Claiming a refused commit](/reference/testing/#violates).

### trace_expr {#rule-trace_expr}

{{#grammar trace_expr}}

`trace(Cap.op)` — the escape hatch: the recorded calls of a capability operation as
a `List` of per-operation records, in call order, asserted with the ordinary `List`
surface. A test-only builtin.

**See also.** [Observation](/reference/testing/#observation).

### contextual_identifier {#rule-_contextual_identifier}

{{#grammar _contextual_identifier}}

`trace`, `advance`, `seed`, `raw`, `fire` and `par` used as ordinary names. Each is a contextual
keyword — `trace` only in [`trace_expr`](#rule-trace_expr), `advance` only in
[`advance_stmt`](#rule-advance_stmt), `seed` and `raw` only in
[`seed_stmt`](#rule-seed_stmt), `fire` only in [`fire_stmt`](#rule-fire_stmt) and `par` only in
[`par_stmt`](#rule-par_stmt) — so outside
those shapes each is an [`identifier`](#rule-identifier) like any other: a binding, a
parameter, a call, or an assignment target.

### binding_name {#rule-_binding_name}

{{#grammar _binding_name}}

The name bound by a `let`: an identifier, or `_` to discard.

## Testing constructs

Cases, `stub` and `env` clauses. See also the top-level
[`suite_decl`](#rule-suite_decl).

### case {#rule-case}

{{#grammar case}}

A single named `case`, typically ending in `expect`s. An optional `as <tier>`
classifier (`unit`, `integration`, or `system`) records the test level, and the
body may open with `stub` and `env` clauses before its statements.

**Example.**
```bynk,fragment
case "a fresh counter starts at zero" {
  let n <- Counter(CounterId.unsafe("fresh")).current()
  expect n == 0
}
```

**Static semantics.**
{{#grammar-semantics case}}

**See also.** [Testing](/reference/testing/) · [Write tests and stub collaborators](/book/guides/testing/write-tests/).

### property_decl {#rule-property_decl}

{{#grammar property_decl}}

A generative `property` — the generative sibling of `case`. Its body is
a single [`for all`](#rule-for_all) binder; the runner produces the subjects.

**Example.**
```bynk,fragment
property "more discount, never a higher price" {
  for all p: Price, a: Percent, b: Percent where a <= b {
    expect discount(p, b) <= discount(p, a)
  }
}
```

**Static semantics.**
{{#grammar-semantics property_decl}}

**See also.** [Testing](/reference/testing/) · [Write tests](/book/guides/testing/write-tests/).

### for_all {#rule-for_all}

{{#grammar for_all}}

The `for all` binder: one or more [bindings](#rule-for_all_binding) over
generated inhabitants, an optional `where` filter (a pure `Bool` applied before
the body runs), and a predicate body of `expect`s.

**Static semantics.**
{{#grammar-semantics for_all}}

### for_all_binding {#rule-for_all_binding}

{{#grammar for_all_binding}}

A single `for all` binding, `x: T` — binds `x` to a generated inhabitant of the
refinement-generable type `T`.

### stub_clause {#rule-stub_clause}

{{#grammar stub_clause}}

A test-scope stub for one capability operation — `stub Cap.op(<pattern>, …)
<rhs>`. Each argument pattern is `_` (any) or a value expression; the right-hand
side is `returns <expr>`, `returns each [ <outcome>, … ]` (a scripted sequence of
outcomes, each `fails` or an expression), `fails`, or `connects { <step> … }`, a
script for the peer of a scoped operation's connection (see
[`script_step`](#rule-script_step)). It is its own keyword, distinct from the production
[`provider_decl`](#rule-provider_decl) (`provides Cap = Impl …`); it appears as a
`suite` item or as a leading item in a `case` body. `returns` / `each` / `fails`
are contextual words.

**See also.** [Write tests and stub collaborators](/book/guides/testing/write-tests/).

### script_step {#rule-script_step}

{{#grammar script_step}}

One step of a [`connects`](#rule-stub_clause) script: `read <value>` hands the
closure a chunk, `write <value>` is bytes it must write next, and `reset`, `close`
and `hang` end the script. The value of a `read` or `write` is a `String` or
`Bytes`. The step words are contextual. Nothing may follow a terminal step; that,
and the value's type, are checker concerns.

**See also.** [Script a TCP connection](/book/guides/testing/write-tests/#script-a-tcp-connection-with-connects),
[`connects` in the testing reference](/reference/testing/#stub-connects).

### env_clause {#rule-env_clause}

{{#grammar env_clause}}

The variables and secrets a suite's participants see: a `suite` item, or
a leading item in a `case` body, whose entries layer over the suite's name by
name. At `system` the entries go on each participant's Worker `env`; at `unit`
and `integration` they are what the `Secrets` double answers. `env` is a
contextual word.

**Example.**
```bynk,fragment
env {
  PAYMENTS_PROCESSOR = "fake"
  AUTH_JWT_SECRET = "test-secret"
}
```

**Static semantics.**
{{#grammar-semantics env_clause}}

**See also.** [Configuring a suite](/reference/testing/#env).

### fixture_decl {#rule-fixture_decl}

{{#grammar fixture_decl}}

`fixture name = "path"` — a suite item giving its cases one project
file's text as a `String` constant, never deployed. The path is a plain string
literal, relative to the project root, naming a file in its `fixtures/` folder.
The path and content rules are checker concerns. `fixture` is a contextual word.

**Example.**
```bynk,fragment
fixture issueOpened = "fixtures/github/issues-opened.json"
```

**Static semantics.**
{{#grammar-semantics fixture_decl}}

**See also.** [Test fixtures](/reference/fixtures/).

### env_entry {#rule-env_entry}

{{#grammar env_entry}}

One `NAME = "value"` entry of an [`env` clause](#rule-env_clause). The value is
a `String` literal.
