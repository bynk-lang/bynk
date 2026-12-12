---
level: minor
probes: emit_diagnostics
changelog: In the experimental `bynk.html.rewriter` unit, `HtmlRewriter.handle` takes a pure callback over a read-only `Element`, and `transform` runs a rewriter over bytes, on workerd's `HTMLRewriter` or, under `bynk test`, on a pinned WASM build of the same parser
---

## ADR: htmlrewriter-callbacks-and-transform
title: A rewriter runs: pure callbacks over an element snapshot, bytes in and out, and the test engine registered by the test runner
summary: What slice 1b of #3519 settles for the half that executes: the Element snapshot, how a callback's edits are judged, what `transform` takes and answers, and how a test build gets its engine

- **Provenance:** Slice 1b of #3519 (lane L49, #4093), after `htmlrewriter-builtin-type` and `htmlrewriter-test-engine`. The coordinator approved the design note for `transform` and its five questions.
- **Relates:** the slice 0 ADR (`htmlrewriter-in-bynk-html`, decisions 2, 3 and the raw-text rule), `htmlrewriter-builtin-type`.

**Decision.**

1. **A callback is shown a snapshot, and answers edits.** `Element` is an ordinary record, `{ tagName, attributes: List[Attr] }`, with `Attr = { name, value }`, filled in by the runtime for each match with lower-cased names. `tag()`, `attr(name)` (the name compared lower-cased, an `Option[String]`), `hasAttr(name)` and `attrs()` are ordinary methods in the unit. Because it is a record, a suite builds an `Element` by hand and tests a callback with no engine at all. A callback cannot change the element: it answers `Edit`s and the engine applies them.
2. **A callback is pure** (decided in the design note, recorded here as built). `(Element) -> List[Edit]`, no `Effect`, as lol-html's handlers are synchronous. A program that needs an effect does it first and closes over the result; the reference and the Book show that. An effectful handler type needs its own ADR, since the stream waits on each handler and each call would spend a subrequest.
3. **A callback's edits are judged where they are built, and at run time where only the element can decide.** Each `Edit` is checked where it is constructed, as before: an attribute name is a literal or a constant, and an unsafe one is refused, whether it is inside a callback or not. What depends on the element is the slice 0 raw-text rule: a callback may not put content inside `<script>` or `<style>` (`Prepend`, `Append`, `SetInner` and the `…Text` forms), since escaping does nothing in raw text. That refusal is a fault with a message that says why, because it is the program's bug and no input can cause it. `Before`, `After` and `Replace` stay allowed: they act on the parent, not inside the raw text.
4. **A callback's fault is a fault, an engine failure is a `Failed`.** The runner records what a callback threw (or the raw-text refusal) before the engine rejects the stream with it, and rethrows exactly that; any other rejection is `Failed(reason)` with the engine's own text, never the input.
5. **`transform` takes bytes and answers bytes.** `HtmlRewriter.transform(input: Bytes) -> Effect[Result[Bytes, RewriteError]]`. Streaming input needs the adapter to expose the engine's incremental path (the native engine streams a `Response`; the WASM engine has `write` and `end`) and a `Stream[Bytes]` overload: that is `Forwarded.rewrite` in slice 2, with the encoded-body question.
6. **`RewriteError` has two variants.** `Unavailable` when no engine is present (the platform has no `HTMLRewriter` and none is registered) and `Failed(reason)` when the engine rejects the stream (lol-html's memory limit on pathological input). Malformed HTML is not an error; the conformance corpus covers it.
7. **The test runner registers the engine; a Worker never does.** `tests/main.ts` calls `__bynkUseWasmHtmlRewriteEngine()` before any case when a unit of the build `uses bynk.html.rewriter` and the build is not a Workers build. That import is what makes the build emit `testing/htmlrewriter` and install `html-rewriter-wasm` (already in the lock, since the project uses the unit), so the pinned package reaches only a test build. Under workerd the global wins and the registered engine is never read.

**Consequences.**

- A program that calls `transform` emits the runner (`htmlrewrite.ts`) and `result.ts`; one that only builds a rewriter emits just the builders (`htmlrewriter.ts`). `bynk.html.rewriter`'s own golden is 8,237 bytes with the new types, the builders are 3,556 bytes of source and the runner 9,407.
- The workerd conformance test now also runs callbacks (a snapshot with lower-cased names, edit application, step order, the raw-text fault) through the same runner, so the two engines are held together on callbacks as on constant edits.
- A callback that takes a long time, or a document with many matches, is the program's cost; there is no per-match budget in this slice.
