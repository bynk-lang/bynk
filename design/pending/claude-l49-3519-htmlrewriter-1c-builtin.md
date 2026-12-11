---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
breaking: The experimental `HtmlRewriter` is now a built-in type and `Rule` is gone, so a program that wrote either out by hand, or held a rewriter in a record field or sum payload, no longer compiles; `bynk.html.rewriter_construction` is retired and `HtmlRewriter.empty().on(…)` is unchanged.
changelog: In the experimental `bynk.html.rewriter` unit, `HtmlRewriter` becomes a built-in type, run by a runtime adapter, and is refused anywhere a value is stored or sent (`bynk.types.rewriter_at_boundary`)
---

## ADR: htmlrewriter-builtin-type
title: HtmlRewriter is a built-in type with a runtime value, because a callback is a closure and no record may hold one
summary: Why slice 1a's record `HtmlRewriter` and `Rule` give way to a built-in type, what that does to the boundary rules, and the decisions for the callback half that follows (pure handlers, bytes in and out, the error type)

- **Provenance:** Slice 1b of #3519 (lane L49, #4093), approved by the coordinator after the design note on the `transform` intrinsic. It changes slice 1a's `htmlrewriter-slice-1a-model` decisions 2 and 3, which are superseded here. The unit is experimental, so no deprecation window applies.
- **Relates:** the slice 0 ADR (`htmlrewriter-in-bynk-html`), `htmlrewriter-test-engine`, ADR 0816, `bynk.types.function_at_boundary`.

**Context.** Slice 1a made `HtmlRewriter` a record of `List[Rule]`, so a rewriter was plain data. The slice 0 ADR's surface also has callbacks, `(Element) -> List[Edit]`. Checking that against the language found that `bynk.types.function_at_boundary` refuses a function type in any record field or sum payload, even in a commons: a function has no wire form, and a record or sum is data. So a `Rule` that held a callback cannot be declared, and a record cannot carry one.

**Decision.**

1. **`HtmlRewriter` is a built-in type.** It is declared in `bynk.html.rewriter` as `type HtmlRewriter = opaque String`, found by its declaration as `Forwarded` is, and its value is the runtime's: `{ steps }`, which a later slice lets hold closures. Its operations are kernel operations the emitter lowers to the adapter (`HtmlRewriter.empty()`, `.on`, `.onEnd`; `.handle` and `.transform` follow). `Edit` stays an ordinary sum, since it is data. `Rule`, and the record `HtmlRewriter`, are removed.
2. **A rewriter stays where it is built.** Like a function value, it is a local, a parameter or a return. It is refused in a record field, a sum-variant payload, an event field, an agent key or store field, a handler or agent signature and a capability operation signature (`bynk.types.rewriter_at_boundary`), by the same walk that refuses function types, so closures never cross a boundary and nothing about a rewriter serialises. Every one of those positions has a fixture. The capability signature is refused too, though a `Stream` may pass through one, because the callbacks are closures over the caller's own values and a capability's provider need not share them.
3. **`bynk.html.rewriter_construction` is retired.** There is no record to write out by hand, so the bypass it closed no longer exists. Its page still resolves, as a retired code.
4. **Nothing else about 1a's checks changes.** The selector grammar, constant edits, the attribute rules and the append-only `.onEnd` are checked on the kernel calls now, with the same codes and fixtures.
5. **Handlers will be pure** (the next part, recorded here so the model is whole). A callback is `(Element) -> List[Edit]` with no `Effect`, as lol-html's handlers are synchronous. A program that needs an effect does it first and closes over the result: `let banner <- fetchBanner()`, then `.handle("body", (el) => [Edit.Append(banner)])`. An effectful handler type needs its own ADR (ordering, and a subrequest budget per match). A fault inside a handler is a fault, not a `RewriteError`.
6. **`transform` takes bytes and answers bytes** (the next part). `HtmlRewriter.transform(self, input: Bytes) -> Effect[Result[Bytes, RewriteError]]`. Streaming input, which the native engine already does and the WASM engine does through `write` and `end`, belongs with `Forwarded.rewrite` in slice 2 and the encoded-body question.
7. **`RewriteError`** (the next part) has two variants: `Unavailable`, when the platform has no `HTMLRewriter` and no test engine is registered, and `Failed(reason: String)`, when the engine rejects the stream (lol-html's memory limit on pathological input), carrying the engine's text and never the input. Malformed HTML is not an error: lol-html repairs it, and the conformance corpus covers it.

**Consequences.**

- The runtime is two modules so that each program pays only for what it uses. `htmlrewriter.ts` (2,443 bytes of TypeScript source) is the step types and the three builders `empty`, `on` and `onEnd` lower to: a program that builds a rewriter emits it, and one that does not emits nothing. `htmlrewrite.ts` (6,233 bytes) is the runner (the edit-to-engine translation, the native engine and the test-engine registry) and is reached only by `transform`, so a program that builds a rewriter and never runs one does not carry it. The pinned WASM engine still reaches only a test build.
- Slice 1a's positive golden changes (the calls lower to the adapter) and `bynk.html.rewriter`'s own golden shrinks from 5,818 to 5,518 bytes.
