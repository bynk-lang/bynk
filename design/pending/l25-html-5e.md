---
level: minor
changelog: Completion just after `\(` in a template file offers the fields the placeholder's context accepts, or the assets in scope in a code-loading attribute; hover on a hole of an `html"…"` fragment says where it sits and what fills it there
---

## ADR: template-completion-and-fragment-hole-notes
title: The index carries each template's scope and each fragment hole's context, for completion and hover
summary: How the editor learns what a template file may fill and where a fragment's holes sit, without a second analysis

**Context.** The typed-HTML track (`design/tracks/typed-html.md` §12) asks for completion after `\(` in a template file, and for hover on a placeholder or a fragment hole to show its context. A template file has no parse of its own, and the checker's judgement of a fragment hole (`Callee::HtmlLit`) never reached the editor.

**Decision.** `RefSink` and `ProjectIndex` gain two tables. `template_scopes` maps a template file to its fields (name, type as written, kind) and the assets in scope where it is declared, recorded by `templates::phase_templates`. `hole_notes` lists, by file and span, a note on each hole of an `html"…"` fragment (`describe_context`, or why the place is refused), recorded by the fragment's check. Completion just after `\(` completes the name as a placeholder, has the tokeniser judge where it sits, and offers the fields `treatment` accepts there, or in a code-loading attribute the assets and nothing else; where the context is refused or unknown it offers every field. It is not offered after `\\(`, which is text. Hover on a hole appends the note to the hole expression's own hover. No new diagnostic, no change to what compiles.

**Consequences.** `ProjectIndex` has two more public fields (the oracle test ignores them). Completion inside the hole's expression in a fragment is the ordinary expression completion, as before; filtering it to the types the context accepts is not done. The completion needs the client to open `.html` files with the server.
