---
level: minor
changelog: The declaration keywords (`actor`, `adapter`, `agent`, `binding`, `capability`, `commons`, `consumes`, `context`, `cron`, `exports`, `http`, `invariant`, `property`, `provides`, `queue`, `service`, `transition`, `transparent`, `uses`) are reserved only where they open a unit or an item, and are ordinary names everywhere else, including field shorthand (`Route { service }`)
---

## ADR: declaration-keywords-are-contextual
title: A keyword that only opens a unit or an item is reserved only there
summary: The declaration keywords join the reserved-contextual tier; words that can open or continue an expression or a statement stay hard

**Context.** Bynk had 61 hard keywords. Many of them name the very concepts a
Bynk program is about: `actor`, `agent`, `service`, `context`, `capability`,
`binding`, `queue`. Those are exactly the names an author reaches for in a
handler, `fn handle(agent: AgentId)` or `let service = route.service`, and each
was refused with `bynk.parse.reserved_keyword`. Since #2837 any keyword could
already be a field *label* or a member after `.`, so `route.service` was legal
while `let service = route.service` was not. That is the opposite of what an
author expects.

Only part of the refusal was ever needed. A declaration keyword means something
only where a unit or an item starts, or in the declaration header it belongs
to. A function or handler body has no item forms, so an `agent` there could
never be misread. The parser already had a tier for this: `RESERVED_CONTEXTUAL`
(`asset`, `case`, `const`, `embed`, `event`, `messages`, `on`, `suite`), whose
words lex as their own tokens but which `expect_ident` re-admits as identifiers.
ADR 0272's `messages` postmortem and ADR 0678 (`const`) had each placed one
word there for this reason. There was no rule for which words belong, only one
decision per word.

Admitting a word in that tier also had a known gap. The primary-expression
parser listed the eight tokens by hand instead of reading the tier, which is
how `event` could once be declared as a parameter but not read back (#939). And
field shorthand was refused for some of these words (`on`, `case`, `suite`, via
`bynk.parse.keyword_field_shorthand`) but not for others. So a word in the tier
was a name in some binding positions and not in others.

**Decision.** The tier gets a rule. A word belongs to `RESERVED_CONTEXTUAL` when
it only ever opens a unit or an item, or appears in a declaration header. It
stays hard when it can open or continue an expression or a statement, when it
is a clause word that follows a type or an expression, when it is a built-in
type or variant name, or when it is held for future syntax.

By that rule, nineteen words move from hard to reserved-contextual: `actor`,
`adapter`, `agent`, `binding`, `capability`, `commons`, `consumes`, `context`,
`cron`, `exports`, `http`, `invariant`, `property`, `provides`, `queue`,
`service`, `transition`, `transparent` and `uses`. The 42 that stay hard fall
into these groups:

- expression and statement words: `if`, `else`, `match`, `let`, `do`, `is`,
  `implies`, `true`, `false`, `self`, `fn`, `type`, `where`, `enum`, `opaque`;
- the test-statement words `expect` and `stub`, which open a statement in a
  case body, where an identifier could also start an expression;
- the clause words `as`, `from`, `given`, `requires` and `ensures`. Each
  follows a type or an expression, so admitting one as a name needs its own
  lookahead rule, as `by` did (ADR 0780). Each is left for a decision of its
  own, made against that position;
- the built-in type and variant names (`Int`, `String`, `Option`, `Some`, `Ok`,
  …);
- `record` and `protocol`, which no syntax uses today. Their value is the room
  they keep for future syntax.

A word in the tier is an ordinary name in **every** binding position: a
parameter, a `let`, lambda, pattern or `let … else` binding, a bare reference, a
function name, an agent operation name (`on call service(…)`), and a record
field with its shorthand in construction and in pattern (`Route { service }`,
`Route { service, .. }`). This applies to the eight words already in the tier
too, so `Step { on }` is now accepted where it was refused.

After a `.`, a word in the tier is a name only on the `.`'s own line. This is
the same-line rule #2837 set for keywords as member names. Without it, a broken
header `context shop.` above `agent Cart {` would read as the dotted name
`shop.agent`, swallow the agent's keyword, and turn "this file does not parse"
into "this agent was removed" in the contract diff. `shop.agent` on one line
stays a name.

Mechanically, `keywords::RESERVED_CONTEXTUAL` stays the only source. The
primary-expression arm, the record-construction lookahead, the field-shorthand
refusal and the agent-operation-name slot all defer to
`keywords::is_reserved_contextual`, so adding a word to the list admits it
everywhere at once. The lexer is unchanged: each word still lexes as its own
token, the item loops still dispatch on it, and parser recovery still treats it
as an item start only at the enclosing item's brace depth.

**Consequences.**

- **Nothing breaks.** Every program that parsed before parses the same way. The
  change only accepts names that were refused.
- **It is one-way in practice.** Moving a word back to hard would break every
  program that used it as a name. A word in the tier also cannot later open new
  expression- or statement-level syntax without a lookahead rule. That is why
  `record` and `protocol` stay hard.
- **Emission is unaffected.** None of the moved words is a TypeScript reserved
  word, so `ts_ident` passes each through unchanged. The emitter's own names
  live in the `__` space or in the separate `__bynk_runtime` modules, so a user
  binding named `agent` or `context` cannot collide with one. The fixture
  `5095_declaration_keywords_as_names` covers this end to end.
- **Editors:** the tree-sitter grammar sets `word: $.identifier`, so it already
  treats each keyword as an identifier wherever the parse state does not expect
  the keyword. It needs no change, and the cross-parser totality test confirms
  it agrees on the new fixture. `editor-contract.json`'s `reservedKeywords`
  still lists all 69 words, because they remain lexer tokens.
- **TextMate:** the docs site's grammar colours a word in the tier only in a
  keyword position. Every such position puts a name, a string or a modifier
  after the word (`service api`, `case "…"`, `exports transparent`), and a name
  in an expression is never followed by another name, so the guard is "an
  identifier or a string follows". Named positions cover the rest: `from http`,
  `exports capability`, `exports { … }`, `on event(…)`, and a unit keyword in
  the first column. Across every `.bynk` file in the repository, the only
  changes in colour are names that used to be coloured as keywords. The VS Code
  extension (`bynk-lang/vscode-bynk`) keeps its own copy, which needs the same
  change.
- **Language server:** local navigation and semantic tokens still skip a local
  named after a word in the tier, which is tracked in #5092.
- **Docs:** the keyword reference (generated) and the LLM primer list 42 hard
  words and 27 reserved-contextual ones. §3.1.1 of the lexical grammar now
  states the tier and its rule.
