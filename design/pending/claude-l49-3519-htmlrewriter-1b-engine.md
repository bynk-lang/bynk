---
level: minor
changelog: A project that uses the experimental `bynk.html.rewriter` unit locks its test engine, `html-rewriter-wasm` 0.4.1, as a first-party npm pin, and the runtime gains the adapter and test engine that run a rewriter, checked against workerd by a 24-case conformance corpus
---

## ADR: htmlrewriter-test-engine
title: A rewriter runs on workerd's own HTMLRewriter and, under `bynk test`, on a pinned WASM build of the same parser, held together by a conformance corpus
summary: What slice 1b-i of #3519 settles about the engine: which engine runs where, why the package is a test-only first-party pin, how a project reaches it, and what keeps it honest

- **Provenance:** Slice 1b of #3519 (lane L49, #4093), the engine half, built on the slice 0 ADR (`htmlrewriter-in-bynk-html`, decision 4 and its probe) and slice 1a (`htmlrewriter-slice-1a-model`). The language half of 1b (callbacks, `Element`, `transform`) follows as its own change, which is why this one carries no surface.
- **Relates:** ADR 0808 (first-party npm pins), ADR 0816 (the PGlite test double, the same shape), ADR 0799 C.

**Context.** A rewriter is plain data (slice 1a). Something has to run it. A Worker has `HTMLRewriter` (lol-html) as a global; `bynk test` runs every tier in plain Node, which does not. The slice 0 probe found that `html-rewriter-wasm` 0.4.1, lol-html compiled to WASM, runs under Node, agrees with workerd byte for byte on 24 transforms, and is safe to feed in pieces. It also found the package is old (7 February 2022) and has one maintainer.

**Decision.**

1. **Two engines behind one adapter.** `runtime/src/htmlrewriter.ts` turns a rewriter's steps into the handler objects both engines accept (`on(selector, { element })`, `onDocument({ end })`), so the translation from an `Edit` to an engine call is written once. `__bynkRewriteHtml(steps, bytes)` answers bytes. It uses workerd's `HTMLRewriter` when the global exists, and otherwise the engine a test build registered. Bytes, not a string, because an engine may split a multi-byte character between chunks.
2. **The package is a test-only pin, like PGlite.** `testing/htmlrewriter.ts` is the one module that imports `html-rewriter-wasm`, and only a test build emits it, so a deployed Worker never bundles 928 KB of WASM it does not run. It calls the engine's `free()` in a `finally` (the engine's rewriter holds WASM memory until freed), copies each sink chunk, and joins the bytes before they are decoded.
3. **Exact pin, never updated by a bot.** `FIRST_PARTY_NPM` gains `html-rewriter-wasm` at `0.4.1`; the pin equals `runtime/package.json`'s, and both are tested. Dependabot is told to ignore it (`.github/dependabot.yml`): a version bump would say nothing about whether the package still matches workerd's lol-html, so the version changes only by a change to the table, with the conformance run below as its evidence.
4. **A project reaches it by using the unit.** `Reach::UsesUnit("bynk.html.rewriter")`, decided on the parsed `uses` clauses (a comment or a string that spells the name reaches nothing). A project with a lock records the row as `first-party`, required by `bynk-std`, never approved. A project that does not use the rewriter carries nothing.
5. **The conformance corpus is the guard.** The package has one maintainer and has not been released since 2022, so its agreement with workerd cannot rest on its version. `runtime/test/htmlrewriter_corpus.json` holds 24 cases (attributes, content insertion and its escaping, replace, remove, keep-content, every selector form of slice 1a's grammar, document-end append, two steps over one element, malformed and unclosed markup, entities and non-ASCII text, the raw-text elements, comments, CDATA and doctype, void and upper-case tags, SVG, an attribute value holding both quote characters), each with the exact output. The runtime test runs it on the WASM engine, in whole and in 1-, 3- and 7-byte pieces; `html_rewriter_workerd.rs` runs the same file on workerd. Both match one set of expected bytes, so they match each other, and when workerd's lol-html moves it is that test that fails.
6. **If the package diverges or breaks**, the fallback is a build of lol-html's own JavaScript API vendored as the pinned artefact. It changes where the engine comes from and nothing in the adapter.

**Consequences.**

- Nothing emitted for an existing project changes: no code names the new modules yet. The language half (callbacks, `Element`, `transform`) wires `transform` to `__bynkRewriteHtml` and the test build to `useWasmHtmlRewriteEngine`.
- A handler that throws fails the rewrite with its own error on both engines (the WASM engine rejects `write` or `end`, workerd rejects the body read); the runtime test pins the WASM side.
- `bynk test` needs the package installed only for a project that uses the rewriter.
