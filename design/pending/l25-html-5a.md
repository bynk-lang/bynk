---
level: patch
changelog: Editors highlight `template` declarations and `html"…"` / `html"""…"""` fragments, with the markup highlighted as HTML and the holes as Bynk
---

## ADR: typed-html-editor-grammar
title: An `html"…"` fragment's markup is a named tree-sitter node, so editors can inject HTML into it
summary: How the tree-sitter grammar presents a typed-HTML fragment, and what the TextMate grammar in vscode-bynk, the site and `site-theme` needs

**Context.** The typed-HTML track (`design/tracks/typed-html.md` §12, spine #3927) asks editors to highlight `html"…"` as HTML with Bynk holes. Tree-sitter injection takes the content of a named node, and the one-line form of a string has none: its text between holes is an anonymous token, which an injection excludes along with the other children.

**Decision.** The one-line `html"…"` form names its text between holes `html_text`, by aliasing the existing token, so the grammar accepts exactly what it did. `injections.scm` injects `html` into `html_text` and into the multi-line form's `string_body`, with `injection.combined` so markup split by a hole is one document. Nothing is changed in the language.

**Consequences.** Every grammar consumer sees `html_text` inside an `html"…"`. The site's TextMate grammar is byte-identical to the copy `site-theme` publishes (the docs build compares them), so the TextMate rules for `html"…"` and `template` ship from `site-theme` and vscode-bynk (#4717), and the site copy is synced once `site-theme` releases.
