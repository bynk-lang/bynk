---
level: patch
changelog: The formatter writes the expressions inside an `html"…"` fragment's holes as it writes them anywhere else, and leaves the markup exactly as written
---

## ADR: html-fragment-holes-are-formatted
title: The formatter formats the holes of an `html"…"` fragment and never its markup
summary: A fragment is formatted as a string is, with `\(  x  )` written `\(x)`, and the markup between the holes kept byte for byte

**Context.** The typed-HTML track (`design/tracks/typed-html.md` §12) says the formatter never reflows the markup inside `html"…"` and formats the hole expressions only. Slice 3 kept the whole literal verbatim, so a hole's expression was not formatted, unlike the holes of a plain string.

**Decision.** `print.rs` writes an `html"…"` from its source, replacing only the expression of each hole by its formatted form. If any hole is written over several lines, formats to several lines, or cannot be found exactly in the source, the whole fragment is left as written (the lexer already refuses a hole that does not close on its line, so the first is defence in depth). A multi-line fragment is dedented as any multi-line string is. The markup is never touched, so the fragment's value is unchanged.

**Consequences.** `bynk fmt` normalises `\(  name  )` in a fragment to `\(name)`. Idempotence and the unchanged markup are pinned by the `html_fragments` and `html_forms` golden fixtures.
