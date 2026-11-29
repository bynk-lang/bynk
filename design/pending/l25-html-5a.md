---
level: patch
changelog: Editors highlight `template` declarations and `html"…"` / `html"""…"""` fragments, with the markup highlighted as HTML and the holes as Bynk
---

## ADR: typed-html-editor-grammar
title: An `html"…"` fragment's markup is a named tree-sitter node, so editors can inject HTML into it
summary: How the tree-sitter and TextMate grammars present a typed-HTML fragment, and what the downstream grammar copies need

**Context.** The typed-HTML track (`design/tracks/typed-html.md` §12, spine #3927) asks editors to highlight `html"…"` as HTML with Bynk holes. Tree-sitter injection takes the content of a named node, and the one-line form of a string has none: its text between holes is an anonymous token, which an injection excludes along with the other children.

**Decision.** The one-line `html"…"` form names its text between holes `html_text`, by aliasing the existing token, so the grammar accepts exactly what it did. `injections.scm` injects `html` into `html_text` and into the multi-line form's `string_body`, with `injection.combined` so markup split by a hole is one document. The site's TextMate grammar (a copy of vscode-bynk's) gains an `html"""` and an `html"` rule that embed `text.html.basic` with `\(…)` holes, scoped `meta.embedded.html-fragment.bynk` so a theme can tell a typed fragment from an untyped one, and a contextual `template` keyword. Nothing is changed in the language.

**Consequences.** Every grammar consumer sees `html_text` inside an `html"…"`. vscode-bynk and `site-theme` are separate repositories and are changed from the spec in this pull request's "Downstream" section.
