---
level: minor
changelog: In a template file the editor offers to quote an unquoted attribute value that holds a placeholder; the existing quick fix that replaces `Html.unsafe("<literal>", …)` with `html"…"` is pinned in the editor
---

## ADR: template-quote-attribute-quick-fix
title: An unquoted placeholder's quick fix is a suggestion on the checker's diagnostic, offered and never applied by fix-all
summary: How the editor offers to quote an unquoted attribute, and which of §12's quick fixes are not offered yet

**Context.** The typed-HTML track (`design/tracks/typed-html.md` §12) lists three quick fixes: add quotes to an unquoted attribute, wrap a `String` in `Href.of(…)` with a `match` in C5, and replace `Html.unsafe("<literal>", …)` with `html"…"`. The editor turns every `Suggestion` on a diagnostic into a quick fix, so a fix is a suggestion, in the file the diagnostic is in.

**Decision.** `bynk.template.unquoted_attribute` on a placeholder in a template file carries a suggestion that wraps the attribute's value, from after the `=` to the next blank or `>`, in double quotes. It is `MaybeIncorrect`: offered in the editor, never the preferred fix, never taken by `source.fixAll.bynk` or `bynk check --fix`, because the value's extent is read from the text, and it is not offered when the value holds a quote, `<`, `=` or a backtick, where the author has to decide. The `Html.unsafe` fix already rides on `bynk.html.unsafe_literal` (machine-applicable when the literal is a valid fragment); it is pinned by an editor test. The C5 mismatch (a `String` field in a whole-URL attribute) has no one-span fix, since it is a field-type mismatch; its help text now names both ways out, changing the field's type to `Href` or building it with `Href.of(…)` and matching on it where the template is filled. Not done: and the quote fix for an unquoted hole in an `html"…"` fragment, whose markup offsets are not source offsets.

**Consequences.** One more suggestion on an existing diagnostic; no new code. The two omitted fixes are reported.
