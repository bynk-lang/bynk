---
level: minor
changelog: The `sql"…"` and `sql"""…"""` string prefix lexes, parses and formats, and the compiler refuses it behind the experimental `bynk.sql.typed` opt-in with `bynk.sql.literal_unavailable` until it has a meaning
---

## ADR: sql-prefix-lexer-table
title: String prefixes share one lexer table, and `sql` joins it without joining the language-tag hint
summary: `html` and `sql` are rows of one `STRING_PREFIXES` table; `PREFIX_FORM_TAGS` stays `html` only

**Context.** The lexer hand-scanned `html"…"` with a function of its own. The sql prefix
(spine #5492) is a second prefix with the same lexical rules: the prefix directly against the
quote, no preceding identifier byte, the body an ordinary or multi-line string's.

**Decision.** One table, `STRING_PREFIXES`, maps each prefix to its token kind. `html` keeps
`HtmlStr`; `sql` is `SqlStr`, and the parser builds `ExprKind::SqlLit`. The `"""tag` language
tag stays as it is. The `bynk.lex.prefix_form_tag` hint names the prefixes in
`PREFIX_FORM_TAGS`, which stays `["html"]`: ruling Q-I defers the `"""sql` hint until the prefix
leaves experimental, and a comment at the table says `sql` joins then.

**Consequences.** A third prefix is one table row, one token kind and one AST variant. The
checker refuses the literal behind `bynk.sql.typed` (synthetic path `bynk.sql.typed.literal`) and
then with `bynk.sql.literal_unavailable`, so nothing half-works; a later slice replaces the second
refusal with the literal's type. No probe of the track moves.
