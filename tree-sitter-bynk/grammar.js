/**
 * @file Tree-sitter grammar for Bynk.
 *
 * Covers the syntactic surface defined by the normative specification
 * (the Book's spec/ section, §3–§4), which is generated from this grammar and kept
 * current per increment. Implements the highlighting / structural shape the
 * editor needs; semantic rules (type checking, exhaustiveness, effect
 * propagation, `given` matching) are intentionally left to the LSP.
 *
 * The grammar is permissive in the places where the type checker would
 * reject code anyway — e.g., `capability` declarations parse inside any
 * declaration body; the LSP surfaces the placement error.
 *
 * Validated by parsing the bynkc fixture corpus (tests/fixtures) to zero
 * ERROR/MISSING nodes.
 *
 * @author Bynk project
 * @license see project root
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const PREC = {
  expect: 0,
  // v0.80: `implies` is the lowest-precedence binary operator (below `||`).
  implies: 1,
  or: 2,
  and: 3,
  is: 4,
  cmp: 5,
  rel: 6,
  add: 7,
  mul: 8,
  unary: 9,
  postfix: 10,
};

module.exports = grammar({
  name: "bynk",

  externals: ($) => [
    $.doc_block,
    $.doc_line,
    $._raw_string_line,
    $._raw_triple_open,
    $.raw_string_body,
    $._type_app_open,
    $._error_sentinel,
  ],

  extras: ($) => [/\s+/, $.doc_line, $.line_comment, $.doc_block],

  // The DSL allows reserved words to be referenced inside specific rules via
  // tokens; we declare keywords so they take precedence over `identifier`.
  word: ($) => $.identifier,

  conflicts: ($) => [
    // #3932: after `capability X = K`, an `@…` is the derived capability's own
    // annotation or the first of an `agent`'s; the next token (`agent` or not) decides.
    [$.capability_decl],
    // #3975: `@…` before a `type` or an `agent` in a context body; the next token decides.
    [$.type_decl, $.agent_decl],
    [$.opaque_type],
    [$.refined_type],
    // #2654: `let (T { … })` is a parenthesised pattern either way; only the
    // end of the statement (an `else` or none) says whether the record
    // pattern stood alone.
    [$._pattern, $._let_paren_record_pattern],
    // `match e { … }` / `if e { … }`: after a bare identifier `e`,
    // the `{` is ambiguous between opening the match/if body and opening a
    // record construction/spread `e { … }`. Keep all parses alive; the body
    // content (match arms / block statements vs field inits) decides which one
    // survives at parse time.
    [$.record_construction, $.record_spread, $._primary],
    // #4403: the same ambiguity one segment on — after `a.b`, a `{` opens a match/if
    // body (the expression `a.b`) or a record construction/spread `a.b { … }`.
    [$.qualified_type_ref, $._primary],
    // An `expect` also admits an observation over a capability seam, whose subject
    // `Cap.op` overlaps a `field_access` (the start of an ordinary predicate) and,
    // since #4403, a qualified record head `a.b { … }`. All parses survive until
    // the token after the op reveals whether a matcher (`called`/`never`/`before`),
    // a record body, or an ordinary continuation (`(`, an operator, …) follows.
    [$.qualified_type_ref, $.observation_expr, $._primary],
    // v0.20a: `(x …` is ambiguous between a lambda parameter list and a
    // parenthesised expression (and `()` the unit literal) until the
    // closing `)` is followed — or not — by `=>`.
    [$.lambda_param, $._primary],
    // #2712: `(T { f, …` opens a record construction or a record-pattern lambda
    // parameter; the pattern's mandatory `..` (never an expression) settles it.
    [$.field_init, $._lambda_record_field],
    [$._primary, $._lambda_field_binding],
    [$._primary, $.lambda_expr],
    // v0.145: a match-arm `if`-guard is an `_expression` immediately followed by
    // the arm's `=>`. When the guard opens with `(`, one token can't tell a unit
    // literal `()` (a guard, with `=>` opening the arm) from a zero-param lambda
    // `() =>` (the guard itself). GLR keeps both alive; only the unit parse
    // completes the arm.
    [$.lambda_expr, $.unit_literal],
    // v0.117: after `expect Cap.op called`, one token of lookahead can't tell a
    // following `<n> times` count from the end of the observation — GLR keeps
    // both parses alive until the next token decides.
    [$.observation_expr],
    // `trace` is contextual: `trace (` opens either the `trace(Cap.op)`
    // builtin or an ordinary call to a function named `trace` (the compiler
    // picks the builtin only on the exact `trace ( Ident . Ident )` shape). GLR
    // keeps both; `trace_expr`'s dynamic precedence wins when both complete.
    [$.trace_expr, $._contextual_identifier],
    // #5157: `seed (x) raw …` is a `seed_stmt`, and `seed(x)` a call of something named `seed`;
    // the `raw` the statement needs settles which, as the next tokens do for `trace`.
    [$.seed_stmt, $._contextual_identifier],
    // #5733: `fire (x).expire()` is a `fire_stmt`, and `fire(x)` a call of something named `fire`.
    [$.fire_stmt, $._contextual_identifier],
    // v0.140: inside `agent_decl`, a `store` field's own trailing
    // `@annotation`s are the same rule as the handler-position annotation
    // prefix that can immediately follow the last store field — one token of
    // `@` lookahead can't tell which one a run of annotations belongs to.
    // Both parses are equivalent once the next `on`/`store`/handler-body
    // token is seen, so GLR resolves it rather than the grammar needing to.
    [$.store_field],
    // #3191: `by` is contextual. After a statement's value, `by` opens a
    // call-site actor clause (`let r <- f() by User("bob")`) or is the first
    // token of the next statement, an ordinary name (`by`, `by.log()`). One
    // token cannot tell them apart; GLR keeps both, and `call_site_actor`'s
    // dynamic precedence settles it for the clause. The compiler is the
    // authority on the contrived one-line layout (it also asks for the actor to
    // follow on the same line); the grammar has no newline awareness.
    [$.let_else_stmt],
    [$.effect_let_stmt],
  ],

  rules: {
    // -- Top level --

    // A source file is normally one or more top-level units. To keep the
    // highlighter from painting every documentation snippet as one big ERROR,
    // we also parse *fragments* — pieces lifted out of their enclosing unit,
    // which never occur in a real `.bynk` file but appear throughout the docs
    // and in editor scratch buffers. The LSP still flags the structural
    // placement error semantically.
    //
    // The three branches are disjoint on their first token, so no real input
    // is ambiguous between them: a unit opens with `commons`/`context`/`test`;
    // an item fragment opens with another declaration keyword (`type`, `fn`,
    // `service`, `on`, …); and a statement/expression fragment opens with a
    // value keyword (`let`, `if`, `match`, `assert`) or a bare term. Keeping
    // item and expression fragments in separate branches (rather than one
    // mixed `repeat1`) avoids spurious boundary conflicts where a completed
    // declaration abuts a following parenthesised expression.
    source_file: ($) =>
      choice(
        repeat1(
          choice(
            $.commons_decl,
            $.context_decl,
            $.adapter_decl,
            $.suite_decl,
          ),
        ),
        repeat1($._item_fragment),
        $._expr_fragment,
      ),

    _item_fragment: ($) =>
      choice($._context_body_item, $.handler, $.store_field, $.key_decl),

    // The body of a fragment block: statements then an optional tail value,
    // mirroring `block` so multi-statement and bare-expression snippets parse.
    // Spelled as a non-empty choice so the rule never matches the empty input.
    _expr_fragment: ($) =>
      choice(
        seq(repeat1($._statement), optional(field("tail", $._expression))),
        field("tail", $._expression),
      ),

    commons_decl: ($) =>
      seq(
        "commons",
        field("name", $.qualified_name),
        // #3984: `commons x.y for tests`, a commons only suites may `uses`.
        optional(seq("for", field("marker", alias("tests", $.test_only_marker)))),
        choice(
          seq("{", repeat($._commons_body_item), "}"),
          // Fragment form: header followed by items to EOF (or the next
          // top-level header).
          repeat($._commons_body_item),
        ),
      ),

    context_decl: ($) =>
      seq(
        "context",
        field("name", $.qualified_name),
        choice(
          seq("{", repeat($._context_body_item), "}"),
          repeat($._context_body_item),
        ),
      ),

    // v0.17: an adapter — the host boundary (capability contract + binding).
    // Brace or fragment form, like commons/context.
    adapter_decl: ($) =>
      seq(
        "adapter",
        field("name", $.qualified_name),
        choice(
          seq("{", repeat($._adapter_body_item), "}"),
          repeat($._adapter_body_item),
        ),
      ),

    // v0.7: test unit targeting a commons or context. Brace or fragment form
    // (a test case is `test "string" …`, so it never collides with a new
    // `test <qualified_name>` unit — but the disambiguation needs one extra
    // token of lookahead, handled by a declared conflict).
    // v0.118 (testing track slice 6): an optional `as <tier>` classifier —
    // `unit` | `integration` | `system`. The tier words are contextual (they
    // lex as ordinary identifiers except right after `as` in a suite/case
    // header), like the observation matcher words.
    suite_decl: ($) =>
      prec.right(
        seq(
          "suite",
          field("target", $.qualified_name),
          optional(seq("as", field("tier", choice("unit", "integration", "system")))),
          choice(
            seq("{", repeat($._test_body_item), "}"),
            repeat($._test_body_item),
          ),
        ),
      ),

    qualified_name: ($) => sep1($.identifier, "."),

    _commons_body_item: ($) =>
      choice(
        $.uses_decl,
        // #4044: a commons may `consumes` types (braced, type-only); the
        // checker refuses every other form (`bynk.commons.consumes_not_types`).
        $.consumes_decl,
        $.type_decl,
        $.fn_decl,
        $.messages_decl,
        // Permissive: capability/service/etc. can syntactically appear
        // anywhere — the LSP reports semantic placement errors. Events
        // track slice 0 (spine #936): `event` follows the same permissive
        // precedent (`bynk.event.outside_context` rejects it here, at the
        // checker, not the grammar).
        $.capability_decl,
        $.provider_decl,
        $.service_decl,
        $.agent_decl,
        $.actor_decl,
        $.event_decl,
        $.asset_decl,
        $.embed_decl,
        $.template_decl,
        $.const_decl,
      ),

    _context_body_item: ($) =>
      choice(
        $.uses_decl,
        $.consumes_decl,
        $.exports_decl,
        $.type_decl,
        $.fn_decl,
        $.capability_decl,
        $.provider_decl,
        $.service_decl,
        $.agent_decl,
        $.actor_decl,
        $.messages_decl,
        $.event_decl,
        $.asset_decl,
        $.embed_decl,
        $.template_decl,
        $.const_decl,
        $.removed_agent_decl,
      ),

    // v0.17: adapter items — a binding clause, capabilities, boundary types,
    // inline pure helpers and `uses`, external providers, and `exports`.
    // v0.18 adds `consumes` (adapter-to-adapter capability dependencies).
    // Permissive (service/agent parse here too); the LSP reports the semantic
    // placement error.
    _adapter_body_item: ($) =>
      choice(
        $.binding_decl,
        $.uses_decl,
        $.consumes_decl,
        $.exports_decl,
        $.type_decl,
        $.fn_decl,
        $.capability_decl,
        $.provider_decl,
        $.service_decl,
        $.agent_decl,
        $.actor_decl,
        $.messages_decl,
        $.event_decl,
        $.asset_decl,
        $.embed_decl,
        $.template_decl,
        $.const_decl,
      ),

    _test_body_item: ($) =>
      choice(
        $.uses_decl,
        $.consumes_decl,
        $.env_clause,
        $.stub_clause,
        $.fixture_decl,
        $.type_decl,
        $.const_decl,
        // #3959: a commons suite's suite-local instance, `capability Archive = Kv`.
        $.capability_decl,
        $.fn_decl,
        $.case,
        $.property_decl,
      ),

    // -- Headers / clauses --

    uses_decl: ($) =>
      seq(
        "uses",
        field("target", $.qualified_name),
        optional(
          choice(
            // #4045: `uses lib.y as Y` — the commons' names are read as `Y.Status`.
            seq("as", field("alias", $.identifier)),
            // #4045: `uses lib.y { Status as YStatus, describe }` — selected
            // names, any of them renamed with `as`.
            seq("{", optional(sep1($.consumes_item, ",")), optional(","), "}"),
          ),
        ),
      ),
    consumes_decl: ($) =>
      seq(
        "consumes",
        field("target", $.qualified_name),
        optional(
          choice(
            // v0.6: `consumes a.b as Alias`.
            seq("as", field("alias", $.identifier)),
            // v0.17: `consumes a.b { Cap, … }` — selected capabilities.
            // #2887: an exported type may be renamed, `T as Alias`.
            seq(
              "{",
              optional(
                sep1($.consumes_item, ","),
              ),
              optional(","),
              "}",
            ),
          ),
        ),
      ),

    // #2890: one braced item of a selective `consumes`: a name, optionally
    // renamed with `as`.
    consumes_item: ($) =>
      seq(
        field("name", $.identifier),
        optional(seq("as", field("alias", $.identifier))),
      ),

    // v0.17: an adapter's binding module + optional npm dependency map.
    binding_decl: ($) =>
      seq(
        "binding",
        field("module", $.string_literal),
        // #2321: `includes` is contextual (an identifier elsewhere), so it is a
        // token only here.
        optional(
          seq(
            alias("includes", $.includes_keyword),
            "[",
            optional(sep1(field("include", $.string_literal), ",")),
            optional(","),
            "]",
          ),
        ),
        optional(
          seq(
            "requires",
            "{",
            optional(sep1($.binding_requirement, ",")),
            optional(","),
            "}",
          ),
        ),
      ),
    binding_requirement: ($) =>
      seq(field("package", $.string_literal), ":", field("range", $.string_literal)),
    exports_decl: ($) =>
      seq(
        "exports",
        // v0.15: `capability` joins the type-visibility keywords here.
        field("kind", choice("opaque", "transparent", "capability")),
        "{",
        optional(sep1(field("name", $.identifier), ",")),
        optional(","),
        "}",
      ),

    // -- Type parameters and bounds (constrained generics slice 0) --

    // `T` or `T: Eq + C`. The constraint names are validated by the checker.
    type_param: ($) =>
      seq(
        field("name", $.identifier),
        optional(seq(":", sep1($.constraint, "+"))),
      ),

    constraint: ($) => $.identifier,

    where_clause: ($) => seq("where", sep1($.where_bound, ",")),

    where_bound: ($) =>
      seq(
        field("param", $.identifier),
        ":",
        sep1($.constraint, "+"),
      ),

    // -- Type declarations --

    // #2618: `private` before a `fn`, `type`, `messages`, `asset`, `embed`,
    // `template` or `const` declaration makes it unit-private. The word is contextual: with
    // `word` set to `identifier`, it lexes as a keyword only where a
    // declaration may start, so `@cache(scope: private)` and a binding named
    // `private` keep parsing as identifiers. Placement (a commons or context, never an
    // adapter) is the compiler's call (`bynk.visibility.private_not_allowed`).
    visibility_modifier: ($) => "private",

    type_decl: ($) =>
      seq(
        // #3975: `@discriminator("…")` before a sum's `type`.
        repeat(field("annotation", $.store_annotation)),
        optional(field("visibility", $.visibility_modifier)),
        "type",
        field("name", $.identifier),
        // v0.157 (ADR 0183): optional `[A, B]` type parameters — only a record
        // body may be generic (enforced by the checker, not the grammar).
        optional(seq("[", sep1(field("type_param", $.type_param), ","), "]")),
        "=",
        field("body", $._type_body),
        // Constrained generics slice 1: a trailing `derives Ord` clause, `+`
        // separated like a bound list. `derives` is a contextual word.
        optional(seq("derives", sep1(field("derive", $.constraint), "+"))),
      ),

    _type_body: ($) =>
      choice(
        $.opaque_type,
        $.refined_type,
        $.refined_collection_type,
        $.record_type,
        $.sum_type,
        $.enum_type,
      ),

    opaque_type: ($) =>
      seq(
        "opaque",
        field("base", $._base_type),
        optional(seq("where", field("refinement", $.refinement))),
        // #2686: `@example(…)` after the refinement.
        repeat(field("annotation", $.store_annotation)),
      ),

    refined_type: ($) =>
      prec(
        1,
        seq(
          field("base", $._base_type),
          optional(seq("where", field("refinement", $.refinement))),
        // #2686: `@example(…)` after the refinement.
        repeat(field("annotation", $.store_annotation)),
        ),
      ),

    // #3806: a collection base, `type Lines = List[Line] where MaxLength(100)`. The shape is the
    // ordinary generic type reference, as the compiler reads it; the checker accepts only a `List`,
    // `Map` or `Set` here, and requires a predicate (`collection_type_needs_refinement`), so the
    // `where` is optional in the tree as it is in the parser's.
    refined_collection_type: ($) =>
      prec.right(
        1,
        seq(
          field("shape", $.generic_type_ref),
          optional(seq("where", field("refinement", $.refinement))),
          repeat(field("annotation", $.store_annotation)),
        ),
      ),

    record_type: ($) =>
      seq(
        "{",
        optional(sep1($.record_field, ",")),
        optional(","),
        "}",
      ),

    record_field: ($) =>
      seq(
        // #3343: `@name("…")` before the field, the key it has on a request.
        repeat(field("annotation", $.store_annotation)),
        field("name", $.identifier),
        ":",
        field("type", $._type_ref),
        optional(seq("where", field("refinement", $.refinement))),
        // #2686: `@example(…)` after the refinement.
        repeat(field("annotation", $.store_annotation)),
        // #3793: `name: T replaces old`, the field's previous name. `replaces` is contextual.
        optional(seq("replaces", field("replaces", $.identifier))),
        // v0.11: an optional initial-value expression. Meaningful on agent
        // `store` fields; the checker restricts where it applies.
        optional(seq("=", field("init", $._expression))),
      ),

    // Events track, slice 0 (spine #936): `event Name = { fields }` — a
    // typed fact a context may emit and other contexts' subscriber services
    // may receive. Record body only (mirrors `record_type`, not the full
    // `_type_body` choice — no sum/opaque/refined event shapes). Slice 3b
    // (#978) adds an optional `@schema(N)` annotation, reusing
    // `store_annotation` (the same generic `@name(args)` shape `messages_decl`
    // already reuses) rather than a new rule — the closed registry (today:
    // `@schema` alone) is a checker concern, not a grammar one.
    event_decl: ($) =>
      seq(
        "event",
        field("name", $.identifier),
        repeat(field("annotation", $.store_annotation)),
        "=",
        field("body", $.record_type),
      ),

    // #1883 (static assets), slice 1a: `asset name = "path"` — one static
    // file the platform serves. Admitted in every body (commons, context,
    // adapter) like `event`; placement is a checker concern
    // (`bynk.asset.outside_context_or_commons` rejects it in an adapter).
    asset_decl: ($) =>
      seq(
        optional(field("visibility", $.visibility_modifier)),
        "asset",
        field("name", $.identifier),
        "=",
        field("path", $.string_literal),
        // #1883, slice 2: an optional fixed URL path. `at` is contextual,
        // matched only here (the `word` rule keeps it an identifier elsewhere).
        optional(seq("at", field("at", $.string_literal))),
      ),

    // #2387 (embedded text), slice 1: `embed name = "path"` — one project
    // file's text as a `String` constant. Admitted in every body like `asset`;
    // placement is a checker concern (`bynk.embed.outside_context_or_commons`
    // rejects it in an adapter).
    embed_decl: ($) =>
      seq(
        optional(field("visibility", $.visibility_modifier)),
        "embed",
        field("name", $.identifier),
        "=",
        field("path", $.string_literal),
      ),

    // Typed HTML (#3927, slice 1): `template name: Fields = "path"` or
    // `template name = "path"` — an HTML file from `embeds/` whose `\(name)`
    // placeholders are checked against the fields record. `template` is
    // contextual: with `word` set to `identifier` it lexes as a keyword only
    // where a declaration may start, so a binding named `template` keeps
    // parsing as an identifier. Placement and the file's markup are checker
    // concerns.
    template_decl: ($) =>
      seq(
        optional(field("visibility", $.visibility_modifier)),
        "template",
        field("name", $.identifier),
        optional(seq(":", field("fields", $._type_ref))),
        "=",
        field("path", $.string_literal),
      ),

    // #2841: `fixture name = "fixtures/…"` in a suite body — a project file's
    // text as a `String` constant for the suite's cases. Contextual `fixture`.
    fixture_decl: ($) =>
      seq(
        "fixture",
        field("name", $.identifier),
        "=",
        field("path", $.string_literal),
      ),

    // #2617 (named constants): `const Name: Type = <static expression>` — a
    // named value. Admitted in every body like `embed`; placement
    // (`bynk.resolve.const_outside_context_or_commons`), the name's case
    // (`bynk.resolve.const_name_case`, upper-camel like `constant_name`) and
    // the initialiser's static-ness are checker concerns. The name is an
    // `identifier` because `word` unifies every word-shaped lexeme to it.
    // A leading `private` makes it unit-private, as on `embed`.
    const_decl: ($) =>
      seq(
        optional(field("visibility", $.visibility_modifier)),
        "const",
        field("name", $.identifier),
        ":",
        field("type", $._type_ref),
        "=",
        field("value", $._expression),
      ),

    // v0.154 (ADR 0178): a sum body may carry a trailing `embeds E as V, …`
    // clause declaring error embeddings the `?` operator auto-converts.
    // `embeds`/`as` are contextual — matched only in this position.
    sum_type: ($) =>
      prec.right(
        seq(
          repeat1($.sum_variant),
          optional(
            seq(
              "embeds",
              sep1(
                seq(
                  field("source", $._type_ref),
                  "as",
                  field("variant", $.constant_name),
                ),
                ",",
              ),
            ),
          ),
        ),
      ),
    sum_variant: ($) =>
      seq(
        "|",
        // #3975: `| @name("charge.succeeded") ChargeSucceeded`.
        repeat(field("annotation", alias($._variant_annotation, $.store_annotation))),
        field("name", $.constant_name),
        optional(
          seq(
            "(",
            optional(sep1($.variant_payload_field, ",")),
            optional(","),
            ")",
          ),
        ),
      ),
    variant_payload_field: ($) =>
      seq(
        // #3975: `@name("pull_request") pr: PullRequest`.
        repeat(field("annotation", $.store_annotation)),
        field("name", $.identifier),
        ":",
        field("type", $._type_ref),
      ),

    enum_type: ($) =>
      seq(
        "enum",
        "{",
        // #3975: a tag may carry its `@name("…")`.
        optional(
          sep1(
            seq(
              repeat(field("annotation", alias($._variant_annotation, $.store_annotation))),
              field("variant", $.constant_name),
            ),
            ",",
          ),
        ),
        optional(","),
        "}",
      ),

    // #548: refinement predicates join with `&&` — the one conjunction spelling,
    // shared with contracts/`expect` (was the `and` keyword before the
    // keyword-hygiene batch). The catalogue stays conjunction-only (no `||`/`!`).
    refinement: ($) => sep1($._refinement_pred, "&&"),
    _refinement_pred: ($) =>
      choice(
        $.pred_call,
        $.pred_atom,
      ),
    pred_call: ($) =>
      seq(field("name", $.predicate_name), "(", optional(sep1($._pred_arg, ",")), ")"),
    pred_atom: ($) => $.predicate_name,
    predicate_name: ($) =>
      choice(
        "Matches",
        "InRange",
        "AtLeast",
        "AtMost",
        "MinLength",
        "MaxLength",
        "Length",
        "NonNegative",
        "Positive",
        "NonEmpty",
        "IsoDate",
        "Cron",
      ),
    // v0.21/v0.142 (ADR 0166): a refinement-bound number may be negated —
    // `InRange(-1_000, 1_000_000)` — mirroring `parse_signed_num_literal`'s
    // optional leading `-` (a string argument, `Matches`'s only shape, is
    // never signed).
    _pred_arg: ($) =>
      choice(
        seq(optional("-"), $.number_literal),
        seq(optional("-"), $.float_literal),
        seq(optional("-"), $.decimal_literal),
        // #3948: a `Duration` bound — `AtLeast(60.seconds)`, `InRange(1.second, 1.day)`.
        seq(optional("-"), $.number_literal, ".", $.identifier),
        $.string_literal,
        // #3951: a constant standing for the literal it is bound to.
        $.identifier,
      ),

    _base_type: ($) => $.base_type,
    base_type: () =>
      choice(
        "Int",
        "String",
        "Bool",
        "Float",
        "Duration",
        "Instant",
        "Bytes",
        "Decimal",
      ),

    _type_ref: ($) =>
      choice(
        $.function_type_ref,
        $._base_type,
        $.unit_type,
        $.validation_error_type,
        $.generic_type_ref,
        $.applied_type_ref,
        $.qualified_type_ref,
        $.identifier,
      ),

    // #4045: a type named through a `uses` clause, `Y.Status` by an alias or
    // `lib.y.Status` by the commons' full name.
    qualified_type_ref: ($) =>
      seq(
        field("qualifier", $.identifier),
        repeat1(seq(".", field("name", $.identifier))),
      ),

    // v0.157 (ADR 0183): `Name[Arg, …]` — an application of a user-declared
    // generic type. Distinct from `generic_type_ref` (the fixed built-in
    // generics); the head is a user identifier.
    //
    // #4403: the head may be a name read through a `uses` clause — `Y.Box[Int]`
    // by an alias, `lib.y.Box[Int]` by the commons' full name — as it is a plain
    // type name in `qualified_type_ref`.
    applied_type_ref: ($) =>
      choice(
        seq(
          field("name", $.identifier),
          "[",
          sep1(field("arg", $._type_ref), ","),
          "]",
        ),
        seq(
          field("qualifier", $.identifier),
          repeat1(seq(".", field("name", $.identifier))),
          "[",
          sep1(field("arg", $._type_ref), ","),
          "]",
        ),
      ),

    // v0.20a: a function type — `A -> B`, `(A, B) -> C`, `() -> B`,
    // right-associative (prec.right). A parenthesised parameter list is only
    // a function type when followed by `->`; bare `()` stays the unit type.
    function_type_ref: ($) =>
      prec.right(
        seq(
          field(
            "params",
            choice(
              $._base_type,
              $.unit_type,
              $.validation_error_type,
              $.generic_type_ref,
              $.applied_type_ref,
              $.identifier,
              seq("(", sep1($._type_ref, ","), optional(","), ")"),
            ),
          ),
          "->",
          field("return_type", $._type_ref),
        ),
      ),

    unit_type: () => seq("(", ")"),
    validation_error_type: () => "ValidationError",
    // Each built-in generic has a fixed arity, which the compiler parser
    // (`bynk-syntax`) enforces at parse time with a `bynk.parse.*` diagnostic.
    // The production therefore states that arity directly — a unary built-in
    // takes exactly one argument, a binary one exactly two — rather than
    // over-generating with `sep1` and deferring. This keeps the grammar in
    // agreement with the parser (see the cross-parser conformance test).
    generic_type_ref: ($) =>
      choice(
        // Unary built-ins — `Name[T]`.
        seq(
          field(
            "name",
            choice(
              alias("Option", $.builtin_type),
              alias("Effect", $.builtin_type),
              // v0.20b: the built-in list collection.
              alias("List", $.builtin_type),
              // K6a (#2596): the built-in set collection.
              alias("Set", $.builtin_type),
              // v0.100/v0.92/v0.102: stream, lazy storage query, held connection.
              alias("Stream", $.builtin_type),
              alias("Query", $.builtin_type),
              alias("Connection", $.builtin_type),
              // v0.119 (testing track slice 7): `History[Agent]` — a generated,
              // driven call-history (test-only generator).
              alias("History", $.builtin_type),
            ),
          ),
          "[",
          field("arg", $._type_ref),
          "]",
        ),
        // v0.9: the HTTP result type, `HttpResult[T]`. #4394: with an optional second argument naming
        // what a `Streaming` body carries, `HttpResult[T, E]`.
        seq(
          field("name", alias("HttpResult", $.builtin_type)),
          "[",
          field("arg", $._type_ref),
          optional(seq(",", field("arg", $._type_ref))),
          "]",
        ),
        // Binary built-ins — `Name[K, V]`.
        seq(
          field(
            "name",
            choice(
              alias("Result", $.builtin_type),
              // v0.20b: the built-in map collection.
              alias("Map", $.builtin_type),
            ),
          ),
          "[",
          field("arg", $._type_ref),
          ",",
          field("arg", $._type_ref),
          "]",
        ),
      ),

    // -- Function declarations --

    fn_decl: ($) =>
      seq(
        optional(field("visibility", $.visibility_modifier)),
        "fn",
        field("name", choice($.method_name, $.identifier)),
        // v0.20a: optional `[A, B]` type parameters (functions only).
        optional(seq("[", sep1(field("type_param", $.type_param), ","), "]")),
        "(",
        optional($._params),
        ")",
        "->",
        field("return_type", $._type_ref),
        // #2868: a context function's capabilities, after the return type.
        optional(field("given", $.given_clause)),
        // Constrained generics slice 0: a method's `where A: Eq` clause bounds
        // a receiver type's parameter.
        optional($.where_clause),
        // v0.115: contract clauses between the return type and the body.
        repeat($.requires_clause),
        repeat($.ensures_clause),
        field("body", $.block),
      ),
    method_name: ($) =>
      seq(field("type", $.identifier), ".", field("method", $.identifier)),

    // v0.115 (testing track slice 3): a function contract clause. `requires` is a
    // precondition over the parameters; `ensures` is a postcondition over the
    // parameters and the contextual `result` binding. The predicate is the one
    // predicate surface (same grammar as an `invariant_decl`).
    requires_clause: ($) =>
      seq("requires", field("name", $.identifier), ":", field("predicate", $._expression)),
    ensures_clause: ($) =>
      seq("ensures", field("name", $.identifier), ":", field("predicate", $._expression)),

    _params: ($) =>
      seq(
        choice($.self_param, $.param),
        repeat(seq(",", $.param)),
        optional(","),
      ),
    self_param: () => "self",
    param: ($) =>
      seq(
        field("name", $.identifier),
        ":",
        field("type", $._type_ref),
      ),

    // -- v0.5: capabilities, providers, services, agents --

    capability_decl: ($) =>
      seq(
        "capability",
        field("name", $.identifier),
        choice(
          seq("{", repeat($.capability_op), "}"),
          // S4a (#1966): `capability Sessions = Kv @option(…)`, a derived
          // capability: a distinct instance of a platform capability.
          seq(
            "=",
            field("base", $.identifier),
            repeat(field("annotation", $.store_annotation)),
          ),
        ),
      ),
    capability_op: ($) =>
      seq(
        "fn",
        field("name", $.identifier),
        // #926: optional `[T, …]` type parameters on the op itself — resolved
        // only from an explicit type argument at the call site (mirroring
        // `fn_decl`'s own `[A, B]` slot, `grammar.js:525`).
        optional(seq("[", sep1(field("type_param", $.type_param), ","), "]")),
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        // #3458: internal `@name(arg)` annotations (a first-party typed read's
        // failure policy); the checker refuses them outside the std library.
        repeat(field("annotation", $.store_annotation)),
      ),

    // message-bundles track, slice 1 (#859): `messages "<tag>" @reference {
    // "code" => "template" ... }` — a commons item declaring one locale's
    // message bundle. `tag` is a `LocaleTag` string literal (#899, like an
    // entry's `code`/`template`); its refinement is a checker concern.
    // Annotations reuse `store_annotation` (the same general `@name(args)`
    // shape, ADR 0111) — the parser stays permissive on cardinality, same as
    // the Rust side. Legality (commons-only) is a checker concern too, so this
    // rule is admitted in `_context_body_item`/`_adapter_body_item` as well,
    // mirroring `service_decl`/`agent_decl`'s existing permissive placement.
    messages_decl: ($) =>
      seq(
        optional(field("visibility", $.visibility_modifier)),
        "messages",
        field("tag", $.string_literal),
        repeat(field("annotation", $.store_annotation)),
        "{",
        repeat($.message_entry),
        "}",
      ),
    // A trailing comma is permitted but not required (mirrors match_arm).
    message_entry: ($) =>
      seq(
        field("code", $.string_literal),
        "=>",
        field("template", $.string_literal),
        optional(","),
      ),

    provider_decl: ($) =>
      seq(
        "provides",
        field("capability", $.identifier),
        "=",
        field("provider", $.identifier),
        // v0.12: a provider may depend on other capabilities.
        optional(field("given", $.given_clause)),
        // v0.17: a bodiless provider is *external* — supplied by an adapter's
        // binding. The absence of the brace block (not an empty one) is the
        // signal; the LSP reports placement errors (body in an adapter, or
        // bodiless outside one).
        optional(seq("{", repeat($.provider_op), "}")),
      ),
    provider_op: ($) =>
      seq(
        "fn",
        field("name", $.identifier),
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        field("body", $.block),
      ),

    service_decl: ($) =>
      seq(
        "service",
        field("name", $.identifier),
        optional(field("protocol", $.service_protocol)),
        // v0.155: optional service-level `by`/`given` defaults on the header —
        // the ambient contract every handler inherits unless it declares its own.
        optional(field("default_by", $.by_clause)),
        optional(field("default_given", $.given_clause)),
        "{",
        // v0.131 (ADR 0158): the optional `cors { }` policy, in header position
        // before the handlers (a `from http` concern; the checker restricts it).
        optional(field("cors", $.cors_policy)),
        // v0.141 (ADR 0164): the optional `security { }` policy, likewise a
        // header-position `from http` concern restricted by the checker.
        optional(field("security", $.security_policy)),
        // v0.142 (ADR 0166): the optional `limits { }` policy, likewise a
        // header-position `from http` concern restricted by the checker.
        optional(field("limits", $.limits_policy)),
        // #2858: the optional `json { }` policy, likewise a header-position
        // `from http` concern restricted by the checker.
        optional(field("json", $.json_policy)),
        // #3916: the optional `errors { }` policy, likewise a header-position
        // `from http` concern restricted by the checker.
        optional(field("errors", $.errors_policy)),
        // #3877: the optional `delivery { }` policy, a header-position
        // `from queue` concern restricted by the checker.
        optional(field("delivery", $.delivery_policy)),
        // #3885: the optional `fallback { }` policy, a header-position
        // `from email` concern restricted by the checker.
        optional(field("fallback", $.fallback_policy)),
        // v0.140 (ADR 0163): a handler may carry one or more `@name(args)`
        // annotations (`@cache(maxAge: 5.minutes)`, `@limit(maxBody: …)`) —
        // the same shape `store_annotation` already gives store fields.
        repeat(seq(repeat(field("annotation", $.store_annotation)), $.handler)),
        "}",
      ),
    // v0.131: `cors { <name>: <value>, … }`. `cors` is a contextual keyword (like
    // `store`/`key` — also a valid identifier); field names are ordinary
    // identifiers matched against the closed set by the checker.
    cors_policy: ($) =>
      seq(
        "cors",
        "{",
        repeat(seq($.cors_field, optional(","))),
        "}",
      ),
    cors_field: ($) =>
      seq(field("name", $.identifier), ":", field("value", $._expression)),
    // v0.141: `security { <name>: <value>, … }`. `security` is a contextual
    // keyword (like `cors`); field names (`hsts`/`nosniff`) are ordinary
    // identifiers matched against the closed set by the checker.
    security_policy: ($) =>
      seq(
        "security",
        "{",
        repeat(seq($.security_field, optional(","))),
        "}",
      ),
    security_field: ($) =>
      seq(field("name", $.identifier), ":", field("value", $._expression)),
    // v0.142: `limits { <name>: <value>, … }`. `limits` is a contextual
    // keyword (like `cors`/`security`); field names are ordinary identifiers
    // matched against the closed set by the checker.
    limits_policy: ($) =>
      seq(
        "limits",
        "{",
        repeat(seq($.limits_field, optional(","))),
        "}",
      ),
    limits_field: ($) =>
      seq(field("name", $.identifier), ":", field("value", $._expression)),
    // #2858: `json { <name>: <value>, … }`. `json` is a contextual keyword (like
    // `limits`); the one field name, `options`, is an ordinary identifier matched
    // by the checker.
    json_policy: ($) =>
      seq(
        "json",
        "{",
        repeat(seq($.json_field, optional(","))),
        "}",
      ),
    json_field: ($) =>
      seq(field("name", $.identifier), ":", field("value", $._expression)),
    // #3916: `errors { <name>: <value>, … }`. `errors` is a contextual keyword (like
    // `json`); the one field name, `format`, is an ordinary identifier matched by
    // the checker.
    errors_policy: ($) =>
      seq(
        "errors",
        "{",
        repeat(seq($.errors_field, optional(","))),
        "}",
      ),
    errors_field: ($) =>
      seq(field("name", $.identifier), ":", field("value", $._expression)),
    // #3877: `delivery { <name>: <value>, … }`. `delivery` is a contextual
    // keyword (like `json`); keys are ordinary identifiers matched against the
    // closed set by the checker.
    delivery_policy: ($) =>
      seq(
        "delivery",
        "{",
        repeat(seq($.delivery_field, optional(","))),
        "}",
      ),
    delivery_field: ($) =>
      seq(field("name", $.identifier), ":", field("value", $._expression)),
    // #3885: `fallback { forward: <address> }`. `fallback` is a contextual keyword (like
    // `delivery`); the key is an ordinary identifier matched against the closed set by the checker.
    fallback_policy: ($) =>
      seq(
        "fallback",
        "{",
        repeat(seq($.fallback_field, optional(","))),
        "}",
      ),
    fallback_field: ($) =>
      seq(field("name", $.identifier), ":", field("value", $._expression)),
    // v0.44: `from <protocol>` on the service header.
    // v0.103: `from websocket(in: I, out: O)` binds the inbound/outbound frame
    // types. `websocket`, `in`, and `out` are contextual (resolved by `word`).
    // #548: `websocket` lowercased to match the other protocol sources (was
    // `WebSocket`).
    // Events track, slice 0 (spine #936): `from Events(E)`, optionally
    // filtered by a slice-1 structural pattern, `from Events(E { field:
    // value, .. })`. `Events`, capitalised, is matched as plain `identifier`
    // text the same way `websocket` is matched lowercase — it names the
    // `Events` capability directly, not a built-in type name, so no lexer
    // reservation.
    service_protocol: ($) =>
      seq(
        "from",
        choice(
          "http",
          "cron",
          // #3517: `from tail` — a Tail Worker consumer. `tail` is contextual.
          "tail",
          seq("queue", "(", field("name", $.string_literal), ")"),
          // #3328: `from email("support@shop.example")` — inbound email.
          // `email` is contextual, like `websocket`.
          // #3889: a string literal, or the name of a constant that is one.
          seq(
            "email",
            "(",
            field("address", choice($.string_literal, $.identifier)),
            ")",
          ),
          seq(
            "websocket",
            "(",
            "in",
            ":",
            field("in_frame", $._type_ref),
            ",",
            "out",
            ":",
            field("out_frame", $._type_ref),
            optional(","),
            ")",
          ),
          seq(
            "Events",
            "(",
            field("event_type", $._type_ref),
            optional(field("pattern", $.event_pattern)),
            ")",
            optional(field("schema_dispatch", $.schema_dispatch_clause)),
          ),
        ),
      ),
    // Events track, slice 1 (spine #936): the structural delivery filter on
    // a subscription header. A trailing `..` is mandatory whenever any field
    // is listed — mirrors the hand-written parser's `bynk.parse.
    // event_pattern_empty` rejection of `Events(E { })`. `..` is one literal
    // token here (not two `.`s), keeping this grammar in agreement with the
    // Rust lexer's dedicated `DotDot` token.
    event_pattern: ($) =>
      seq(
        "{",
        repeat(seq(field("field", $.event_pattern_field), ",")),
        "..",
        "}",
      ),
    // Events track, slice 4 (spine #936): dispatch by the envelope's
    // `schemaVersion`, parallel to the payload pattern above but written
    // after the closing `)` (matching the design notes' own form) rather
    // than nested inside it. Nested inside the `Events` choice arm, not a
    // free-standing clause any protocol could carry — `via` on `http`/
    // `cron`/`queue`/`websocket` is a syntax error, not a checker
    // diagnostic. A literal, an integer range (`via schema(2..)`, #990 —
    // the same `int_range` a match pattern uses, #2699) or `_`.
    schema_dispatch_clause: ($) =>
      seq(
        "via",
        "schema",
        "(",
        field(
          "version",
          choice(
            $.int_range,
            seq(optional("-"), $.number_literal),
            $.wildcard_pattern,
          ),
        ),
        ")",
      ),
    event_pattern_field: ($) =>
      seq(
        field("name", $.identifier),
        ":",
        field("value", $.event_pattern_value),
      ),
    // A closed set, mirroring `literal_pattern` plus a nullary-variant
    // reference (`variant_pattern` without a payload list — no nested
    // sub-patterns in v1). The checker separately rejects a payload-carrying
    // variant (`bynk.event.pattern_variant_payload`) since the grammar has
    // no payload-list position here to reject it structurally.
    event_pattern_value: ($) =>
      choice(
        seq(optional("-"), $.number_literal),
        $.string_literal,
        $.boolean_literal,
        seq(
          optional(seq(field("type", $.identifier), ".")),
          field("variant", $.identifier),
        ),
      ),

    agent_decl: ($) =>
      seq(
        // #3932: `@busyAfter(5.seconds)` before `agent`.
        repeat($.store_annotation),
        "agent",
        field("name", $.identifier),
        // State-migrations S3 (#2248): `agent New replaces Old` — a class
        // rename, its stored data moving with it. `replaces` is contextual.
        optional(seq("replaces", field("replaces", $.identifier))),
        "{",
        field("key", $.key_decl),
        // v0.81 (storage track): the agent's `store` fields (ADR 0108).
        repeat($.store_field),
        repeat(choice($.invariant_decl, $.transition_decl, $.migrate_decl)),
        // v0.140 (ADR 0163): handler-position annotations parse uniformly on
        // agent handlers too; the checker (not the grammar) restricts which
        // annotations apply to a non-HTTP handler. Only `on call` and `on timer` are
        // valid agent handlers (`bynk.parse.handler_in_agent` rejects the rest) —
        // protocol handlers (HTTP routes, cron, queue, WebSocket, events)
        // belong on a `service`.
        repeat(
          seq(
            repeat(field("annotation", $.store_annotation)),
            choice($.call_handler, $.timer_handler),
          ),
        ),
        "}",
      ),
    // v0.80: an agent invariant — `invariant <name>: <predicate>`. Sits between
    // the store fields and the handlers.
    invariant_decl: ($) =>
      seq(
        "invariant",
        field("name", $.identifier),
        ":",
        field("predicate", $._expression),
      ),
    // v0.116 (testing track slice 4): an agent step invariant —
    // `transition <name>: <predicate over old/new>`. Sits beside the snapshot
    // invariants, between the store fields and the handlers. `old`/`new` are
    // ordinary identifiers in the predicate (contextual, not keywords).
    transition_decl: ($) =>
      seq(
        "transition",
        field("name", $.identifier),
        ":",
        field("predicate", $._expression),
      ),
    // State-migrations S2 (#2224): `migrate from N [(old: T)] { … }` — a step
    // carrying a stored record from schema version N to the current shape.
    // `migrate` and `drop` are contextual keywords, like `store`.
    migrate_decl: ($) =>
      seq(
        "migrate",
        "from",
        field("from", $.number_literal),
        optional(
          seq(
            "(",
            field("old", $.identifier),
            ":",
            field("old_type", $._type_ref),
            ")",
          ),
        ),
        "{",
        repeat(choice($.let_stmt, $.assign_stmt, $.migrate_drop)),
        "}",
      ),
    migrate_drop: ($) => seq("drop", field("field", $.identifier)),
    // State-migrations S3 (#2248): `removed agent Old` — the class is gone and
    // its stored data deleted. `removed` is contextual.
    removed_agent_decl: ($) =>
      seq("removed", "agent", field("name", $.identifier)),
    key_decl: ($) =>
      seq("key", field("name", $.identifier), ":", field("type", $._type_ref)),
    // v0.81 (storage track): `store <name>: <Kind>[…] [= init]`. `store` is a
    // contextual keyword (also a valid identifier — e.g. a `cache.store`
    // context); the `word` directive resolves it by context.
    store_field: ($) =>
      seq(
        "store",
        field("name", $.identifier),
        ":",
        field("kind", $.store_kind),
        repeat(field("annotation", $.store_annotation)),
        // #3793: `store name: Kind[T] replaces old`.
        optional(seq("replaces", field("replaces", $.identifier))),
        optional(seq("=", field("init", $._expression))),
      ),
    store_kind: ($) =>
      seq(
        field("head", $.identifier),
        optional(seq("[", sep1($._type_ref, ","), "]")),
      ),

    // v0.85 (storage track; ADR 0111): `@<name>(<args>)` field annotations.
    // `@` appears only here; the name is an ordinary identifier (the checker
    // matches the closed registry). An argument is an optional `label:` then a
    // value expression — `by: orderId`, `5.minutes`.
    store_annotation: ($) =>
      seq(
        "@",
        field("name", $.identifier),
        optional(
          seq("(", optional(sep1($.annotation_arg, ",")), optional(","), ")"),
        ),
      ),
    // #3975: the annotation before a variant or an enum tag. A rule of its own, so the parser
    // state after it is not shared with the places an identifier follows an annotation (a field
    // name), and a capitalised variant name is read as one. Shown as a `store_annotation`.
    _variant_annotation: ($) =>
      seq(
        "@",
        field("name", $.identifier),
        optional(
          seq("(", optional(sep1($.annotation_arg, ",")), optional(","), ")"),
        ),
      ),
    annotation_arg: ($) =>
      seq(
        // #3191: `by:` is a label here (`@indexed(by: f)`), and `by` is also a
        // contextual identifier a value may start with.
        optional(seq(field("label", choice($.identifier, $._contextual_identifier)), ":")),
        field("value", $._expression),
      ),

    // v0.5 `on call`; v0.44 `on GET("path")` / `on schedule("expr")` /
    // `on message(...)` — the protocol lives on the service header.
    handler: ($) =>
      choice(
        $.call_handler,
        $.http_handler,
        $.cron_handler,
        $.queue_handler,
        // Queue-batch-handler track (#3882): `on batch` takes a `from queue`
        // consumer's whole decoded batch.
        $.batch_handler,
        // #3517: `on trace(events: List[TraceEvent]) -> Effect[()] { … }`.
        $.trace_handler,
        // v0.103/v0.106: WebSocket lifecycle handlers. `on message` reuses the
        // queue-handler shape (the protocol on the service header disambiguates).
        $.ws_open_handler,
        $.ws_close_handler,
        // Events track, slice 0 (spine #936): a `from Events(E)` service's
        // one handler.
        $.event_handler,
        // #2341 (L4, decision C): a `from http` service's rendering of the
        // router's own rejections.
        $.rejected_handler,
      ),
    // #2341 (L4, decision C): `on rejected(why: BoundaryRejection) ->
    // HttpResult[()] { … }`. The generic handler shape; the checker refuses a
    // `by`/`given` and checks the parameter and return type.
    rejected_handler: ($) =>
      seq(
        "on",
        "rejected",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    // Events track, slice 0 (spine #936): `on event(e: E) -> Effect[()] { … }`
    // — a `from Events(E)` subscriber's one handler. Same generic shape as
    // every other handler form (params/by/given/body all uniform); the
    // checker verifies the param count/type against the service header.
    event_handler: ($) =>
      seq(
        "on",
        "event",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    call_handler: ($) =>
      seq(
        "on",
        "call",
        optional(field("method", $.identifier)),
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    // #5733: `on timer <name>(<payload>) -> Effect[()] { … }`, an agent's own future work. `timer` is
    // contextual. The grammar admits a `by` clause, which the compiler refuses.
    timer_handler: ($) =>
      seq(
        "on",
        "timer",
        field("name", $.identifier),
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    // v0.44: `on GET("/path") (params) -> …` — the method-builder collapses
    // verb+route into one config expression in the handler-config slot.
    http_handler: ($) =>
      seq(
        "on",
        field("method", $.http_method),
        "(",
        field("path", $.string_literal),
        ")",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    // #3752 (D7): `ANY` declares a pass-through route.
    http_method: () => choice("GET", "POST", "PUT", "PATCH", "DELETE", "ANY"),
    // v0.44: `on schedule("<expr>") (at: Int?) -> Effect[Result[(), E]] { … }`.
    cron_handler: ($) =>
      seq(
        "on",
        "schedule",
        "(",
        // #3875: a string literal, or the name of a constant that is one.
        field("schedule", choice($.string_literal, $.identifier)),
        ")",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    // v0.44: `on message(m: T) -> Effect[QueueResult] { … }`. The queue binding
    // lives on the service header (`from queue("name")`).
    queue_handler: ($) =>
      seq(
        "on",
        "message",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    // Queue-batch-handler track (#3882): `on batch(items: List[Queued[T]]) ->
    // Effect[BatchResult] { … }`. `batch` is contextual, like `open`/`close`
    // (resolved by `word`): an ordinary identifier everywhere else.
    batch_handler: ($) =>
      seq(
        "on",
        "batch",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    // #3517: a `from tail` service's one handler. `trace` is contextual.
    trace_handler: ($) =>
      seq(
        "on",
        "trace",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    // v0.103/v0.106: `on open` / `on close` lifecycle handlers of a
    // `from websocket` service. `open`/`close` are contextual (resolved by
    // `word`). `on message` (the inbound-frame handler) reuses queue_handler.
    ws_open_handler: ($) =>
      seq(
        "on",
        "open",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    ws_close_handler: ($) =>
      seq(
        "on",
        "close",
        "(",
        optional(sep1($.param, ",")),
        optional(","),
        ")",
        "->",
        field("return_type", $._type_ref),
        optional(field("by", $.by_clause)),
        optional(field("given", $.given_clause)),
        field("body", $.block),
      ),
    given_clause: ($) =>
      // v0.15: a capability may be a bare local name or a dotted cross-context
      // reference (`B.Cap` / `platform.time.Clock`). #3959: or a commons
      // function's capability parameter, `Store: Kv`.
      seq(
        "given",
        sep1(field("capability", choice($.qualified_name, $.capability_parameter)), ","),
      ),

    // #3959: a capability parameter, `Name: Kind` — a name for the instance a
    // caller binds, bounded by an instantiable kind.
    capability_parameter: ($) =>
      seq(field("name", $.identifier), ":", field("bound", $.identifier)),

    // #3959: a call's capability bindings, after its ordinary arguments:
    // `given Store = Sessions, To = Archive`. No trailing comma follows them.
    capability_bindings: ($) => seq("given", sep1($.capability_binding, ",")),

    capability_binding: ($) =>
      seq(field("parameter", $.identifier), "=", field("value", $.qualified_name)),

    // v0.45: an actor declaration — a boundary contract. Normal form
    // `actor Name { auth = Scheme (, identity = Type)? }`. The refinement form
    // `actor Admin = Base where <predicate>` narrows a base actor by an
    // admission predicate (`actor Admin = User where claims.getBool("admin") == Some(true)`).
    //
    // #548: the predicate is a full `_expression`, matching what the compiler
    // parses (a general expression). It is *not* the type-refinement catalogue
    // (`Matches`/`InRange`/…, rule `refinement`). As with function contracts, the
    // grammar parses the broad expression and a static-semantics rule restricts it:
    // over a `Bearer` or `Oidc` actor it is an ordinary pure `Bool` expression over
    // `identity` and `claims`; over `Caller`, `Producer` or `Sender` it is a closed
    // descriptor (`IsContext(…)`, `Dmarc(…)`); the retired claim catalogue is
    // `bynk.actor.claim_predicate_retired`. See spec §5 / grammar reference for the
    // three `where` predicate tiers.
    actor_decl: ($) =>
      seq(
        "actor",
        field("name", $.identifier),
        choice(
          seq(
            "{",
            "auth",
            "=",
            field("scheme", $.scheme),
            // v0.47: the Bearer scheme takes a `(secret = "<env>")` config.
            // v0.51: generalised to keyed args — `Scheme(key = value, …)` with
            // string or integer values (Signature: secret/header/timestamp +
            // integer tolerance).
            optional(field("config", $.scheme_config)),
            // ADR 1204: entries are separated by commas or newlines; the grammar is permissive
            // about which, and the compiler reports a missing separator.
            optional(","),
            optional(seq("identity", "=", field("identity", $._type_ref), optional(","))),
            repeat(seq(field("envelope", $.envelope_field), optional(","))),
            "}",
          ),
          seq(
            "=",
            field("base", $.identifier),
            "where",
            field("predicate", $._expression),
          ),
        ),
      ),
    // `envelope event: EventName = Header("X-GitHub-Event")`: a header a webhook actor names, read
    // once its signature is verified.
    envelope_field: ($) =>
      seq(
        "envelope",
        field("name", $.identifier),
        ":",
        field("type", $._type_ref),
        "=",
        field("source", $.identifier),
        "(",
        field("argument", $.string_literal),
        ")",
      ),
    // The closed, compiler-known scheme set. `None`/`Internal` are zero-crypto;
    // `Bearer` (JWT/HS256), `Signature` (HMAC over the body), and `Oidc`
    // (JWKS/RS256+ES256) are compiler-generated verifiers. #3939: `ApiKey` verifies an opaque
    // key against the digests its generated agents store.
    scheme: () =>
      choice("None", "Internal", "Bearer", "Signature", "Oidc", "Foreign", "SignedCookie", "ApiKey"),
    // v0.51: the keyed-args scheme config — `(key = value, …)`. Values are
    // string or integer literals; the checker validates which keys each scheme
    // admits (Bearer: secret; Signature: secret/header/timestamp/tolerance).
    scheme_config: ($) =>
      seq(
        "(",
        sep1($.scheme_arg, ","),
        ")",
      ),
    // #3386: `12.hours` in a scheme config.
    scheme_duration: ($) => seq($.number_literal, ".", $.identifier),
    scheme_arg: ($) =>
      seq(
        field("key", $.identifier),
        "=",
        field(
          "value",
          choice(
            $.string_literal,
            $.number_literal,
            // #3386: a duration (`ttl = 12.hours`) or a bare variant name
            // (`sameSite = Lax`).
            $.scheme_duration,
            $.identifier,
            // #3938: a flag (`sessions = true`).
            $.boolean_literal,
          ),
        ),
      ),
    // v0.45: the handler `by <binder>: <Actor>` clause — sits after the protocol
    // config and before the parameters.
    // v0.50: the binder is optional — `by <Actor>` (verify, don't capture the
    // identity) or `by <binder>: <Actor>` (capture it).
    // v0.52: the actor position is a `|`-separated list. One name is the
    // ordinary single-actor handler; more than one is an ordered sum of peer
    // actors (`by who: User | Visitor`), resolved first-wins.
    by_clause: ($) =>
      seq(
        "by",
        optional(seq(field("binder", $.identifier), ":")),
        field("actor", $.identifier),
        repeat(seq("|", field("actor", $.identifier))),
      ),

    // -- v0.7: test bodies --

    // v0.118 (testing track slice 6): a test-scope stub for one capability
    // operation — `stub Cap.op(<arg pattern>, …) <rhs>`. Only admitted inside a
    // suite/case body. An arg pattern is `_` (any) or a value expression; the
    // right-hand side is `returns <expr> [after <expr>]`, `returns each [ <outcome>, … ]`
    // (a scripted sequence, where an outcome is `fails` or an expr), `fails`,
    // `never`, or (#3894, a consumed service's) `rejected <Refusal>`, `faulted`
    // or `unreachable`.
    // `returns`/`each`/`fails` are contextual words. Keyword `stub` since the
    // keyword-hygiene batch (#548); formerly a pun on `provides`.
    stub_clause: ($) =>
      seq(
        "stub",
        field("cap", $.identifier),
        ".",
        // #3892: a consumed service is named by its context's qualified path
        // (`stub shop.pay.authorise(_) …`), so more dotted segments may precede
        // the operation.
        repeat(seq(field("path", $.identifier), ".")),
        field("op", $.identifier),
        // #3945: a generic operation's type arguments, `stub Cap.op[T](…)`.
        optional(seq("[", sep1(field("type_arg", $._type_ref), ","), "]")),
        "(",
        optional(
          seq(
            sep1(field("arg", choice(alias("_", $.wildcard), $._expression)), ","),
            optional(","),
          ),
        ),
        ")",
        choice(
          seq(
            "returns",
            "each",
            "[",
            optional(
              seq(
                sep1(field("outcome", choice("fails", $._expression)), ","),
                optional(","),
              ),
            ),
            "]",
          ),
          // #2683: `returns <v> after <d>` completes on the test clock once
          // `d` has passed; `never` does not complete. `after` and `never` are
          // contextual words.
          seq(
            "returns",
            field("value", $._expression),
            optional(seq("after", field("after", $._expression))),
          ),
          "fails",
          "never",
          // #5419: `connects { read … write … reset }` scripts the peer of a scoped
          // operation's connection. The step words are contextual.
          seq("connects", "{", repeat(seq($.script_step, optional(","))), "}"),
          // #3894: a consumed service's call that was refused, whose handler
          // faulted, or whose outcome is unknown. Contextual words.
          seq("rejected", field("refusal", $.identifier)),
          "faulted",
          "unreachable",
        ),
      ),
    // #5419: one step of a `connects` script.
    script_step: ($) =>
      choice(
        seq("read", field("data", $._expression)),
        seq("write", field("data", $._expression)),
        "reset",
        "close",
        "hang",
      ),
    // #2134: a suite- or case-scoped `env { NAME = "value" … }` clause — the
    // variables and secrets the suite's participants see. `env` is contextual:
    // a keyword only at the head of a suite or case body member. Values are
    // expressions here; the checker requires a `String` literal.
    env_clause: ($) =>
      seq("env", "{", repeat(seq($.env_entry, optional(","))), "}"),
    env_entry: ($) =>
      seq(field("name", $.identifier), "=", field("value", $._expression)),

    // v0.118: an optional `as <tier>` classifier plus a body of leading
    // `stub` (and #2134 `env`) clauses, then the ordinary statements and tail. The tier words
    // (`unit`/`integration`/`system`) are contextual, as on `suite_decl`.
    case: ($) =>
      seq(
        "case",
        field("name", $.string_literal),
        optional(seq("as", field("tier", choice("unit", "integration", "system")))),
        "{",
        repeat(choice($.stub_clause, $.env_clause)),
        repeat($._statement),
        optional(field("tail", $._expression)),
        "}",
      ),

    // v0.114 (testing track slice 2): a generative `property` — its body is a
    // single `for all` binder over generated inhabitants of each binding's type.
    property_decl: ($) =>
      seq(
        "property",
        field("name", $.string_literal),
        "{",
        field("forall", $.for_all),
        "}",
      ),

    // `for all x: T, y: U where <pred> { … expect … }` — the generated bindings,
    // an optional `where` filter, and the predicate body.
    for_all: ($) =>
      seq(
        "for",
        "all",
        $.for_all_binding,
        repeat(seq(",", $.for_all_binding)),
        optional(seq("where", field("filter", $._expression))),
        field("body", $.block),
      ),

    for_all_binding: ($) =>
      seq(field("name", $.identifier), ":", field("type", $._type_ref)),

    // -- Block & statements --

    // A block is a run of statements ending in a tail expression (the block's
    // value). The tail is optional because a test body may end in a statement
    // such as a bare `assert`.
    block: ($) =>
      seq("{", repeat($._statement), optional(field("tail", $._expression)), "}"),

    // `assert` is an expression (v0.9.1) but also appears in statement
    // position within a test body (an expression-statement of type `()`).
    _statement: ($) =>
      choice(
        $.let_stmt,
        $.effect_let_stmt,
        $.let_else_stmt,
        $.do_stmt,
        $.assign_stmt,
        $.advance_stmt,
        $.seed_stmt,
        $.fire_stmt,
        $.par_stmt,
        prec(1, $.expect_expr),
      ),

    let_stmt: ($) =>
      seq(
        "let",
        field("name", $._binding_name),
        optional(seq(":", field("type", $._type_ref))),
        "=",
        field("value", $._expression),
      ),
    effect_let_stmt: ($) =>
      seq(
        "let",
        field("name", $._binding_name),
        optional(seq(":", field("type", $._type_ref))),
        "<-",
        field("value", $._expression),
        // v0.182 (#664): an optional call-site actor clause — the test-body form
        // `let x <- <service address> by <Actor>(<identity>)`. Distinct from
        // `by_clause` (the handler form): the identity is an argument, not a
        // binder, and there is no actor sum.
        optional(field("principal", $.call_site_actor)),
      ),
    // #2010: `let <pattern> (= | <-) <value> else <block>` or
    // `… else match { <arms> }`. The `else` is the value of the rest of the
    // enclosing block when the pattern does not match. The Rust parser reads a
    // bare name after `let` as a binding, never a pattern; this grammar is more
    // lenient (a bare-name `variant_pattern` is admitted) because the compiler,
    // not the highlighter, reports `bynk.parse.let_else_on_binding`.
    let_else_stmt: ($) =>
      choice(
        seq(
          "let",
          field(
            "pattern",
            choice(
              $._let_pattern,
              alias($._let_or_pattern, $.or_pattern),
              alias($._let_as_pattern, $.as_pattern),
            ),
          ),
          field("bind", choice("=", "<-")),
          field("value", $._expression),
          optional(field("principal", $.call_site_actor)),
          "else",
          field("else", choice($.block, $.let_else_match)),
        ),
        // #2654 (patterns track, slice 2): `let Item { sku, .. } = item` — the
        // `else` is optional when the pattern is a record pattern (the compiler further
        // requires it to be irrefutable, `let_pattern_without_else`; whether a
        // field's sub-pattern is a binding or a variant is a matter of
        // capitalisation, which this grammar cannot see). Parentheses around
        // the pattern are transparent.
        seq(
          "let",
          field("pattern", choice($.record_pattern, alias($._let_paren_record_pattern, $.paren_pattern))),
          field("bind", choice("=", "<-")),
          field("value", $._expression),
          optional(field("principal", $.call_site_actor)),
          optional(seq("else", field("else", choice($.block, $.let_else_match)))),
        ),
      ),
    _let_paren_record_pattern: ($) => seq("(", $.record_pattern, ")"),
    // #3971: `let Some(x) as y = …` — `as` after a pattern that may open a `let … else`.
    _let_as_pattern: ($) =>
      prec.left(2, seq(field("pattern", $._let_pattern), "as", field("name", $.identifier))),
    // #2010: the patterns that may open a `let … else`, mirroring the Rust
    // parser's `let_pattern_ahead`: a literal, a parenthesised pattern, or a
    // variant with a payload or a qualifier. A bare name stays a binding (and
    // a bare `_` a discard), so `let x = …` is never ambiguous here.
    _let_pattern: ($) =>
      choice(
        $.int_range,
        $.literal_pattern,
        $.paren_pattern,
        $.list_pattern,
        alias($._let_variant_pattern, $.variant_pattern),
      ),
    // `let Ok(x) | Err(x) = …`: an or-chain whose first alternative opens a
    // pattern; the rest are any patterns.
    // #2654: a record pattern may open the chain too (`let Item { .. } | …`),
    // though on its own it is the `else`-less alternative of `let_else_stmt`.
    _let_or_pattern: ($) =>
      prec.left(1, seq(choice($._let_pattern, $.record_pattern), "|", $._pattern)),
    _let_variant_pattern: ($) => {
      const payload = seq("(", optional(sep1($._pattern_binding, ",")), optional(","), ")");
      return prec.right(
        choice(
          seq(
            field("type", $.identifier),
            ".",
            field("variant", $.identifier),
            optional(payload),
          ),
          seq(field("variant", $.identifier), payload),
        ),
      );
    },
    // #2010: the `else match { <arms> }` form, whose arms cover the values the
    // `let` pattern does not.
    let_else_match: ($) => seq("match", "{", repeat($.match_arm), "}"),
    // v0.182 (#664): `by <Actor>` (unit identity) or `by <Actor>(<identity>)`;
    // #2380: `by <Actor>(<identity>, <claims>)` for an `Oidc` actor.
    // `prec.right` so an immediately-following `(` is taken as the identity
    // argument rather than starting a fresh token sequence.
    call_site_actor: ($) =>
      prec.dynamic(
        1,
        prec.right(
        seq(
          "by",
          field("actor", $.identifier),
          // #2380 (L5): an `Oidc` principal may pass its token's claims second.
          optional(
            seq(
              "(",
              field("identity", $._expression),
              optional(seq(",", field("claims", $._expression))),
              ")",
            ),
          ),
        ),
        ),
      ),
    // v0.146 (ADR 0170): `do expr` — perform a unit effect as a statement
    // (the binder-free `let _ <- expr` for an `Effect[()]`).
    do_stmt: ($) => seq("do", field("value", $._expression)),
    // v0.81 (storage track): `name := expr` — a `Cell` store write.
    assign_stmt: ($) =>
      seq(
        field("target", choice($.identifier, $._contextual_identifier)),
        ":=",
        field("value", $._expression),
      ),
    // #2137: `advance Clock by <Duration>` — move the test harness's clock. The
    // compiler admits it only in a `case` body and only on `Clock`; `advance`
    // is contextual.
    advance_stmt: ($) =>
      seq(
        "advance",
        field("capability", $.identifier),
        "by",
        field("amount", $._expression),
      ),

    // #5157: `seed <instance> raw <json>` or `seed <instance> at <N> { … }` — write an agent instance's stored record before the
    // case first touches it. The compiler admits it only in a `case` body, on `Agent(key)`;
    // `seed` and `raw` are contextual.
    seed_stmt: ($) =>
      seq(
        "seed",
        field("instance", $._expression),
        choice(
          seq("raw", field("record", $._expression)),
          // `at <N> { field: value, … }`: the record a build at version N wrote, checked against the lock.
          seq(
            "at",
            field("version", $.number_literal),
            "{",
            optional(sep1($.field_init, ",")),
            optional(","),
            "}",
          ),
        ),
      ),

    // #5733: `fire <instance>.<timer>(<payload>)` runs one timer's handler now. The compiler admits it
    // only in a `case` body, on a timer of an instance; `fire` is contextual.
    fire_stmt: ($) => seq("fire", field("timer", $._expression)),

    // #2640 (concurrent effects, slice 0): `par { let a <- e1  let b <- e2 }` —
    // issue every effect, then wait for them all. `par` is contextual: it opens
    // a statement only before `{`. The grammar stays permissive about the
    // block's contents (any statement parses); the compiler admits only
    // `let x <- e` and `do e` (`bynk.par.invalid_statement`).
    par_stmt: ($) => seq("par", "{", repeat($._par_statement), "}"),

    // Any statement but `let … else`, which would take the rest of the block as
    // its arm and so has no room inside a `par` (the compiler's parser refuses
    // it with `bynk.par.invalid_statement`).
    _par_statement: ($) =>
      choice(
        $.let_stmt,
        $.effect_let_stmt,
        $.do_stmt,
        $.assign_stmt,
        $.advance_stmt,
        $.seed_stmt,
        $.fire_stmt,
        $.par_stmt,
        prec(1, $.expect_expr),
      ),

    // A let/effect-let may bind the discard name `_`.
    _binding_name: ($) => choice($.identifier, alias("_", $.wildcard)),

    // -- Expressions --

    _expression: ($) =>
      choice(
        $.if_expr,
        $.match_expr,
        $.is_expr,
        $.expect_expr,
        $.binary_expr,
        $.unary_expr,
        $._primary,
      ),

    // v0.9.1: `assert` is an expression of type `()`.
    // v0.117 (testing track slice 5): `expect` also admits an observation over a
    // capability seam (`expect Cap.op called …`), sitting ahead of the ordinary
    // predicate. The subject `Cap.op` overlaps a `field_access`, so the matcher
    // words disambiguate contextually.
    expect_expr: ($) =>
      prec.right(
        PREC.expect,
        seq(
          "expect",
          field(
            "cond",
            choice($.observation_expr, $.faults_expr, $.snapshot_expr, $._expression),
          ),
        ),
      ),

    // #1706: a fault claim — `expect <call> faults` holds when awaiting the
    // call throws. `faults` is contextual (an ordinary identifier elsewhere),
    // mirroring the compiler's trailing-word parse; an expression is never
    // followed by a bare identifier, so the word alone decides.
    // #1812: an optional call-site actor sits between the call and `faults`,
    // in the same position as on an effect-let (`by User("bob")`).
    faults_expr: ($) =>
      seq(
        field("call", $._expression),
        optional(field("principal", $.call_site_actor)),
        choice("faults", seq("violates", field("name", $.violates_name))),
      ),

    // #4035: `expect <call> violates <name>` holds when the named invariant,
    // transition or `@unique` constraint refused the call's commit. `violates`
    // is contextual, as `faults` is. The name is a dotted path: `name`,
    // `Agent.name` or `field.index`.
    violates_name: ($) =>
      prec.right(seq($.identifier, repeat(seq(".", $.identifier)))),

    // #2842: a snapshot claim — `expect <value> matches snapshot "<name>"`
    // compares the value's canonical JSON with a stored snapshot. `matches` and
    // `snapshot` are contextual, as `faults` is: an expression is never followed
    // by a bare identifier, so the words alone decide.
    snapshot_expr: ($) =>
      seq(
        field("value", $._expression),
        "matches",
        "snapshot",
        field("name", $.string_literal),
      ),

    // v0.117: an observation — a `Cap.op` seam reference followed by one of the
    // sugar matchers. `called` / `never` / `once` / `times` / `with` / `before`
    // are contextual (state-lexed as keywords only here; ordinary identifiers
    // elsewhere), mirroring the compiler's lookahead parse (DECISION F3).
    observation_expr: ($) =>
      seq(
        field("cap", $.identifier),
        ".",
        field("op", $.identifier),
        // #3945: `Cap.op[T] called …` observes one type argument of a generic operation.
        optional(seq("[", sep1(field("type_arg", $._type_ref), ","), "]")),
        choice(
          seq(
            "called",
            // An optional call-count matcher: `once` or `<n> times`.
            optional(choice("once", seq(field("count", $.number_literal), "times"))),
            optional(seq("with", field("predicate", $._expression))),
          ),
          seq("never", "called"),
          seq(
            "before",
            field("other_cap", $.identifier),
            ".",
            field("other_op", $.identifier),
          ),
        ),
      ),

    // v0.117: `trace(Cap.op)` — the escape hatch yielding the recorded calls as a
    // `List` of per-op records. A test-only builtin recognised by its
    // `trace ( Ident . Ident )` shape.
    trace_expr: ($) =>
      prec.dynamic(
        1,
        seq(
          "trace",
          "(",
          field("cap", $.identifier),
          ".",
          field("op", $.identifier),
          ")",
        ),
      ),

    // v0.146 (ADR 0170): `else` is optional. A missing `else` defaults to a
    // unit branch (legal only for a unit then-branch, enforced by the checker).
    // #2010: `prec.right` settles the dangling `else` in
    // `let P = if c { … } else …` the way the Rust parser does: the `if`
    // takes the `else`. (No other rule could follow an `if` with `else`.)
    if_expr: ($) =>
      prec.right(
        seq(
          "if",
          field("cond", $._expression),
          field("then", $.block),
          optional(seq("else", field("else", choice($.if_expr, $.block)))),
        ),
      ),

    match_expr: ($) =>
      seq(
        "match",
        field("disc", $._expression),
        "{",
        repeat($.match_arm),
        "}",
      ),
    // Arms are newline-separated; a trailing comma is permitted but not
    // required.
    match_arm: ($) =>
      prec.right(
        seq(
          // #472: `refined_pattern` is admitted only here — the top-level
          // pattern of a match arm — not through `_pattern` generally, so it
          // stays unreachable from `is_expr` and from nested payload
          // positions (`_pattern_binding`). Both of those sit in
          // expression-continuable contexts (`&&`, `(`, …) where
          // `refinement`'s own `&&`-joined predicate list becomes ambiguous
          // with the surrounding expression grammar; a match arm's pattern is
          // always followed by a fixed terminator (`if`/`=>`), so no such
          // ambiguity exists here. This also matches the semantic scope
          // (v1: no nested/`is`-position refined patterns).
          field("pattern", choice($._pattern, $.refined_pattern)),
          // v0.145 (ADR 0169): an optional trailing `if <Bool-expr>` guard,
          // between the pattern and `=>`, gating the arm over its bindings. The
          // `if` reuses the existing keyword token (already highlighted).
          optional(seq("if", field("guard", $._expression))),
          "=>",
          // `_expression` already includes `block` via `_primary`, so a
          // `{ … }` arm body is covered without a separate alternative.
          field("body", $._expression),
          optional(","),
        ),
      ),
    // v1 (#472) admits only a wildcard `_` as the refined inner form —
    // `parse_pattern_where_suffix` rejects anything else with
    // `bynk.parse.refined_pattern_inner` ("a refined pattern's inner form
    // must be `_` in this version"); binding a refined value is unbuilt.
    refined_pattern: ($) =>
      seq(field("inner", $.wildcard_pattern), "where", field("predicate", $.refinement)),

    _pattern: ($) =>
      choice(
        $.wildcard_pattern,
        $.int_range,
        $.literal_pattern,
        $.variant_pattern,
        $.record_pattern,
        $.list_pattern,
        $.or_pattern,
        $.as_pattern,
        $.paren_pattern,
      ),
    // #3971: `pattern as name` binds the whole value the pattern matched. It
    // binds tighter than `|` (`A | B as x` is `A | (B as x)`; `(A | B) as x`
    // binds either alternative), so its precedence is above `or_pattern`'s.
    // Never reachable from `refined_pattern`, whose inner form is `_` alone.
    as_pattern: ($) =>
      prec.left(
        2,
        seq(field("pattern", $._pattern), "as", field("name", $.identifier)),
      ),
    // #2641 (patterns track, slice 1): `Order { status: Paid, total, .. }`. Always
    // open, with the trailing `..` mandatory so that adding a field to the record
    // never breaks a pattern — the rule `event_pattern` already applies to
    // events. A field is a bare name (binding it to a local of the same name) or
    // `name: pattern`. After `is` a record pattern must be parenthesised (see
    // `_is_pattern`), because there the `{` would also open the `if`'s block.
    record_pattern: ($) =>
      seq(
        field("type", $.identifier),
        "{",
        repeat(seq($.record_pattern_field, ",")),
        "..",
        "}",
      ),
    // #2680 (patterns track, slice 4): `[]`, `[p, …]`, `[p, …, ..]`,
    // `[p, …, ..rest]`. The rest marker is last and at most once; `..` takes a
    // name or nothing (a literal after it is reserved for range patterns, and
    // the compiler reports it). It needs no parentheses after `is`, where the
    // pattern closes at `]`.
    list_pattern: ($) =>
      seq(
        "[",
        repeat(seq($._pattern, ",")),
        optional(choice($._pattern, seq($.list_rest, optional(",")))),
        "]",
      ),
    list_rest: ($) => seq("..", optional(field("name", $.identifier))),
    record_pattern_field: ($) =>
      choice(
        seq(field("name", $.identifier), ":", field("pattern", $._pattern)),
        field("name", $.identifier),
      ),
    // #2641: the patterns an `is` accepts without parentheses — `_pattern`
    // without a record pattern at its tail, at the top level or as an
    // or-alternative. Parenthesised, a record pattern is allowed anywhere (the
    // hand-written parser's `is_pattern_tail` restriction).
    _is_base_pattern: ($) =>
      choice(
        $.wildcard_pattern,
        $.literal_pattern,
        $.variant_pattern,
        $.list_pattern,
        $.paren_pattern,
        alias($._is_as_pattern, $.as_pattern),
      ),
    // #3971: after `is`, `as` follows a base pattern; a record pattern needs
    // its parentheses, as everywhere in that position.
    _is_as_pattern: ($) =>
      prec.left(
        2,
        seq(field("pattern", $._is_base_pattern), "as", field("name", $.identifier)),
      ),
    _is_pattern: ($) =>
      choice($._is_base_pattern, alias($._is_or_pattern, $.or_pattern)),
    _is_or_pattern: ($) =>
      prec.left(1, seq($._is_pattern, "|", $._is_base_pattern)),
    // #474 §2.3.4: `p₁ | p₂ | … | pₙ` — an or-pattern, left-associative;
    // matches if any alternative matches. `|` is a pattern-position operator
    // only — not a valid expression operator, and lexically distinct from
    // boolean `||` — so there is no ambiguity with the surrounding
    // `is`/match-arm productions.
    or_pattern: ($) => prec.left(1, seq($._pattern, "|", $._pattern)),
    // #474 §2.3.6: parentheses around a pattern are transparent grouping —
    // `is (Held(...) | Confirmed(...))` — recommended for readability around
    // an or-pattern but not otherwise meaningful; `is` already greedily
    // parses one whole pattern, `|`-chain included, with or without them.
    // #472: also never admits `refined_pattern` inside (mirrors `is_expr` —
    // a refined pattern can only ever be a match arm's outermost pattern,
    // never nested, parenthesized, or one alternative of an outer `|`-chain).
    paren_pattern: ($) => seq("(", $._pattern, ")"),
    wildcard_pattern: () => "_",
    // #2699 (patterns track, slice 5; events slice 4b, #990): an inclusive
    // integer range — `lo..hi`, `lo..` or `..hi`, each bound an optionally
    // negative `Int` literal. One production shared by match patterns and
    // `via schema(...)`. A bare `..` is never a range (it is `list_rest`), and
    // `0..9` lexes as `number_literal ".." number_literal` since a float needs
    // a digit on both sides of its `.`.
    int_range: ($) => {
      // Spelled out in each position (not a shared rule), so the parser does
      // not have to reduce a bound before it can tell a range from a literal.
      const bound = seq(optional("-"), $.number_literal);
      return choice(
        // Right-associative: after `x is 5..` a `-` is the high bound's sign
        // (the hand-written parser reads it greedily), never a subtraction.
        prec.right(
          seq(
            field("lo", bound),
            "..",
            optional(field("hi", bound)),
          ),
        ),
        seq("..", field("hi", bound)),
      );
    },
    // v0.130 §2.3.4: a literal pattern — an integer (optionally negated), a
    // string, or a boolean (ADR 0001), and a `Decimal` or `Float` literal (#3973); no `()`.
    literal_pattern: ($) =>
      choice(
        seq(optional("-"), $.number_literal),
        // #3973: a `Decimal` literal matches by value; a `Float` literal parses so the checker
        // can say why it is refused (`bynk.types.float_literal_pattern`).
        seq(optional("-"), $.decimal_literal),
        seq(optional("-"), $.float_literal),
        $.string_literal,
        $.boolean_literal,
      ),
    // The variant name is an `identifier`, not `constant_name`: because
    // `word` unifies all word-shaped lexemes to `identifier`, a `constant_name`
    // here can never out-lex `identifier` after `is`/`=>`, which previously
    // mis-parsed `x is Miss` as a `type.` prefix awaiting a dot. Capitalisation
    // is recovered in the highlight query, not the grammar.
    variant_pattern: ($) =>
      prec.right(
        seq(
          optional(seq(field("type", $.identifier), ".")),
          field("variant", $.identifier),
          optional(
            seq(
              "(",
              optional(sep1($._pattern_binding, ",")),
              optional(","),
              ")",
            ),
          ),
        ),
      ),
    // v0.145 (ADR 0169, decision B): a variant payload matches its field against
    // a full sub-`_pattern` (one recursion point), so `Some(Ok(x))` /
    // `Err(PollClosed)` parse as nested `variant_pattern` nodes rather than flat
    // bindings. A bare lowercase identifier is a payload-less `variant_pattern`
    // (a binding, recovered in the highlight query by capitalisation); `_` is a
    // `wildcard_pattern`; an uppercase-led one discriminates a nested variant.
    _pattern_binding: ($) =>
      choice(
        $.named_binding,
        $._pattern,
      ),
    named_binding: ($) =>
      seq(field("field", $.identifier), ":", field("name", $._pattern)),

    is_expr: ($) =>
      prec.left(
        PREC.is,
        seq(field("value", $._expression), "is", field("pattern", $._is_pattern)),
      ),

    binary_expr: ($) =>
      choice(
        // v0.80: `P implies Q` — right-associative, lowest precedence.
        prec.right(PREC.implies, seq($._expression, "implies", $._expression)),
        prec.left(PREC.or, seq($._expression, "||", $._expression)),
        prec.left(PREC.and, seq($._expression, "&&", $._expression)),
        prec.left(PREC.cmp, seq($._expression, choice("==", "!="), $._expression)),
        prec.left(
          PREC.rel,
          seq($._expression, choice("<", "<=", ">", ">="), $._expression),
        ),
        prec.left(PREC.add, seq($._expression, choice("+", "-"), $._expression)),
        prec.left(PREC.mul, seq($._expression, choice("*", "/"), $._expression)),
      ),

    unary_expr: ($) =>
      prec.right(PREC.unary, seq(choice("!", "-"), $._expression)),

    _primary: ($) =>
      choice(
        $.lambda_expr,
        $.paren_expr,
        $.method_call,
        $.field_access,
        $.call,
        $.record_construction,
        $.anon_record,
        $.record_spread,
        $.question_expr,
        $.ok_expr,
        $.err_expr,
        $.some_expr,
        $.none_expr,
        $.effect_pure_expr,
        $.val_expr,
        $.wire_expr,
        $.trace_expr,
        $.list_literal,
        $.block,
        $.number_literal,
        $.float_literal,
        $.decimal_literal,
        $.string_literal,
        $.html_string,
        $.sql_string,
        $.boolean_literal,
        $.unit_literal,
        $.self_expr,
        $.identifier,
        $._contextual_identifier,
      ),

    // `trace`, `advance`, `fire`, `par` and `by` are contextual in the compiler — ordinary
    // identifiers outside `trace(Cap.op)` / `advance Clock by …` / an actor
    // clause (`by` is a clause word only before the actor it names, #3191). Here, as
    // `word`-shaped literals, they are extracted as keyword tokens, and where an
    // identifier and the keyword are both valid (an expression or statement
    // head) the keyword always wins the lex. Re-admit the keyword token as an
    // `identifier` in exactly those positions. The next tokens decide: `advance`
    // followed by an identifier can only open an `advance_stmt`, and `trace (`
    // is a declared conflict that `trace_expr`'s dynamic precedence settles.
    _contextual_identifier: ($) =>
      alias(choice("trace", "advance", "seed", "raw", "fire", "par", "by"), $.identifier),

    // v0.20a: a lambda — `(params) => expr | block`. Conflicts with
    // paren_expr/unit_literal until the `=>` disambiguates (GLR conflict
    // declared below).
    lambda_expr: ($) =>
      seq(
        "(",
        optional(sep1($.lambda_param, ",")),
        ")",
        "=>",
        field("body", choice($._expression, $.block)),
      ),

    // #2712 (patterns track, slice 6): a parameter is a name with an optional
    // annotation, or an unannotated record pattern whose fields are bindings.
    lambda_param: ($) =>
      choice(
        seq(
          field(
            "name",
            choice($.identifier, $._contextual_identifier, alias("_", $.wildcard)),
          ),
          optional(seq(":", field("type", $._type_ref))),
        ),
        field("pattern", alias($._lambda_record_pattern, $.record_pattern)),
        // #3971: `(Item { sku, .. } as item) => …`
        field("pattern", alias($._lambda_as_pattern, $.as_pattern)),
      ),
    _lambda_as_pattern: ($) =>
      seq(
        field("pattern", alias($._lambda_record_pattern, $.record_pattern)),
        "as",
        field("name", $.identifier),
      ),
    // The irrefutable subset a lambda parameter admits: each field is a bare
    // name, `name: binding`, `name: _`, or a nested such pattern. (A bare
    // capitalised name is a variant, a refutable pattern the compiler reports.)
    _lambda_record_pattern: ($) =>
      seq(
        field("type", $.identifier),
        "{",
        repeat(seq(alias($._lambda_record_field, $.record_pattern_field), ",")),
        "..",
        "}",
      ),
    _lambda_record_field: ($) =>
      choice(
        seq(
          field("name", $.identifier),
          ":",
          field(
            "pattern",
            choice(
              $._lambda_field_binding,
              $.wildcard_pattern,
              alias($._lambda_record_pattern, $.record_pattern),
            ),
          ),
        ),
        field("name", $.identifier),
      ),
    _lambda_field_binding: ($) => $.identifier,

    paren_expr: ($) => seq("(", $._expression, ")"),

    // Higher precedence than `field_access`: when a `(` follows `recv.name`,
    // shift into the call; when it doesn't, fall back to field access. This is
    // what lets `Reps.of(n)` be a call while `p.x` is a field access.
    // `method_call` also subsumes the old `constructor_call` (`Type.method(…)`).
    method_call: ($) =>
      prec.left(
        PREC.postfix + 1,
        seq(
          field("receiver", $._primary),
          ".",
          field("method", $.identifier),
          // v0.22b: optional explicit type arguments on a qualified static —
          // `Json.decode[T](…)` (same-line rule as `call` type application).
          optional(seq(alias($._type_app_open, "["), sep1(field("type_arg", $._type_ref), ","), "]")),
          "(",
          optional(sep1(field("arg", $._expression), ",")),
          optional(","),
          ")",
        ),
      ),

    field_access: ($) =>
      prec.left(
        PREC.postfix,
        seq(field("receiver", $._primary), ".", field("field", $.identifier)),
      ),

    call: ($) =>
      choice(
        prec.left(
          PREC.postfix,
          seq(
            field("name", choice($.identifier, $._contextual_identifier)),
            "(",
            optional($._call_arguments),
            ")",
          ),
        ),
        // v0.20a: explicit type arguments — `name[T, U](…)`. The `[` is the
        // same-line external token (#2700), so a list-pattern arm on the next
        // line is never read as a type application.
        seq(
          field("name", choice($.identifier, $._contextual_identifier)),
          alias($._type_app_open, "["),
          sep1(field("type_arg", $._type_ref), ","),
          "]",
          "(",
          optional($._call_arguments),
          ")",
        ),
      ),

    // A call's arguments, then (#3959) its capability bindings:
    // `f(x, y)`, `f(x, given S = A)`, `f(given S = A)`.
    _call_arguments: ($) =>
      choice(
        seq(
          sep1(field("arg", $._expression), ","),
          optional(choice(",", seq(",", field("bindings", $.capability_bindings)))),
        ),
        field("bindings", $.capability_bindings),
      ),

    // v0.20b: a list literal — `[a, b, c]`, optional trailing comma. A
    // *leading* `[` only; type application stays a postfix form on a callee
    // identifier (see `call`).
    list_literal: ($) =>
      seq(
        "[",
        optional(seq(sep1(field("element", $._expression), ","), optional(","))),
        "]",
      ),

    // #4403: the type may be read through a `uses` clause — `Y.Point { … }` by an
    // alias, `lib.y.Point { … }` by the commons' full name.
    // #5191: `{ field: value, … }` — an anonymous record, valid only as a value of a typed `seed`. The
    // compiler's parser refuses it elsewhere (`bynk.parse.expected_expression`); this grammar stays
    // permissive, as it is about every position-dependent rule.
    anon_record: ($) => seq("{", sep1($.anon_field, ","), optional(","), "}"),
    anon_field: ($) => seq(field("name", $.identifier), ":", field("value", $._expression)),
    record_construction: ($) =>
      seq(
        field("type", choice($.identifier, $.qualified_type_ref)),
        "{",
        optional(sep1($.field_init, ",")),
        optional(","),
        "}",
      ),
    field_init: ($) =>
      choice(
        seq(field("name", $.identifier), ":", field("value", $._expression)),
        field("shorthand", $.identifier),
      ),

    record_spread: ($) =>
      choice(
        seq(
          field("type", choice($.identifier, $.qualified_type_ref)),
          "{",
          "...",
          field("base", $._expression),
          repeat(seq(",", $.field_init)),
          optional(","),
          "}",
        ),
        seq(
          "{",
          "...",
          field("base", $._expression),
          repeat(seq(",", $.field_init)),
          optional(","),
          "}",
        ),
      ),

    question_expr: ($) =>
      prec.left(PREC.postfix, seq($._expression, "?")),

    ok_expr: ($) => seq("Ok", "(", $._expression, ")"),
    err_expr: ($) => seq("Err", "(", $._expression, ")"),
    some_expr: ($) => seq("Some", "(", $._expression, ")"),
    none_expr: () => "None",
    effect_pure_expr: ($) =>
      seq("Effect", ".", "pure", "(", $._expression, ")"),

    // v0.114 (was `Mock[T]`, v0.9.4): `Val[T]` test-context value fabrication.
    // The `[ … ]` here is the bracket syntax otherwise reserved for generics; in
    // expression position it carries the fabricated type. The optional argument
    // is either a parenthesised literal-/variant-pin or a brace record-override
    // (the latter reuses `field_init`, identical to record construction). The
    // test-context restriction is semantic and left to the LSP.
    val_expr: ($) =>
      prec.right(
        seq(
          "Val",
          "[",
          field("type", $._type_ref),
          "]",
          optional(field("arg", $.val_arg)),
        ),
      ),
    val_arg: ($) =>
      choice(
        seq("(", sep1(field("pin", $._expression), ","), optional(","), ")"),
        seq("{", optional(sep1($.field_init, ",")), optional(","), "}"),
      ),

    // Slice C: `Wire(<String>)` — a raw, pre-validation argument to a
    // `system`-tier service address. `prec.right` resolves the `(` against an
    // ordinary call. The test-context and `system`-tier restrictions are
    // semantic, left to the checker.
    wire_expr: ($) => prec.right(seq("Wire", "(", field("input", $._expression), ")")),

    self_expr: () => "self",

    // -- Tokens --

    identifier: () => /[A-Za-z][A-Za-z0-9_]*/,

    // Constant-style names (capitalised idents used as variant names).
    // Tree-sitter cannot enforce capitalisation at the lex level without
    // overshadowing `identifier`; we use a regex.
    constant_name: () => /[A-Z][A-Za-z0-9_]*/,

    number_literal: () => /[0-9]+(_[0-9]+)*/,
    // v0.21: a float literal — fraction with a digit on both sides of the
    // `.`, an exponent, or both. Longest-match keeps `1.toFloat()` lexing
    // as a method call on an integer literal.
    float_literal: () =>
      /[0-9]+(_[0-9]+)*\.[0-9]+(_[0-9]+)*([eE][+-]?[0-9]+(_[0-9]+)*)?|[0-9]+(_[0-9]+)*[eE][+-]?[0-9]+(_[0-9]+)*/,
    // #2622: a decimal literal - digits, an optional fraction, a trailing `d`.
    decimal_literal: () => /[0-9]+(_[0-9]+)*(\.[0-9]+(_[0-9]+)*)?d/,
    string_literal: ($) =>
      choice(
        seq(
          '"',
          // #2203: string text is one high-precedence immediate token, so a
          // `//` inside a string (a URL) is text, not a line comment.
          repeat(
            choice(
              token.immediate(prec(1, /[^"\\\n]+/)),
              $.escape_sequence,
              $.string_interpolation,
            ),
          ),
          '"',
        ),
        // #2619: a multi-line string. The opening `"""` is followed by a
        // newline, or (#2958) by a language tag and a newline; the body may
        // hold lone or doubled quotes; escapes and interpolation are those of
        // an ordinary string. (Indentation stripping is a value rule, not a
        // shape: the compiler checks it.)
        seq('"""', $._multiline_opener_rest, optional($.string_body), '"""'),
        // #2619: a raw string (`r"…"`, `r#"…"#`, `r"""…"""`): no escapes, no
        // interpolation.
        $.raw_string,
      ),
    // #3927 (typed HTML, slice 3): an `html"…"` or `html"""…"""` fragment. The prefix is part of
    // the opening token, so `html "x"` (an identifier and a string) is unchanged, and
    // `"""html` stays a language tag. The body is a string's: escapes and `\(expr)` holes.
    html_string: ($) =>
      choice(
        seq(
          token('html"'),
          repeat(
            choice(
              // Named, so that an editor can inject HTML into the markup between the holes.
              alias(token.immediate(prec(1, /[^"\\\n]+/)), $.html_text),
              $.escape_sequence,
              $.string_interpolation,
            ),
          ),
          '"',
        ),
        seq(token('html"""'), $._multiline_opener_rest, optional($.string_body), '"""'),
      ),
    // #5500 (the `sql` string prefix, slice 5): an `sql"…"` or `sql"""…"""` statement, shaped as
    // `html_string` is. The prefix is part of the opening token, so `sql "x"` (an identifier and a
    // string) is unchanged, and `"""sql` stays a language tag. The body is a string's: escapes
    // and `\(expr)` holes.
    sql_string: ($) =>
      choice(
        seq(
          token('sql"'),
          repeat(
            choice(
              // Named, so that an editor can inject SQL into the text between the holes.
              alias(token.immediate(prec(1, /[^"\\\n]+/)), $.sql_text),
              $.escape_sequence,
              $.string_interpolation,
            ),
          ),
          '"',
        ),
        seq(token('sql"""'), $._multiline_opener_rest, optional($.string_body), '"""'),
      ),
    // #2958: the rest of a multi-line string's opening line: a newline, or a
    // language tag, optional spaces or tabs, and a newline. No space may come
    // between the `"""` and the tag.
    _multiline_opener_rest: ($) =>
      choice(
        token.immediate(/\r?\n/),
        seq(field("tag", $.string_tag), token.immediate(/[ \t]*\r?\n/)),
      ),
    // #2958: a multi-line string's language tag (`sql` in `"""sql`): editor
    // metadata naming the language of the body, for `injections.scm`. It is
    // not part of the value.
    string_tag: () => token.immediate(/[a-z][a-z0-9_-]*/),
    // #2958: a multi-line string's body, a node of its own so an injection
    // can name it. Interpolation holes and escapes are its children.
    string_body: ($) =>
      repeat1(
        choice(
          token.immediate(prec(1, /[^"\\]+/)),
          token.immediate(prec(1, /"{1,2}[^"\\]/)),
          $.escape_sequence,
          $.string_interpolation,
        ),
      ),
    // #2619: a raw string. Single-line forms are one external token (the `#`
    // count is not regular); the multi-line form (#2958) is an external
    // opener `r"""`, the opening line's rest, an external opaque body, and
    // the closing `"""`, so the tag and body are nodes of their own.
    raw_string: ($) =>
      choice(
        $._raw_string_line,
        seq(
          $._raw_triple_open,
          $._multiline_opener_rest,
          optional($.raw_string_body),
          '"""',
        ),
      ),
    // `\n \t \r \0 \" \\` and `\u{1–6 hex digits}` (#2619). Whether a `\u{…}`
    // names a scalar value (not a surrogate, at most 10FFFF) is the compiler's
    // check.
    escape_sequence: () =>
      token.immediate(choice(/\\[ntr0"\\]/, /\\u\{[0-9a-fA-F]{1,6}\}/)),
    // v0.43: an interpolation hole `\(expr)`. A bare `\(` was an invalid
    // escape, so this is backward-compatible; `\\(` is an escaped backslash
    // followed by a literal `(`, so it is not a hole.
    string_interpolation: ($) => seq('\\(', $._expression, ')'),
    boolean_literal: () => choice("true", "false"),
    unit_literal: () => seq("(", ")"),

    // #2203: a `//` line comment, anywhere. There is no prefix `/`, so
    // `a//b` cannot mean anything else.
    line_comment: () => token(seq("//", /[^\n]*/)),

    // `doc_block` and `doc_line` (#2203: a `--- text` one-line doc, first on
    // its line) are provided by the external scanner — see src/scanner.c. The
    // grammar references them via the `externals` array above.
  },
});

function sep1(rule, separator) {
  return seq(rule, repeat(seq(separator, rule)));
}
