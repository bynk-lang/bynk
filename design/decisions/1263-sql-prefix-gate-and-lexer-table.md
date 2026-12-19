# 1263 — The `sql` prefix is experimental, and the lexer keeps a table of string prefixes

- **Status:** Accepted (v1.0.0-rc.12)

**Context.** Typed HTML entered as experimental under one gate
(`bynk.html.typed`, `refuse_experimental`), with synthetic paths at each syntax
site. `sql` directly against a quote lexes today as an identifier and a string,
which is a parse error in every position (Bynk has no juxtaposition), so a
prefix is additive. Postgres and MySQL are experimental already; D1 is not.

**Decision.** The prefix enters behind one experimental gate, `bynk.sql.typed`,
with the synthetic path `bynk.sql.typed.literal` checked at each literal, in the
build and the editor alike. D1's form is promoted last. The lexer's prefix test,
`html_open`, becomes a table of prefixes (`html`, `sql`), each still never
preceded by an identifier byte and never followed by a raw string; a spaced
`sql "x"` and a longer name such as `xsql"x"` keep their meaning, and a name
`sql` stays a legal binding. The prefix is a separate token and expression
(`SqlStr`, `ExprKind::SqlLit`), as `HtmlStr` and `ExprKind::HtmlLit` are. The
table is written ahead of slice 1 if that is cheap, so that a later prefix is a
lexical addition of the same kind.

**Consequences.** `"""tag` and `r"""tag` stay (Q2: no fences), and freeze in
the 1.0 lexical grammar. The hint on `"""sql` arrives once the prefix leaves
experimental, so that it never points at an experimental form. Nothing about
the prefix blocks 1.0.
