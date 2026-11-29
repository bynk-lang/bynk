---
level: minor
changelog: In a template file the editor treats each placeholder as a reference to the field or asset it names, so hover, go to definition, find references, rename and semantic tokens reach it, and hover says where the placeholder sits and what fills it there; hover on `Html.unsafe` shows the reason it was given
---

## ADR: template-placeholders-in-the-index
title: A template placeholder is a reference in the binding index, and `Html.unsafe` hovers with its reason
summary: How the editor reaches a placeholder in a template file, which is not Bynk source, and the two hover notes the index cannot give

**Context.** The typed-HTML track (`design/tracks/typed-html.md` §12) asks for hover, go to definition, rename and semantic tokens on a placeholder in a template file, and hover on `Html.unsafe`. Slice 1 already reads declared template files and reports their errors at the template's line, with a related location at the declaration. A template file is HTML, so none of the index-driven features had a source span to start from.

**Decision.** `templates::phase_templates` records each placeholder's name, in the template file's own path, as a reference to the field it reads (`Record.field`, `SymbolKind::Field`) or the asset it names (`SymbolKind::Asset`), through the `RefSink` the project analysis already carries. A placeholder that is refused, or names both a field and an asset, is not a reference. The span is the name alone, so a rename rewrites the name inside `\(…)`. Hover, definition, references, rename, highlights and semantic tokens then follow from the index with no feature of their own. Two things the index cannot say are lexical: hover on a placeholder gains where it sits and what fills it there (`templates::describe_placeholder_at`, from the tokeniser's context), and hover on the `unsafe` of `Html.unsafe(…)` shows the call and the reason literal (`template_hover::unsafe_hover_at`, off the tokens, since the checker special-cases the call).

**Consequences.** A field's references now include placeholders, so renaming a field renames them. The language server's hover handler gains two small calls. A client has to open `.html` files with the server for the editor features to answer in them (vscode-bynk is a separate repository). Not in this change, and reported: hover on a hole of an `html"…"` fragment for the context it lands in, and completion after `\(`.
