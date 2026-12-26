# Retired feature tracks — the closing summaries

The historical record of completed [feature tracks](../tracks/README.md). A
track's retirement PR removes its doc from `design/tracks/` (the decisions live
on in the [ADRs](../decisions/README.md) and the spec-in-place), appends its
closing summary here — what shipped, which ADRs carry its decisions, and the
named follow-ons — and closes the track's spine issue. Newest first is not
imposed; entries keep the order they were retired in.

- **`compiler-architecture.md`** — phases 0–2 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md): the compiler testable at crate
  granularity (phase 0, Seams), the named small defects closed with the registries single-sourced
  (phase 1, Paydown), and `lower_expr` returning what it produced instead of appending it to a
  caller-supplied sink (phase 2, Typed lowering) — none of it moving the language surface. Settled
  1 August 2026 (settling PR [#997](https://github.com/accuser/bynk/pull/997), v0.246.1), then sliced.
  Ten Tier A slices plus the decision slice shipped (v0.246.2–v0.247.0): **T0.0** — `cargo xtask
  greenfield-status`, the probe harness itself
  ([#999](https://github.com/accuser/bynk/issues/999)/[#1000](https://github.com/accuser/bynk/pull/1000),
  v0.246.2); **T-D1** — `bynkc`'s published API narrowed to its ~30 item re-exports, deleting the
  fourteen whole-module re-exports
  ([#1004](https://github.com/accuser/bynk/issues/1004)/[#1005](https://github.com/accuser/bynk/pull/1005),
  v0.246.4, [ADR 0312](../decisions/0312-narrow-bynkc-public-api.md)); **T0.2′** —
  `expected_diagnostics.txt` adopted for the `Roots::Split` fixtures ADR 0198 named as unobservable
  ([#1007](https://github.com/accuser/bynk/issues/1007)/[#1008](https://github.com/accuser/bynk/pull/1008));
  **T0.3** — `[workspace.lints]` added with `wildcard_enum_match_arm` at `warn`
  ([#1010](https://github.com/accuser/bynk/issues/1010)/[#1011](https://github.com/accuser/bynk/pull/1011),
  v0.246.6); **T0.4′** — `tree-sitter-bynk`'s conformance suite widened from a fixed case list to
  totality (PR [#1015](https://github.com/accuser/bynk/pull/1015)); **T0.7** — filesystem reads below
  the driver, partial
  ([#1006](https://github.com/accuser/bynk/issues/1006)/[#1012](https://github.com/accuser/bynk/pull/1012):
  `bynk-fmt` cleared, `bynk-emit`/`bynk-ide` not); **T1.6′** — Query's `method_not_found` generated
  from `QUERY_METHODS`, the drift test made bidirectional
  ([#1009](https://github.com/accuser/bynk/issues/1009)/[#1014](https://github.com/accuser/bynk/pull/1014),
  v0.246.8); **T1.7′** — the wildcard-arm/shadowing residue verified already closed
  ([#1020](https://github.com/accuser/bynk/issues/1020)/[#1022](https://github.com/accuser/bynk/pull/1022));
  **T1.8** — `NonEmpty` folded into `MinLength(1)`, partial
  ([#1021](https://github.com/accuser/bynk/issues/1021)/[#1027](https://github.com/accuser/bynk/pull/1027),
  v0.247.0: `Positive`/`NonNegative` not folded). Tier B — the typed hoist, R6.2–R6.4 — shipped as
  three slices (v0.247.1–v0.247.4): **T2.1** — `lower_expr` returns `Lowered { pre, expr }` instead of
  taking a `stmts: &mut Vec<String>` sink, closing the dropped- and spliced-statement bugs across ~90
  functions
  ([#1017](https://github.com/accuser/bynk/issues/1017)/[#1029](https://github.com/accuser/bynk/pull/1029));
  **T2.2** — `maybe_async_iife`'s `contains("await ")` text scan replaced by
  `LowerCtx::emitted_await`, a flag set at lowering time
  ([#1018](https://github.com/accuser/bynk/issues/1018)/[#1042](https://github.com/accuser/bynk/pull/1042));
  **T2.3** — the `?`-under-short-circuit-operand escape closed by the same flag-on-`LowerCtx` shape
  (`emitted_early_return`), routing a flagged right operand through a hoisted `if` statement instead of
  an arrow-IIFE
  ([#1019](https://github.com/accuser/bynk/issues/1019)/[#1044](https://github.com/accuser/bynk/pull/1044),
  v0.247.4). `hoist_sinks` (`rg 'stmts: &mut Vec<String>' bynk-emit/`) reads **0**. Decisions in ADRs
  [0309](../decisions/0309-refactor-acceptance-gate-per-tier.md) (the refactor acceptance gate,
  per-tier), [0310](../decisions/0310-the-emit-abi-is-published-the-codegen-is-not.md) (the emit ABI
  is published, the codegen is not),
  [0311](../decisions/0311-the-lowering-substrate.md) (the lowering substrate — recorded as
  deliberate, amended by `Lowered`, with phase 3's triggers named), and
  [0312](../decisions/0312-narrow-bynkc-public-api.md) (`bynkc`'s published API is its item
  re-exports, not its module structure). Surface lives in `bynk-emit/src/emitter.rs`/`lower.rs`,
  `bynkc/src/lib.rs`, `xtask/src/greenfield_status.rs`, and `tree-sitter-bynk/tests/conformance.rs`.

  **The phase-3 trigger fired, against [ADR 0311](../decisions/0311-the-lowering-substrate.md)'s own
  wording — not the paraphrase this track's §3.4 carried.** ADR 0311 D3's third trigger starts its
  two-release clock "after a crate-local test seam exists," not after Tier A completes; the seam
  (`CompileOptions.sources`, Wave 3, [#954](https://github.com/accuser/bynk/pull/954)) landed at
  v0.238.0, nine minor versions before this track's own probe harness began tracking it. `bynk-emit`'s
  test-line density has read flat at 8.3–8.5% for the whole precisely-measured window (v0.246.1
  onward), after an initial post-seam rise from the July review's 6.5% baseline — the plateau ADR 0311
  named as the evidence a substrate replacement would need. More directly, D3's first trigger — a
  defect class recurring after being patched once at a different site — is recorded in the ADR itself
  as having already happened once, at `maybe_async_iife`, "not recognised as a signal." Tier B then
  reproduced the identical shape a further time: T2.3's `emitted_early_return` is built as a copy of
  T2.2's `emitted_await` mechanism, because the same defect class — a control-flow property inferred
  by local, textual reasoning instead of tracked structurally through lowering — surfaced at a third
  site after the ADR naming the pattern was already on file. This closes into a new phase-3 track
  ([#1046](https://github.com/accuser/bynk/issues/1046)) rather than the state-migrations track §3.6
  anticipated running next; the two are independent and neither blocks the other.

  **Deferred follow-ons, named not silently assumed away:** three Tier A slices shipped narrower than
  their row named, and nothing tracked the remainder until now — **T0.7's remaining six filesystem
  reads below the driver** (`bynk-emit`=4, `bynk-ide`=2; only `bynk-fmt` was cleared, in
  [#1012](https://github.com/accuser/bynk/pull/1012)), filed as
  [#1047](https://github.com/accuser/bynk/issues/1047); **T-D1/R10.4's remaining whole-module
  re-exports** — `bynk-syntax` (7 modules), `bynk-driver` (2), and `bynk_fmt as fmt` (the whole crate)
  are still re-exported whole from `bynkc/src/lib.rs`, the same defect T-D1 closed for
  `bynk-check`/`bynk-emit` — filed as [#1048](https://github.com/accuser/bynk/issues/1048); **T1.8's
  `Positive`/`NonNegative` predicate fold**, blocked on a real ambiguity (`Positive`/`NonNegative` on
  `Float` has no clean exclusive-vs-inclusive-bound answer, #1021's Decision A) — filed as
  [#1049](https://github.com/accuser/bynk/issues/1049). A fourth item, T0.3's per-crate `deny`
  rollout (`[workspace.lints]` currently `warn`, zero crates opted in via `[lints] workspace = true`),
  was **deliberately** left incremental by its own row ("`deny` per crate as each is cleared") and is
  not residue in the same sense — no issue filed; each crate's `deny` graduation rides its own future
  PR.
- **`testing-the-boundary.md`** — the rung the retired `testing.md` subject
  ladder never had: the **boundary**. Bynk's pitch rests on the edge — types enforced,
  identity sealed, the author writing neither check — yet *no Bynk test could observe
  any of it*: across the fixtures, the set of tests that both drove a `from http`
  service and asserted a boundary claim was empty, and `scheduled`/`queue` had never
  been executed by anyone, including the compiler. The track taught the existing tier
  dial ([ADR 0153](../decisions/0153-tier-is-a-dial-on-the-case-header.md)) the entry
  it was never taught — **no new axis, no new harness**. All four planned slices
  shipped: **0** (v0.181, [ADR 0203](../decisions/0203-test-body-service-calls-resolved.md),
  #662) — the checker resolves the addressed handler (closed the #654 crash); **A**
  (v0.185, [ADR 0205](../decisions/0205-unit-tier-service-address.md), #664) — the
  unit-tier surface: address `http`/`cron`/`queue` from a `case` with
  `by <Actor>(<identity>)`, giving `scheduled`/`queue` their first-ever execution
  coverage; **B** (v0.187, [ADR 0207](../decisions/0207-system-tier-http-boundary.md),
  #667/#697) — the system-tier boundary: drive an http route over a real `worker.fetch`
  with a framework-signed credential the real auth seam verifies, `system_needs_wire`
  relaxed to a serialisation edge; **C** (v0.189,
  [ADR 0210](../decisions/0210-system-tier-wire-rejection.md), #702/#704) — the
  rejection paths: `Wire(<String>)` hands the router raw, pre-validation input so a
  case observes the boundary *reject* it (`Rejected`) or *handle* it (`Handled`),
  decoded on shape not status. Along the way the track's own thesis-in-miniature
  surfaced and closed a real defect: boundary-rejection `400`s shipped without
  `nosniff` ([#659](https://github.com/accuser/bynk/issues/659), v0.188.1,
  [ADR 0209](../decisions/0209-boundary-rejection-security-headers.md)) — *the
  router's behaviour is exactly what no Bynk test could observe*. Surface lives in
  `bynk-emit/src/project/tests_emit.rs` (the test emitter), `bynk-check/src/checker/calls.rs`
  (address resolution), and the `responseToHttpResult`/`responseToHttpOutcome` runtime
  decoders. **Deferred follow-ons** (none blocking the theme, all from ADR 0210):
  rejection-*kind* discrimination ([#705](https://github.com/accuser/bynk/issues/705) —
  `is` tests one level), the `401` path
  ([#706](https://github.com/accuser/bynk/issues/706) — needs a credential override),
  the `405` fall-through ([#707](https://github.com/accuser/bynk/issues/707) — needs
  wrong-method addressing), and mixed typed+`Wire` arguments
  ([#708](https://github.com/accuser/bynk/issues/708)).
- **`editor-currency.md`** — a tooling track closing the drift between what the
  Bynk language *is* and what the editor surface (`bynk-lsp` + `vscode-bynk`)
  shows: hover, completion, scaffolds, menus/keybindings, and codelens brought
  back in step with the language, and held there by a **mechanical floor** so the
  next language slice cannot silently re-open the gap. All six slices shipped
  (v0.121–v0.127): the guardrail — a keyword coverage test + a scaffold-compiles
  test (slice 0, v0.121) → parameter/local hover (1, v0.122) → hover depth for
  declarations (2, v0.123) → completion depth (3, v0.124) → scaffold refresh
  (4, v0.125) → the VS Code UI surface, menus/keybindings/editor-config (5,
  v0.126) → codelens depth, the per-case test-run filter + the capability
  provider lens (6, v0.127) — plus two named fast-follows: `match`-arm pattern
  completion (v0.128, the deferred half of slice 3) and the refinement-family
  codelens (v0.129, closing [#259](https://github.com/accuser/bynk/issues/259) —
  the parked `refines` half of slice 6). Decisions in ADRs
  [0156](../decisions/0156-editor-surface-tracks-language.md) (the editor surface
  tracks the language, with a mechanical floor over hover and completion) and
  [0157](../decisions/0157-scaffolds-cannot-drift.md) (editor scaffolds cannot
  drift — each catalogue compiles in CI, independently). The guardrail lives in
  `bynk-lsp/tests/editor_coverage.rs` + `scaffolds_compile.rs`; the surface is
  `bynk-lsp` (hover/completion/signature-help/codelens) and `vscode-bynk` (the
  manifest). Tooling-only — no language, grammar, or emitter-output change across
  the whole track. **Deferred follow-ons** (none blocking the theme): the
  Marketplace publish ([#258](https://github.com/accuser/bynk/issues/258)) and
  editor-agnostic docs ([#257](https://github.com/accuser/bynk/issues/257)).
- **`testing.md`** — one predicate surface: a far-reaching rethink of how Bynk expresses
  tests, unifying examples, properties, contracts, invariants, and interaction checks as
  facets of the **invariant predicate** the language already has — along a ladder of
  subjects (value → domain → call → snapshot → step → history), sourced by
  supply-or-generation, checked at one of three checkpoints (commit boundary / dev call
  site / test runner), and run at one of three tiers (`unit`/`integration`/`system`). It
  sharpened the testing philosophy and reference and extended the agent-invariant model's
  thesis — *"invariants are the contract half of validation; tests are the behaviour
  half."* All slices shipped (v0.112–v0.119): (1a) `expect` + `suite`/`case` with
  structural failure reporting (v0.112) → (1b) structural test-ness + flat `[paths]`
  (v0.113) → (2) `property`/`for all` and `Val[T]` replacing `Mock[T]` (v0.114) →
  (3) function contracts `requires`/`ensures` (v0.115) → (4) step invariants `transition`
  (v0.116) → (5) the observation surface `expect Cap.op called …` + `trace` (v0.117) →
  (6) the tier dial `as unit | integration | system` + per-seam `provides`, retiring
  `mocks`/`suite integration`/`wires` (v0.118) → (7) history properties
  `for all run: History[Agent]`, the visionary tail (v0.119). Decisions in ADRs
  [0144](../decisions/0144-one-predicate-surface.md) (one predicate surface, landed up
  front), [0145](../decisions/0145-expect-replaces-assert.md) (`expect` replaces
  `assert`), [0146](../decisions/0146-suite-case-vocabulary.md) (`suite`/`case`
  vocabulary), [0147](../decisions/0147-structural-test-ness-and-flat-paths.md)
  (structural test-ness & flat paths),
  [0148](../decisions/0148-val-replaces-mock.md) (`Val[T]` replaces `Mock[T]`),
  [0149](../decisions/0149-generation-is-valid-inhabitants.md) (generation is valid
  inhabitants), [0150](../decisions/0150-contracts-are-invariants-for-functions.md)
  (contracts are invariants for functions),
  [0151](../decisions/0151-the-invariant-subject-widens-to-the-step.md) (the invariant
  subject widens to the step),
  [0152](../decisions/0152-observation-is-auto-recorded-at-the-capability-seam.md)
  (observation auto-recorded at the seam),
  [0153](../decisions/0153-tier-is-a-dial-on-the-case-header.md) (tier is a dial on the
  case header), [0154](../decisions/0154-test-doubles-are-provides.md) (test doubles are
  `provides`), and [0155](../decisions/0155-history-properties-are-runner-only.md)
  (history properties are runner-only); spec-in-place in
  `site/src/content/docs/book/spec/syntactic-grammar.md` + `static-semantics.md` and
  `site/src/content/docs/book/reference/testing.md` + `agent-invariants.md`, with
  `guides/testing/philosophy.md` the keystone rewrite around the spine. **Deferred
  follow-ons** (none blocking the theme): multi-agent protocol properties (the history
  rung is single-agent only — ADR 0155); the universal-emission guarantee that still has
  no home (design DECISION U); a declaration-positional enum `Ord` for ordered-status
  transitions (DECISION O); and whether `example` earns its own keyword over a
  pinned-subject single-case `for all`.
- **`in-browser.md`** — the Browser platform, the JS emit path, the wasm toolchain, and
  the in-browser REPL/playground. Realised design notes §18 (Tier-3 platform bindings)
  and §19 (additional backends; the "a REPL is ambitious and probably v2 or v3" aside) —
  turning the zero-install playground the design notes always pointed at into a shipped
  on-ramp. All slices shipped (v0.108.0–.5): the strip-only emission invariant (0), the
  first-class JS artefact `--emit js` (1), the `--platform browser` binding (2), the
  wasm toolchain `bynk_compile` (3), the REPL/playground itself (4), and slice-5 polish —
  an examples gallery, web-tree-sitter highlighting, a snippet-share service **written
  in Bynk**, and live on-type diagnostics. Decisions in ADRs
  [0136](../decisions/0136-strip-only-emission-invariant.md) (strip-only emitter),
  [0137](../decisions/0137-first-class-js-artefact.md) (JS artefact),
  [0138](../decisions/0138-browser-platform.md) (Browser platform),
  [0139](../decisions/0139-wasm-toolchain.md) (wasm toolchain), and
  [0140](../decisions/0140-repl-execution-and-sandbox.md) (REPL execution & sandbox); the
  playground app lives in `playground/` (outside the Rust workspace). **Deferred
  follow-ons** (none blocking the theme): Cloudflare Pages deployment (two projects +
  DNS), a share-id persistence upgrade beyond the hash form, and LSP-in-browser
  hover/completion. Bynk's `from http` gained no CORS in the process — a noted candidate
  future language feature (same-origin routing sidesteps it for the playground).
- **`websocket.md`** — real-time Bynk: the `Stream[T]` value-over-time primitive, a
  streaming-HTTP (SSE-shaped) response terminal consuming it, and the `from WebSocket`
  protocol with held `Connection[F]` resources transferred from a service to an agent.
  Realised design notes §7 (the WebSocket protocol) and §20 Example 2 (the chat-room),
  and sharpened `bynk-type-system.md` §2.9 (`Held[T]`/`Connection[F]` linearity). All
  slices shipped (v0.100–v0.107): `Stream[T]` (0), streaming HTTP (1), held-resource
  linearity (2), the `from WebSocket` bundle (3a), Workers edge-auth + DO-hosted on-open
  (3b-i), hibernation (3b-ii), inbound `on message`/`on close` (3b-iii), and broadcast +
  the §20 chat-room end-to-end (4). Decisions in ADRs
  [0128](../decisions/0128-stream-value-over-time-primitive.md) (`Stream[T]` primitive),
  [0129](../decisions/0129-streaming-http-response.md) (streaming-HTTP response),
  [0130](../decisions/0130-held-resource-linearity.md) (held-resource linearity),
  [0131](../decisions/0131-from-websocket-protocol-bundle.md) (`from WebSocket` bundle),
  [0132](../decisions/0132-from-websocket-protocol-workers.md) (Workers edge-auth +
  on-open), [0133](../decisions/0133-from-websocket-hibernation.md) (hibernation),
  [0134](../decisions/0134-from-websocket-inbound.md) (inbound frames), and
  [0135](../decisions/0135-ws-broadcast-closure.md) (broadcast + closure); spec-in-place
  in `site/src/content/docs/book/spec/syntactic-grammar.md` + `static-semantics.md` and
  `site/src/content/docs/book/reference/websocket.md`. **Deferred follow-ons** (none blocking the theme):
  the `.values` accessor, lambda parameter-type inference, a non-Cloudflare `Connection`
  binding, and a streaming `Ai`/`Queue`-out consumer.
- **`storage.md`** — the agent-local storage-kind catalogue of design notes §10:
  `store` fields replacing the `state { }` record, the five kinds
  (`Cell`/`Map`/`Set`/`Cache`/`Log`; `Queue` ruled out as a delivery concern), the
  `:=`/kind-op write forms, access-pattern annotations, the parity cutover, and
  load-time rehydration validation. All slices shipped (v0.82–v0.97): `Cell` +
  handler-atomic commit (0/1), `Map` (2), `Set` (3), the annotation surface (3a),
  the `Duration` primitive (3b), `Cache` (3c), `Log` (4), the **parity cutover**
  removing `state { }`/`commit`/`self.state` (1p, v0.96), and the **rehydration
  validation gate** (6r, v0.97). Decisions in ADRs
  [0108](../decisions/0108-state-record-to-store-fields.md) (`store` replaces
  `state { }`), [0109](../decisions/0109-handler-atomic-commit.md) (handler-atomic
  commit), [0110](../decisions/0110-storage-map-vs-value-map.md) (`Map`
  storage-vs-value by receiver provenance),
  [0111](../decisions/0111-storage-annotation-surface.md) (annotation surface),
  [0112](../decisions/0112-duration-primitive.md) (`Duration`),
  [0113](../decisions/0113-cache-ttl-eviction.md) (`Cache` TTL eviction),
  [0121](../decisions/0121-log-append-and-retention.md) (`Log` append/retention),
  [0122](../decisions/0122-queue-is-a-delivery-concern.md) (`Queue` is a delivery
  concern, not a storage kind),
  [0123](../decisions/0123-state-block-cutover-and-codemod.md) (the parity cutover),
  and [0124](../decisions/0124-rehydration-validation-and-migration.md) (rehydration
  validation). Spec-in-place in `site/src/content/docs/book/spec/syntactic-grammar.md` +
  `static-semantics.md` and `site/src/content/docs/book/reference/agents.md` + `grammar.md`.
  **Deferred follow-ons** (none blocking the theme): a versioned-schema migration
  capability, per-field default-on-read, a soft recovery handler, whole-collection
  invariant quantifiers (ADR 0123 D4), per-entry DO storage keys, and refined
  non-textual-key rehydration validation (ADR 0124 D5).
- **`query-algebra.md`** — the read/transform combinator vocabulary of design
  notes §11 (lazy `Query[T]` on storage, eager on in-memory collections; builders
  + terminals; `@indexed` secondary indexes with build-time hygiene; joins &
  grouping). All core slices shipped (v0.88–v0.94): the eager `List` vocabulary
  (slice 1), the `Instant` primitive (1b), the `bynk.list`→methods deprecation
  (1c), the lazy `Query` over storage `Map` (2), `@indexed` with routing + hygiene
  warnings (3), and joins & grouping in the **combiner form** (4). Decisions in ADRs
  [0114](../decisions/0114-instant-primitive.md) (`Instant`),
  [0115](../decisions/0115-query-model-lazy-eager-dispatch.md) (`Query[T]` model +
  dispatch), [0116](../decisions/0116-query-vocabulary-and-ordering.md) (vocabulary
  + `Ordering`), [0117](../decisions/0117-non-failing-warning-channel.md) (the
  non-failing warning channel — built here as a prerequisite),
  [0118](../decisions/0118-indexed-indexing-model.md) (`@indexed`),
  [0119](../decisions/0119-durable-object-query-lowering.md) (DO lowering), and
  [0120](../decisions/0120-join-group-combiner-form.md) (the combiner form, no pair
  type); spec-in-place in `site/src/content/docs/book/spec/static-semantics.md` (the query-vocabulary
  section). **Deferred follow-ons** (none blocking the theme): in-memory effectful
  iteration as a uniform method surface (`traverse`/`traverseAll`/`parTraverse`/
  `parTraverseAll` — the original slice 5, tangential to read/transform querying;
  needs its own settling vs the existing `bynk.list.traverse`); the cross-shape
  `Map × Log` join + `Log` time-window builders (land with the storage `Log` slice);
  `@indexed`'s `bynk.index.ambiguous` note + add/remove auto-fixes (await
  compound-predicate routing); **labelled call arguments** (would realise the join
  combiners' `left:`/`right:`/`into:` named surface — v1 is positional); a general
  n-ary **tuple**; and per-entry DO storage keys (turn the index/query CPU wins into
  I/O wins).
- **`debugging.md`** — source-mapped step debugging for Bynk. **Phase 1** (the
  pragmatic base: breakpoints, stepping, and the call stack on `.bynk` source under
  the Node test runner and `workerd`/`wrangler dev`) shipped over v0.67–v0.72 (slices
  0–4), plus **Phase 2's on-ramp** (slice 5, v0.73: value descriptions via js-debug's
  in-debuggee generator). Reuses VS Code's JavaScript debugger via a thin
  `DebugConfigurationProvider` — no bespoke Debug Adapter. Decisions in ADRs
  [0103](../decisions/0103-source-map-contract.md) (source-map contract) and
  [0104](../decisions/0104-debug-launch-model.md) (debug-launch model); guide at
  `site/src/content/docs/book/guides/editor-and-tooling/debugging.md`. Phase 2's remainder was carried
  by `semantic-debugging.md` below.
- **`semantic-debugging.md`** — making the debugger *speak Bynk*: an editor-side
  `DebugAdapterTracker` that rewrites js-debug's `variables`/`scopes`/`stackTrace`
  responses into Bynk's vocabulary (runtime-agnostic, so it reaches `workerd`). Slices
  0–4 (v0.74–v0.77) shipped: the interposition model, values on both runtimes,
  capabilities/state as frame groups, the call stack named by Bynk operation (with the
  emitter `<file>.bynkdbg.json` sidecar), and lowered-temp suppression. Decision in ADR
  [0105](../decisions/0105-semantic-debug-interposition.md). The one named follow-on —
  surfacing the `by` actor in the frame — is parked in
  [issue #286](https://github.com/accuser/bynk/issues/286).
- **`crate-decomposition.md`** — a tooling track: `bynkc` decomposed from a
  monolith into a layered library set
  (`bynk-syntax`/`-render`/`-fmt`/`-check`/`-emit`/`-ide`), the human CLI moving
  up into the driver. All slices shipped (v0.60–v0.66); decisions in ADRs
  [0099](../decisions/0099-crate-layering-dependency-direction.md)–[0102](../decisions/0102-foundation-types-boundary.md)
  (+ the 0084 amendment).
- **`actors.md`** — actor declarations as boundary contracts (the `actor`
  declaration, the `by` clause, authentication schemes, identity). Q1–Q7 shipped
  (v0.45–v0.54); decisions in ADRs
  [0080](../decisions/0080-actor-schemes-closed-nominal.md)–0082, 0085,
  0088–[0092](../decisions/0092-cross-context-caller-value.md). The inaugural
  feature track. Q8 (replay/ordering) deferred to a future Events track —
  [issue #260](https://github.com/accuser/bynk/issues/260).
- **`lsp.md`** — the editor-experience connective plan (completion overhaul,
  navigation round-out, editor polish). Slices 0–7 + 9 shipped (v0.24–);
  decisions in ADRs
  [0093](../decisions/0093-completion-surface-contract.md)–[0095](../decisions/0095-unit-source-map.md),
  with the feature spec in [`../bynk-lsp-spec.md`](../bynk-lsp-spec.md). Remaining
  work tracked in issues
  [#257](https://github.com/accuser/bynk/issues/257) (editor-agnostic docs) and
  [#258](https://github.com/accuser/bynk/issues/258) (marketplace publishing).
  ([#259](https://github.com/accuser/bynk/issues/259), refinement-families nav,
  shipped v0.129 under the retired `editor-currency.md` track.)
- **`lsp-foundations.md`** — the foundation *under* the shipped LSP surface. An
  external review found the feature surface "unusually feature-complete" and then
  four foundational gaps that shared one shape: every gap was in the
  transport/lifecycle layer, and every test of that layer asserted on static
  shape rather than behaviour over time. The LSP analysed a different project than
  `bynkc`; cached rounds had no freshness gate; workspace folders were advertised
  but unimplemented; there was no startup analysis or dynamic watcher
  registration. Seven slices closed them (v0.175–v0.184): **0** — file identity, a
  project-relative `identity_path` beside the tree-relative `source_path` unit
  validation needs ([ADR 0198](../decisions/0198-file-identity-is-not-the-unit-validation-path.md));
  **A** — one project model, `bynk-ide` reading the manifest's `[paths]`
  `include`/`exclude` exactly as `bynkc` does, so the server analyses the *same*
  files ([ADR 0201](../decisions/0201-the-lsp-analyses-the-compilers-project-model.md));
  **B** — the freshness contract, an index-backed request refreshing to the buffer
  the client holds, never answering stale ([ADR 0202](../decisions/0202-the-freshness-contract.md));
  **C** — the `[lib]` seam, the server moved to `src/lib.rs` so integration tests
  name the crate and the `#[path]` hack retired (no ADR — a refactor); **D** —
  per-workspace state, a project-root-keyed map routing by the file's nearest
  `bynk.toml`, `did_change_workspace_folders`, the multi-root capability made true
  ([ADR 0204](../decisions/0204-per-workspace-project-state.md)); **E** — startup
  analysis + server-registered watchers, a `bynk.toml` tree-walk warming every
  project on activation and the server registering `didChangeWatchedFiles` itself
  so any client is notified (no ADR); **F** — one diagnostics scheduler, a single
  generation-based debounce over both modes at the configured delay (no ADR).
  Q1–Q6 all settled; the recurring lesson was to trace how each handler *uses* the
  analysis, not just how it reads it (rename *writes* many files → needs a
  whole-buffer freshness gate). The decisions live on in ADRs
  [0198](../decisions/0198-file-identity-is-not-the-unit-validation-path.md)/[0201](../decisions/0201-the-lsp-analyses-the-compilers-project-model.md)/[0202](../decisions/0202-the-freshness-contract.md)/[0204](../decisions/0204-per-workspace-project-state.md)
  and the spec-in-place ([`../bynk-lsp-spec.md`](../bynk-lsp-spec.md), consolidated
  in slice G). The **first track to run the [ADR 0167](../decisions/0167-feature-tracks-run-github-native.md)
  GitHub-native flow from the start** — spine issue first, doc via a settling
  draft PR. **Deferred follow-ons** (none blocking the theme): a per-URI root cache
  (routing re-walks the FS per request — a static→stateful change, its own perf
  increment), and the capability depth the spec's §8 now lists — local-binding
  rename, match-arm navigation, the consumed-context navigation half, auto-import,
  a test-run codelens.
- **`increment-allocation.md`** — a process track that removed the one structural
  reason parallel increments conflicted: the repo version and the ADR number are
  two strictly-increasing counters, and both were transcribed into shared files
  *while a PR was authored* (`scripts/bump-version.sh` into ~15 files; the ADR file
  + its index row), so two increments developed in parallel collided on every
  version-bearing file and the index table — and the loser silently shipped a
  number another had already taken. The fix: a feature PR now declares only
  **intent** in one `design/pending/<slug>.md` (bump level, changelog blurb, ADR
  prose — **no numbers**), and a per-merge automation assigns the counters on
  `main`, in merge order, where they cannot collide. All four slices shipped:
  the pending-increment format + a `cargo xtask check-pending` validator, in a new
  unpublished `xtask` workspace member (slice 0, [#688](https://github.com/accuser/bynk/pull/688))
  → the `cargo xtask stamp` command — read the pending files, assign each its next
  version + ADR number, run `bump-version.sh`, prepend the changelog row(s), write
  the numbered ADR(s) + index row(s), and delete the consumed file (slice 1,
  [#690](https://github.com/accuser/bynk/pull/690)) → the per-merge GitHub Actions
  workflow that runs the stamp on merge and pushes the result (slice 2,
  [#692](https://github.com/accuser/bynk/pull/692), v0.186) → `llms-full.txt` moved
  from a committed, drift-guarded copy to a build artifact regenerated by a
  `prebuild` npm hook (slice 3, the deferrable surface-shrink,
  [#694](https://github.com/accuser/bynk/pull/694)). The load-bearing decision lives
  in ADR [0206](../decisions/0206-allocation-on-main.md) (allocation happens on
  `main` by automation, in merge order — **per-merge, not a batched release PR**,
  because the ADR number must be assigned at every merge regardless; and
  **delete-what-you-consume** idempotency, which entangles version and ADR
  assignment into one atomic pass — the finding that folded the original slices 1
  and 2 into one and split the workflow out as its own). Two slices carried no ADR
  (infra-only). It lives on in the `xtask` crate (`stamp` / `check-pending`),
  `.github/workflows/stamp.yml`, `design/pending/` and its README, and ADR 0206.
  **Named follow-ons / caveats:** the **first live stamp run had not yet happened
  at retirement** — the workflow fires on the next increment that carries a
  `design/pending/` file, and that merge is the real end-to-end test; the
  surface-shrink stopped at `llms-full` (the 12 crate READMEs are published to
  crates.io and the 7 Book banners were not worth an Astro build-time injection, so
  both stay committed); and the mechanism depends on `main` being **unprotected**
  (the default `GITHUB_TOKEN` pushes directly and triggers no CI) — if `main` is
  ever branch-protected, the stamp must move to a GitHub App with a push-bypass or
  a stamp PR, as ADR 0206 records.
- **`deploy.md`** — the `bynk deploy` verb: provisioning + remote deploy, the
  capstone of the driver arc `doctor → new → dev → deploy`, realising the
  tooling roadmap §5.1 and the deferral `bynk dev` (ADR 0096 D4) named by
  name: "real, provisioned remote support is `deploy`'s defining problem, the
  next slice." The track's one genuinely new idea — the **provisioning-state
  model** (`bynk.deploy.lock`, the deploy-time analogue of `bynk.lock`: real
  Cloudflare resource ids live in persistent driver state, injected into
  regenerated config just before Wrangler runs, never sourced from it) — and
  its one genuinely new responsibility: this is the **first driver command
  with irreversible, outward-facing side effects**, the reason it was a track
  and not a fourth additive verb. All six slices shipped: **0** — the
  provisioning-state model + KV-only single-context MVP (v0.154,
  [ADR 0179](../decisions/0179-deploy-provisioning-state.md)/[0180](../decisions/0180-deploy-orchestration-idempotency.md),
  [#583](https://github.com/accuser/bynk/issues/583)) → **1** — DO migrations
  + queue provisioning, queues reconciling by create-every-run-and-treat-
  already-exists-as-success (v0.171,
  [ADR 0194](../decisions/0194-deploy-queues-and-delegated-do-migrations.md),
  [#600](https://github.com/accuser/bynk/issues/600)) → **2** — multi-context
  topology + Service-Binding deploy ordering, confirming empirically that
  Cloudflare resolves bindings at upload (a hard barrier, not a soft nicety)
  (v0.170, [ADR 0193](../decisions/0193-multi-context-deploy-ordering.md),
  [#601](https://github.com/accuser/bynk/issues/601)) → **3** — secrets at
  deploy time, the declared/read/supplied floor-not-census contract, values
  moved to `wrangler secret put` on stdin and never persisted (v0.172,
  [ADR 0195](../decisions/0195-secrets-at-deploy.md),
  [#602](https://github.com/accuser/bynk/issues/602); follow-up
  [#632](https://github.com/accuser/bynk/issues/632) on computed
  `Secrets.get` names, [ADR 0196](../decisions/0196-secret-reads-and-computed-names.md))
  → **4** — environments, `--env` threaded through the ledger and a
  driver-synthesised `[env.<name>]` config section (confirmed against
  Cloudflare's own docs that bindings are non-inheritable into a named
  environment, so the emitter — which never sees a deploy-time environment
  name — could not do this itself), queue/Service-Binding names qualified to
  avoid cross-environment collision, extended in the same PR to
  `bynk dev -- --remote` after review caught it reading only the default
  ledger section (v0.220.1,
  [ADR 0254](../decisions/0254-deploy-environments.md),
  [#835](https://github.com/accuser/bynk/issues/835)) → **5** — reconciliation
  maturity: per-resource-kind orphan reporting (a pure offline ledger-vs-source
  diff, so `--dry-run` never authenticates), KV drift detection once per
  deploy run (closing the one asymmetry where queues already self-healed but a
  deleted-out-of-band KV namespace did not), and `--prune` scoped to KV
  namespaces and queues alone — never a Worker, whose blast radius (routes,
  custom domains, cron triggers) is categorically larger — with idempotent
  deletion confirmed empirically against a real account rather than assumed
  (v0.220.2, [ADR 0255](../decisions/0255-deploy-reconciliation.md),
  [#839](https://github.com/accuser/bynk/issues/839)). Spec-in-place in
  `site/src/content/docs/book/guides/projects-build-and-deployment/deploy-to-cloudflare.md`
  and `run-locally.md`; surface lives in `bynk/src/deploy.rs`. **Deferred
  follow-ons** (none blocking the theme): release semantics — rollback,
  versioned deploys, traffic splitting — stayed an explicit non-goal
  throughout (§2), noted for a future track; the pre-flight's account
  selection stays `wrangler`-deferred and account-blind (a user pointed at
  the wrong Cloudflare account for a given environment still gets a
  pre-flight pass); pruning an orphaned Worker (`wrangler delete`) and the
  race window between `--prune`'s report and its delete call are both named,
  unclosed gaps in [ADR 0255](../decisions/0255-deploy-reconciliation.md).
  **One unresolved, load-bearing risk, not just a nice-to-have:** the
  packaging track (still an uncommitted local draft with no spine issue of
  its own) plans to re-address contexts as `org.package.context`, and
  `deploy`'s Worker names and ledger keys assume today's flat identity —
  whoever picks up packaging must sequence its naming cutover against
  `deploy`'s provisioned state, or a rename orphans already-live resources
  with no automatic recovery.
- **`message-bundles.md`** — the sibling `locale-capability.md` named but left
  unfiled at settling time: turned [ADR 0256](../decisions/0256-locale-capability-slice-1.md)'s
  shipped, bundle-free `render` (a `tag` it accepted but never consulted, "no
  bundle/lookup mechanism") into a real localiser, using mechanisms this
  compiler already had rather than inventing new ones — the multi-file-commons
  merge ([ADR 0160](../decisions/0160-multi-file-commons-test-barrel.md)) for
  "one locale per file, several files, one bundle," and `match` exhaustiveness's
  bounded-structural-coverage shape
  ([ADR 0169](../decisions/0169-nested-payload-patterns-and-match-arm-guards.md))
  for reference-bundle completeness. All three named slices shipped: **1**
  (v0.228.0, [ADR 0272](../decisions/0272-messages-construct-slice-1.md),
  [#859](https://github.com/accuser/bynk/issues/859)) — the `messages <tag>
  @reference { "code" => "template" }` construct as a commons item, a
  `(tag, code) -> template` lookup, and a generated bundle-scoped `render`
  composing with `bynk.locale.render`'s existing floor, given a real
  checker-visible signature via a synthetic function-table entry; **2**
  (v0.229.0, [ADR 0273](../decisions/0273-messages-checked-catalogue-slice-2.md),
  [#874](https://github.com/accuser/bynk/issues/874)) — multi-locale bundles
  actually render (`tag` finally read, not just accepted),
  `bynk.messages.incomplete` (reference-bundle completeness, one diagnostic
  per missing `(locale, code)` witness) and `bynk.messages.placeholder_mismatch`
  (cross-locale template-placeholder *set* agreement, order-insensitive), and
  the exported `messagesLocales`/`messagesReferenceLocale` set that unblocked
  the Locale track's own negotiation slice; **3** (v0.230.0,
  [ADR 0276](../decisions/0276-messages-icu-format-slice-3.md),
  [#878](https://github.com/accuser/bynk/issues/878)) — ICU MessageFormat
  (`plural`/`select`/`number`/`date` placeholders), parsed by a new
  self-contained mini-parser (`bynk-emit/src/emitter/icu.rs`, no
  `bynk-syntax` grammar change) and rendered by delegating to the host `Intl`
  object — no CLDR data bundled in the compiler — plus
  `bynk.messages.format_mismatch` and `bynk.messages.malformed_icu_syntax`.
  Spec-in-place in `design/tracks/message-bundles.md`'s own §4 (now retired
  with the doc; the decisions live on in the ADRs above); surface lives in
  `bynk-emit/src/emitter/emit.rs`, `bynk-emit/src/emitter/icu.rs`, and
  `bynk-emit/src/project/validate.rs`. **Deferred follow-ons, named not
  silently assumed away:** construction-site catalogue checking — does a
  `message(code).withText(...)` builder chain actually supply the parameter
  names its code's reference template declares — has no precedent anywhere
  in this compiler (every existing "declared shape checked at use" mechanism
  keys on an identifier, never a runtime `String` value) and was deliberately
  left unbuilt (§4.3/§7 M1); code identity ships as a bare, unnamespaced
  dotted `String` pending the still-unfiled packaging identity model (§4.5/§7
  M5 — the same gap `deploy.md`'s own retirement summary above names);
  slice 3's own named exclusions — `selectordinal`, `plural`'s `offset:`/`=N`,
  CLDR skeletons beyond a fixed style-keyword set, nested ICU dispatch, and
  construction-site argument-type checking against a code's declared ICU
  usage — each diagnosed rather than silently mishandled, not built. A real,
  pre-existing rough edge surfaced during slice 3 but not fixed: a context
  consuming a different commons' message bundle for its own `render` hits a
  `bynk.uses.name_conflict` if it also needs `bynk.locale`'s
  `message`/`withWhole`-family constructors (both export a symbol named
  `render`) — no fixture across any slice exercises cross-context bundle
  consumption, only a bundle testing its own commons.
- **`locale-capability.md`** — Bynk's first i18n surface: an ambient `Locale`
  capability (`current() -> Effect[LocaleTag]`) paired with a pure, total
  `render(tag, msg) -> String` — the runtime seam a validation message needs
  to become localised text, without touching predicate purity. All three
  named slices resolved: **1** (v0.221.0,
  [ADR 0256](../decisions/0256-locale-capability-slice-1.md),
  [#844](https://github.com/accuser/bynk/issues/844), PR #845) — the
  capability, `LocaleTag`/`Message`/`MessageArg`, and a bundle-free `render`
  (a fixed `"en"` on every platform this slice, `tag` accepted but unused),
  plus the `message`/`withText`/`withWhole`/`withNum`/`withMoment` builder
  API, living in a new firstparty commons `bynk.locale` (a plain `fn` inside
  an `adapter` has no export mechanism, forcing this placement); **2**
  (v0.231.0, [ADR 0277](../decisions/0277-locale-negotiation-slice-2.md),
  [#882](https://github.com/accuser/bynk/issues/882), PR #884) — Cloudflare-
  only real `Accept-Language` negotiation via RFC 4647 basic filtering
  against a context's uniquely-detected message bundle, shipped with a real,
  named limitation: a `uses`-clause name collision meant the shipped wiring
  could never be exercised end-to-end, verified only at the unit level;
  **closed by** (v0.232.0,
  [ADR 0278](../decisions/0278-locale-types-split.md),
  [#886](https://github.com/accuser/bynk/issues/886), PR #888) — splitting
  `bynk.locale` into a dependency-free leaf, `bynk.locale.types`
  (`LocaleTag`/`MessageArg`/`Message`), so a context calling
  `Locale.current()` no longer collides with a message-bundle commons's own
  synthesised `render` — closing the exact rough edge the sibling
  message-bundles track's own retirement summary above names, and verified
  end-to-end this time, not just at the unit level
  (`bynkc/tests/fixtures/positive/817_locale_bundle_wrapper_e2e`); **3** —
  retired in favour of message-bundles' own slice 3
  ([#878](https://github.com/accuser/bynk/issues/878),
  [ADR 0276](../decisions/0276-messages-icu-format-slice-3.md)): ICU
  MessageFormat resolved the ICU/CLDR dependency decision (L4) for both
  tracks. Surface lives in `bynk-check/src/firstparty/bynk.locale.bynk` /
  `bynk.locale.types.bynk`, the three platform bindings
  (`bynk-check/src/firstparty/bindings/bynk-{node,browser,cloudflare}.ts`),
  and `bynk-emit/runtime/src/locale.ts` (`negotiateLocale`). **Deferred
  follow-on, named not silently assumed away — the track's own stated payoff
  never shipped:** spine issue #838 framed this track's payoff as "a
  validation error escaping a boundary reaches the caller in their language
  with no handler code" — automatic boundary-codec integration, turning a
  refinement failure directly into a localised `Message`. That depends on a
  `predicate`-declaration language change (turning `ValidationError.message`
  from a free-text string into a `Message { code, params }` descriptor)
  which was never filed, has no design-notes section, and does not exist as
  of this retirement — every `render` call across all three slices is
  manual, handler-authored. A future track picking this up starts from the
  `predicate`-declaration gap named here, not from `Locale` itself (which is
  complete).
- **`identity-and-totality.md`** — phase 3 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), opened directly by
  `compiler-architecture.md`'s own retirement: node identity independent of position (`ExprId`,
  `FileId`), every side table total (`Ty::Error`, `expr_types`), the checker's core type
  (`Ty`/`TyId`) interned and `Copy`-cheap, and the analysis/emission boundary a type
  (`certify`/`CheckedProgram`) rather than a control-flow convention. Settled 3 August 2026 under a
  same-day review (§3, seven design questions), with one direction reversed twice in the process — first
  toward an `ExprKey(Span)` scaffolding step, then away from it once implementation work on T3.1
  found `43abc242` (a commit predating this track) had already shipped and already rejected that
  exact newtype, on the same grounds. All nine slices shipped: **T3.0** — an existing debug-only
  uniqueness check (finding #28) extended from `check_record`'s top-level-`fn` loop to
  service/agent handler bodies and test-case bodies, which had no collision protection at all;
  **T3.3a** — `Ty::Error` a real variant, given deliberate semantics at every exhaustive match the
  compiler's own exhaustiveness check found (11 real sites, not the 900+ raw mentions a grep
  count suggested); **T3.3b** — `expr_types` made total in full (**R4.3 closed**), at
  `type_of`/`type_of_block`'s two actual write choke points rather than the ~81-function
  internal-recovery-convention rewrite first estimated; **T3.4** — real `ExprId` allocated at parse
  (`Parser::alloc_expr_id`), `expr_types` re-keyed by it (**R2.4 closed for expressions, R2.5/R4.9
  functionally but not structurally** — `expr_types` is `HashMap<ExprId, TypedExpr>`, not the
  `IndexVec<ExprId, TyId>` R2.5/R4.9 literally name; see the open question below), catching and
  fixing a genuine cross-file `ExprId` collision bug (two independently-zero-based files colliding
  once `collect_unit_methods` merged their bodies) before it ever shipped; **T3.5** — real `FileId` on `Span`, stamped at the lexer (the one place
  a `Span` is ever first minted from real bytes) rather than the 160-construction-site conversion
  first estimated, exposing and fixing a latent bug in the LSP rename validator's own span
  reconstruction; **T3.6a** — `Hash`/`Ord` on `Ty`/`NamedKind`/`BaseType`, a 3-line derive diff
  touching zero call sites, closing half of R4.2 without needing any of T3.6b's interning work;
  **T3.7a/T3.7b** — `certify`/`CheckedProgram`, the single-file compile path then the
  project/batch path, closing R3.10 in full; T3.7a's own stated reason for excluding the
  project/batch path (that per-unit emission ran before that unit's build-wide gate was decided)
  was itself re-checked while implementing T3.7b and found to conflate whole-build atomicity
  (already correct, unconditional) with per-unit certification (the real, narrower thing R3.10
  asks for); **T3.6b** — real `Ty` interning, `TyId` the only currency above the intern table,
  landed as the three-stage rewrite (`bynk-check` atomically, then `bynk-emit`, then
  `bynk-ide`/`bynk-lsp`) the settling review predicted — the one slice in the track whose large
  estimate held rather than shrinking, ~250 sites across four crates, tracked to completion as
  its own issue ([#1072](https://github.com/accuser/bynk/issues/1072)) from a WIP branch that had
  the enum conversion done and nothing past it. `span_keyed_maps` reads 3, down from 27 — the
  remainder is `Ctx::pattern_binding_types`, a deliberate exclusion (the `PatId`/`ExprId` split
  the reference draws as out of scope on purpose, not residue left behind). Decisions in ADRs
  [0316](../decisions/0316-ty-interning-interior-mutability.md) (`Types::intern` takes `&self` —
  the table is reached from `Ctx`, whose other fields are `&mut` and routinely live across an
  interning call; a `&mut Types` would have made the borrow checker, not the type system, the
  thing every minting site was written around),
  [0317](../decisions/0317-ty-interning-atomic-not-cell.md) (the table is `Arc`/`Mutex`, not
  `Rc`/`RefCell` — the compiler itself is single-threaded, but the table rides out to
  `bynk-lsp`'s `async` `tower-lsp` handlers, which require `Send`), and
  [0318](../decisions/0318-ty-interning-one-table-per-build.md) (the table is owned per *build*,
  not per `check_record` invocation — a refinement to the settling review's own answer, forced by
  the project path funnelling every unit's `expr_types` into one shared sink, where per-unit ids
  would have been ambiguous). Surface lives in `bynk-check/src/checker.rs` and its
  `calls`/`expressions`/`kernels`/`linearity`/`refinements` submodules, `bynk-emit/src/emitter.rs`
  and `project.rs`, and `bynk-ide`/`bynk-lsp`'s completion/hover/navigation surfaces.
  **T3.6b's own two mistakes, both caught by the test suite rather than review, recorded because
  they are the failure mode interning specifically introduces:** a synthesised `TypedCommons`
  given a *fresh* interner table on the plausible-but-wrong reasoning that its `expr_types` starts
  empty (true at construction, false once case/property checks filled it in against a *different*
  table); and a `compatible` fast path on `TyId` equality that must not exist, since `compatible`
  is not reflexive for sealed boundary values (`Actor`/`ActorSum` are matched, never assigned, so
  even `t == t` must stay `false`). Both now pinned by regression tests; a debug-mode identity
  guard (each `Types` table draws a distinct tag, each `TyId` carries its table's, `resolve`
  compares them) catches a foreign-but-in-range `TyId` a bounds check alone would silently
  mis-resolve. **No unbuilt row in §6's slice table** — all nine named slices shipped, unlike every
  other track retired above. **One open question §6's own completion probe left, named here rather
  than silently dropped with the doc**: `expr_types` is `HashMap<ExprId, TypedExpr>`, functionally
  total (T3.3b/T3.4) but not the `IndexVec<ExprId, TyId>` R2.5/R4.9's literal "IndexVec, i.e. total"
  wording names — closing that structural gap was deliberately left as a question for whoever picks
  the compiler back up next, not decided or filed as residue here, since (unlike T3.6b) nobody has
  yet measured whether the `HashMap` shape is actually a problem worth an `IndexVec` migration to
  fix. What this track opens: phase 4 (the project model as its own crate, `bynk-project`) per
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), entry-gated on this track's
  own probe (`span_keyed_maps`) reading zero — met, modulo the stated `Ctx::pattern_binding_types`
  exclusion above. Retired 4 August 2026.
- **`content-ownership.md`** — `bynk-lsp` becomes the sole reader of `.bynk`
  project source content, so an unsaved editor buffer is visible everywhere in
  the IDE surface (completion, hover, signature help, go-to-declaration, and
  the published diagnostics round) instead of some paths silently reading
  stale on-disk content via `bynk-emit`'s `read_source` disk-read fallback —
  realising R2.3 for `bynk-emit`/`bynk-ide`, open since T0.7
  ([#1006](https://github.com/accuser/bynk/issues/1006)/[#1012](https://github.com/accuser/bynk/pull/1012)).
  Settled via a re-settling pass (the doc's first merge, #1087, left every §3
  question open despite being merged ready-for-review) that closed §3.1–§3.5
  for real and front-loaded three ADRs (0322–0324). All six slices shipped:
  **0** — `bynk-lsp`'s disk sweep + `for_each_unit` takes content
  ([#1089](https://github.com/accuser/bynk/issues/1089)) — merged from the
  original slices 0+1 under an implementation-time correction: §3.1's
  `ProjectDirs`/`resolve_dirs` design wasn't needed (`bynk_ide::discover_files`
  already closed the gap), recorded as
  [ADR 0325](../decisions/0325-content-ownership-seam-simplification.md),
  superseding [ADR 0322](../decisions/0322-content-ownership-seam-type.md);
  **1** — `symbols.rs`'s cross-file lookups take content, `Backend::project_files`
  retired ([#1092](https://github.com/accuser/bynk/issues/1092)), reaching
  `fs_below_driver=0` for `bynk-ide`; **2** — `AnalysisRoots::lower`'s own
  `bynk.toml` read joins the overlay
  ([#1094](https://github.com/accuser/bynk/issues/1094)); **3** —
  `bynk-testkit`, the cross-crate test-fixture replacement, proved on three of
  its four planned call-site groups
  ([#1096](https://github.com/accuser/bynk/issues/1096)); **4** — the
  remaining ~120 test call sites migrated, sub-sliced by crate across three
  PRs ([#1098](https://github.com/accuser/bynk/issues/1098)); **5** — the
  fallback itself deleted
  ([#1102](https://github.com/accuser/bynk/issues/1102)), surfacing three
  further real dependencies on it beyond what slice 4's migration covered
  (two production `bynk-lsp` request paths built their overlay from open
  buffers only; `AnalysisRoots::lower`/`discover_files`'s own manifest read
  had the identical gap for every manifest-backed caller, moved to callers
  above the driver per R2.3 rather than fixed inside `bynk-ide`; and a
  narrow, permanent, deliberate carve-out for adapter `.binding.ts` reads,
  whose path is only known post-parse and so can never be pre-enumerated the
  way `.bynk` files are) — each fixed in the same PR rather than shipped as
  silent breakage, with a real `Backend`-driven behaviour test
  (`an_unsaved_edit_in_one_file_is_visible_to_completion_in_another`,
  `type_receivers_slow_path_sees_a_closed_files_disk_content`) proving the
  property this track exists for. `fs_below_driver` reads 0 for `bynk-ide`,
  3 for `bynk-emit` (the enumeration walk, the adapter-binding carve-out, and
  the manifest-read carve-out — all now named-and-intentional rather than
  residual, though the probe itself doesn't yet say so structurally; filed as
  [#1104](https://github.com/accuser/bynk/issues/1104), a probe-precision
  follow-on, not reopening any of the three decisions). No new ADR beyond
  0325 above — every other correction found under implementation was
  recorded in the doc and in each slice's own PR, not elevated to a design
  decision. Surface lives in `bynk-emit/src/project/discovery.rs` and
  `paths.rs`, `bynk-ide/src/lib.rs`, `bynk-lsp/src/content.rs` and `lib.rs`,
  and the new `bynk-testkit` crate. Retired 6 August 2026.
- **`project-model.md`** — phase 4 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), opened directly by
  `identity-and-totality.md`'s own retirement: the project model (discovery, the unit graph, the
  schema registry) moved below both `bynk-check` and `bynk-emit` into its own crate, and `bynk-ide`
  repointed at a `bynk-check`-native analysis entry point instead of `bynk-emit`, closing the CI-gated
  dependency-graph check R10.2 asks for. Settled under a same-branch settling review (spine
  [#1107](https://github.com/accuser/bynk/issues/1107), settling PR
  [#1108](https://github.com/accuser/bynk/pull/1108), 6 August 2026) that argued all six of its design
  questions; one (Q3) surfaced a finding the original draft didn't anticipate — `bynk-ide`'s real
  dependency wasn't on a relocatable discovery function but on `run_checks`, an orchestrator that also
  checks — and grew the phase's actual shape past what the draft's relative-size-3 rating assumed.
  Three ADRs front-loaded before slicing:
  [0326](../decisions/0326-project-model-phase4-scope.md) (extract today's name-keyed shape; the typed
  `ProjectGraph`/`UnitId`/`ContractHash` defer to phase 8),
  [0327](../decisions/0327-project-model-symbols-boundary.md) (the module boundary is a five-part test
  plus a composite rule, not "no literal `bynk_check` import" — a check that took four review passes to
  state completely), and
  [0328](../decisions/0328-project-model-analysis-entry-point.md) (the new `bynk-check` entry point
  closes R10.2 without moving `run_checks` itself, accepting temporary, named duplication as phase 5's
  to remove). All three named slices shipped: **P4.0** — the `bynk-project` crate skeleton:
  `discovery.rs`, `graph.rs`, `paths.rs`, `consistency.rs`, `schema_registry.rs`'s
  `SchemaRegistry`/`parse`/`serialize` (not `reconcile`), `AttributedError`
  ([#1113](https://github.com/accuser/bynk/issues/1113)/[#1114](https://github.com/accuser/bynk/pull/1114),
  closing **R3.7, R3.8, R3.9**); **P4.1** — `bynk_check::analysis::analyse_project`, the narrow
  discovery→parse→resolve→check entry point ADR 0328 named, with `symbols.rs` and
  `ProjectAnalysis`/`ContextSequenceInfo`/`ContextBoundaryInfo` relocated to `bynk-check`
  ([#1115](https://github.com/accuser/bynk/issues/1115)/[#1117](https://github.com/accuser/bynk/pull/1117),
  review fixes in [#1119](https://github.com/accuser/bynk/pull/1119)) — two scope corrections found
  under implementation, not deferred: the per-file `check_context_constraints`/
  `check_context_declarations` transitive closure (~3,800 of `validate.rs`'s ~5,000 lines) moved to
  `bynk-check/src/context_checks.rs`, and `run_checks`'s own discovery→group→resolve orchestration
  (~2,070 lines) moved to `bynk-check/src/project_model.rs`/`check_pipeline.rs`; a differential fixture
  (`bynk-check/tests/differential_analysis.rs`) pins the new entry point's diagnostics against
  `run_checks`'s `Mode::Analyse` arm, later widened to pin a seventh residual-gap category
  (test/integration-suite processing) a post-merge review caught mis-filed as orthogonal; **P4.2** —
  `bynk-ide` repointed at the new entry point, all nine `bynk_emit::project`/`bynk_emit::emitter` reach
  points closed, `bynk-ide/Cargo.toml`'s `bynk-emit` dependency line deleted
  ([#1122](https://github.com/accuser/bynk/issues/1122)/[#1123](https://github.com/accuser/bynk/pull/1123),
  closing **R10.2**) — grounding its own regression fixtures found `check_platform_lock` was already
  unreachable from the editor's analysis before this slice too (the editor always analyses as the
  default Cloudflare platform/Bundle target, under which platform-lock can never fire), correcting the
  tracking issue's own six-category count down to five genuine regressions, pinned in
  `bynk-lsp/tests/analysis_residual_gap.rs` and named in the CHANGELOG. §3.5 separately found R3.11
  already closed by prior paydown (#1078), corrected directly in the reference appendix rather than
  cited as a slice's own close. `ide_emit_edge` reads absent — the CI-gated dependency-graph check R10.2
  asked for, already built (T0.0) and already running continuously, needed no new probe to flip. The
  accepted debt this phase names rather than resolves: `run_checks`'s `Mode::Analyse` arm still
  duplicates the new entry point's work, and the editor's project analysis is diagnostically faithful to
  it minus five checks (`messages`-bundle validation, locale-bundle ambiguity, event-subscription
  validation, function-type-boundary checks, and everything inside a `suite`/`test integration` body)
  until phase 5 ports them. What this track opens: phase 5 (semantics centralisation — `validate.rs`
  dissolves into `bynk-check`, `run_checks`'s checking half folds onto P4.1's entry point, deleting the
  duplication ADR 0328 accepted), entry-gated on this track's own probe (`ide_emit_edge`) reading
  absent — met. Surface lives in the new `bynk-project` crate in full, `bynk-check/src/analysis.rs`,
  `context_checks.rs`, `project_model.rs` and `check_pipeline.rs`, and `bynk-ide/src/lib.rs` and its
  `architecture.rs`/`sequence.rs`/`symbols.rs`/`wire_contract.rs`. Retired 8 August 2026.
- **`semantics-in-the-checker.md`** — phase 5 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), opened directly by
  `project-model.md`'s own retirement note above: every remaining whole-project check still living in
  `bynk-emit` relocates to `bynk-check`, so `bynk-check` is the one crate that checks (R3.5) and
  `bynk-emit` originates no diagnostic of its own. Settled under a same-branch settling review (spine
  [#1126](https://github.com/accuser/bynk/issues/1126), settling PR
  [#1127](https://github.com/accuser/bynk/pull/1127), 8 August 2026) that argued all five of its design
  questions; Q2 was the load-bearing one — the emission/checking boundary P4.1 drew informally, without
  its own settling review, turned out to already be a shipped, `CHANGELOG`-named, fixture-pinned live
  regression in the editor's diagnostics (`bynk-check/src/analysis.rs`'s own seven-category residual-gap
  accounting), not an architectural judgment call still open to debate — which settled "all seven
  categories are in scope" with more force than the draft anticipated, sequenced by whether each closes
  a live regression (categories 2, 3, 4, 6, 7) or only architectural compliance (categories 1, 5, both
  already unreachable from the editor before this track and after it, for the same
  `Platform::default()`/`BuildTarget::Bundle`-hardcoding reason `project-model.md` found for
  `check_platform_lock`). Q3 folded into the same finding. Three ADRs front-loaded before slicing:
  [0329](../decisions/0329-semantics-phase5-rule-scope.md) (R4.6, R4.11 and R10.4 stay in scope
  narrowly, as verify-only items — all three already read landed in Appendix D),
  [0330](../decisions/0330-semantics-phase5-check-relocation-scope.md) (all seven categories relocate,
  split by priority not by in/out — the most load-bearing of the three), and
  [0331](../decisions/0331-semantics-phase5-function-boundary-hook.md) (`check_function_type_boundaries`
  moves into `bynk-check`, closing the optional-hook seam `bynk-check` reached back through). All six
  named slices shipped: **P5.0** — `check_messages_bundles`/`check_locale_bundle_ambiguity` relocated as
  `phase_messages_bundles`/`phase_locale_bundle_ambiguity`, closing categories 2–3
  ([#1128](https://github.com/accuser/bynk/issues/1128)/[#1129](https://github.com/accuser/bynk/pull/1129));
  **P5.1** — `check_event_subscriptions` relocated as `phase_event_subscriptions`, closing category 4
  ([#1130](https://github.com/accuser/bynk/issues/1130)/[#1131](https://github.com/accuser/bynk/pull/1131));
  **P5.2** — `check_function_type_boundaries` relocated as `phase_function_type_boundaries`,
  `phase_group`'s optional hook deleted and called directly instead, closing category 6 and ADR 0331
  ([#1132](https://github.com/accuser/bynk/pull/1132)); **P5.3** — `schema_registry::reconcile` relocated
  to a new `bynk-check::schema_registry` module and `check_platform_lock` relocated as
  `phase_platform_lock` on a from-scratch pure resolution walk (not `bynk-emit`'s own TypeScript-building
  helper of that name), closing categories 1 and 5 structurally, not observably
  ([#1133](https://github.com/accuser/bynk/pull/1133)); **P5.4** — `process_tests`/
  `process_integration_tests` split at the check/emit boundary rather than ported whole: the checking half
  (target/participant resolution, `stub` resolution, case/property body type-checking) relocated to a new
  `bynk-check::test_suites` module, TypeScript emission stayed in `bynk-emit::project::tests_emit` as a
  caller of it, closing category 7 (the last and the one `analysis.rs`'s own author flagged as needing
  more care) — go-to-definition/find-references inside a test file restored too, since both relocated
  functions still populate `RefSink`
  ([#1134](https://github.com/accuser/bynk/pull/1134)); **P5.5** — the two sites outside the
  seven-category accounting: `bynk.secrets.computed_name` (a real, `CompileError::new`-constructed
  diagnostic whose own comment claimed it reached the editor — true only until P4.2 repointed `bynk-ide`
  off `run_checks` entirely, stale silently after, named an open risk rather than a scoped item by the
  settling pass) relocated to `bynk_check::secrets::secret_reads_of`, and
  `bynk.project.schema_registry_corrupt` relocated to
  `bynk_check::schema_registry::parse_or_diagnose`; `validate.rs` (empty since P5.3) deleted; `bynk-emit`'s
  crate doc and `Cargo.toml` description corrected to what actually remains — TypeScript emission plus
  `compile_project`/`run_checks`'s per-unit build sequencing (R10.1)
  ([#1135](https://github.com/accuser/bynk/pull/1135)). `emit_diagnostics` moved 49/53 (true/naive, this
  track's own baseline) → 37/41 → 30/34 → 30/34 (P5.2's diagnostics were already `bynk-check`-owned) →
  25/27 → 6/8 → **4/6** — the named floor (§5 of the retired doc): four registered codes remain, all
  `#[cfg(test)]` assertion *strings* in `bynk-emit/src/project.rs`'s own test module, referenced as
  expected output rather than constructed; naive stays above true because two non-diagnostic literals
  (`bynk.locale`, `bynk.toml`) share the `bynk.` prefix without being registered codes. `R4.6`/`R4.11`
  reverified clean throughout — every new `bynk-check` call site reached `ResolvedCommons` through its
  real constructor, no hand-rolled construction. Every category's pin in
  `bynk-lsp/tests/analysis_residual_gap.rs` flipped from a pinned absence to either positive coverage (the
  five live regressions) or a documented stay-absent assertion (the gap-in-name-only sites); the
  differential fixture in `bynk-check/tests/differential_analysis.rs` gained dedicated parity tests along
  the way and needs no further widening — no divergence exists left to prove parity on. Surface lives in
  `bynk-check/src/project_model.rs`, `schema_registry.rs`, `test_suites.rs` and the new `secrets.rs`;
  `bynk-emit/src/project.rs`, `project/schema_registry.rs`, `project/tests_emit.rs` and
  `emitter/secrets.rs` (`project/validate.rs` deleted). Retired 9 August 2026. Opens phase 6 (the IR, per
  the trajectory) — its own reference-doc rationale ("move the checks first and the IR only has to carry
  what emission needs") is exactly the boundary this track drew, category by category, rather than
  leaving as a fuzzy architectural preference for phase 6 to reopen.
- **`the-ir.md`** — phase 6 of [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), spine
  [#1137](https://github.com/accuser/bynk/issues/1137): `bynk-emit` gains a typed IR
  (`ir.rs`/`ir/lower.rs`, both landing inside `bynk-emit` rather than as the reference's own separate
  `bynk-ir`/`bynk-lower` crates — [ADR 0332](../decisions/0332-the-ir-crate-location.md), Part 10's
  own crate split deferred to phase 7 for want of a second consumer), and the emitter's own dispatch
  decisions move off re-derived AST name-matching onto reads of a resolved `Callee`/`IrItem`/`TyId`
  value. Settled across three front-loaded design questions
  ([ADR 0332](../decisions/0332-the-ir-crate-location.md) — crate location;
  [ADR 0333](../decisions/0333-the-ir-callee-in-bynk-check.md) — `Callee` classification is new
  `bynk-check` work R6.10 commissions, not phase-5 scope missed;
  [ADR 0334](../decisions/0334-the-ir-lowering-totality-discipline.md) — a certified-program-only
  lowering pass enforces `IrExpr`'s total-by-construction guarantee without needing R4.9's `IndexVec`
  conversion first), then run as three arcs. The **IR construction** arc (P6.0–P6.24, ~25 slices)
  built `Callee` classification, `IrExpr`/`IrItem`/`IrHandler` and their lowering pass, closing R6.5's
  data-loss defect structurally (`body_writes_state` reads `Callee::Store` directly — no
  name-matched receiver, the "strongest single argument" the ADR-0076 trigger check named) along the
  way — landmarks include the `?`/`is` desugars
  ([ADR 0337](../decisions/0337-question-ir-lowering.md)/[ADR 0338](../decisions/0338-is-ir-lowering.md))
  and the `lower_service_item_ir` safety probe reaching zero panics across the whole fixture corpus,
  down from ~51 ([ADR 0347](../decisions/0347-remaining-root-causes-closed.md)). The **completion
  plan** arc (§6a, P6.25–P6.41, its own eighteen slices) made the `ast_importers` probe itself
  false-zero-resistant (a `use super::*;` glob-inheritance hardening a code review caught,
  [#1259](https://github.com/accuser/bynk/pull/1259)) and converted every declaration-read the
  original grounding pass had named, closing at a probe reading of 7 — three files short of the 0
  first named, each for a reason traced rather than assumed, with its own remit explicitly ending
  short of retirement. The **retirement plan** arc (§6b, P6.42–P6.58, seventeen slices) took both
  routes §6a's own hand-off point had named and left untaken: a systematic sweep of
  `project.rs`'s and `emitter.rs`/`emit.rs`/`lower.rs`'s own remaining surface (Phases G/H), then a
  second re-settling (P6.58) arguing the result. `project.rs` cleared entirely — nine slices relocated
  its remaining reads to the `bynk-check`/`bynk-project` crates that already owned the data, or
  re-exported a type from a `bynk-check` module whose own public API was already parameterised by it
  (the [ADR 0352](../decisions/0352-reexport-exprid-from-bynk-check.md)-style `ExprId` precedent, applied four
  more times), landing `ast_importers` at 5 and clearing `project/diagnostics.rs` with it (it rode on
  `project.rs` via the same glob-inheritance rule). Phase H's own conversions closed several
  independent live defects along the way without moving the probe at all — a shadowing hazard in
  cross-context call detection re-derived syntactically instead of reading the checker's own resolved
  `Callee::Cross`, duplicated store-field-annotation walks that could silently diverge, and a
  backwards `Ast ⇄ Ir` dependency where the lowering pass called up into the emitter — while three
  originally-planned conversions (a full `AgentShapeIr`/`ProviderShapeIr` mirror, and a `TypeShape`
  route for two `emitter.rs` predicates) were traced against their own real consumers and declined
  rather than force-built, each for a written reason.

  **`ast_importers` retires at 5, not 0 — the criterion re-settled (P6.58), not missed.** The floor is
  `bynk-emit/src/emitter{,/**}` exactly: `emitter.rs` (~60% of its own remaining AST references
  blocked on three structural facts — no unit-level IR, since every `lower_*_item_ir` function takes
  the AST declaration as its own input; `bynk_check::checker::Ty::Base`'s own `BaseType` parameter
  forcing the AST import into even the fully IR-native `ts_ty`; no `IrExpr` children iterator to
  replace `expr_children`/`statement_exprs`, compounded by an external-reference walk needing the
  source-declared name a resolved `Ty::Named` erases); `emitter/emit.rs` and `emitter/lower.rs`
  (each counted twice over — by their own Q7-settled body-rendering/phase-7-codec residue and by the
  same glob-inheritance rule, independent of either file's own content, for as long as `emitter.rs`
  itself imports the AST); `emitter/workers.rs` and `emitter/workers_entry.rs` (declaration reads
  needing a `TypedCommons` two slices confirmed genuinely isn't in scope at their own call sites).
  `AST_IMPORTER_EXCEPTIONS` did not grow to reach this floor at any point in either arc. Breaks a
  circularity neither the original completion criterion nor phase 7's own forward-reference had named:
  phase 7's `bynk-ts` printer's entry condition was "this track's probe reads 0," but ~52 references in
  `emitter.rs` alone are `bynk-ts`'s own work by the codec re-settling's ruling
  ([ADR 0358](../decisions/0358-codec-layer-resettling.md)) — one shared predicate-message mapping is
  literally half-consumed by the already-excluded codec renderer — so the renderer family could never
  leave before `bynk-ts` existed to receive it, and `bynk-ts` could never start under the old wording
  until the renderer family left. `bynk-ts`'s own entry condition now reads the named floor plus that
  boundary, not a literal zero this phase's own scope could never have reached.

  Surface lives in `bynk-emit/src/ir.rs`, `ir/lower.rs` (both new), `emitter.rs`, `emitter/emit.rs`,
  `emitter/lower.rs`, `emitter/workers.rs`, `emitter/workers_entry.rs` (the five files the floor names),
  `project.rs` (cleared), `bynk-check/src/checker.rs` (`Callee`), `resolver.rs`, `contract.rs`,
  `actors.rs`, `project_model.rs`, and `bynk-project/src/discovery.rs`. Fifty-one ADRs
  (0332–0382) carry its decisions in full; `xtask/src/greenfield_status.rs`'s own `ast_importers`
  probe stays in the tree, gated, reading 5 — not deleted at retirement, a regression ratchet phase 7
  inherits and drives down as it builds the printer this floor's own residue names. **Deferred follow-ons,
  named rather than left implicit** (the track's own §7, "Forward references," carries the full
  entry-condition table): the `bynk-ts` tree and printer itself, gated on this floor
  (phase 7); carving `bynk-ir`/`bynk-lower` as their own crates once `bynk-ts` gives the IR a second
  consumer (phase 7); severing `bynk-emit`'s remaining `bynk-check` dependency (phase 7 or later);
  a cross-unit `CheckedProgram` persistence layer — the real prerequisite for a full
  `IrItem::Agent`/`Provider` enumerator `project.rs`'s own compose-time wiring still wants — named
  *unopened, no trigger yet*, not scoped; `Question`'s own three-way desugar fork for R5.9 (unproposed);
  three narrowly-scoped `TypedCommons`-only helpers for `write_header`'s own remaining
  declaration-content checks, and a full `AgentShapeIr` beyond the store-field-kind dedup P6.53 landed
  (both unproposed, and may turn out to be the same helper). Retired 19 August 2026. Opens phase 7 (the
  printer, per the trajectory) inheriting a named, argued rendering-subtree boundary instead of a
  probe reading zero with no map of what's inside it.

- **`the-typescript-tree.md`** — phase 7 of [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md),
  spine [#1293](https://github.com/accuser/bynk/issues/1293): a new `bynk-ts` crate (TS tree, printer,
  source map) becomes the single writer of every character of generated TypeScript — `bynk-emit`
  builds nodes, `bynk-ts` prints them — inheriting phase 6's own named boundary (`emitter.rs`/
  `emitter/emit.rs`/`emitter/lower.rs`/`emitter/workers.rs`/`emitter/workers_entry.rs`, floor 5)
  instead of a probe reading zero with no map of what was inside it. Settled across four
  front-loaded design questions
  ([ADR 0385](../decisions/0385-typescript-tree-crate-carve-timing.md) — `bynk-ts` carved as a
  crate in the first slice, not built in-module and carved later, since carving it also
  manufactures the second IR consumer ADR 0332 deferred the `bynk-ir`/`bynk-lower` split on;
  [ADR 0386](../decisions/0386-typescript-tree-verbatim-hatch.md) — the migration escape hatch is
  a statement-level `Verbatim` node with a closed `VerbatimOrigin` enum and a companion textual
  lint, since a byte-golden fixture alone can't verify what an opaque block hides;
  [ADR 0387](../decisions/0387-typescript-tree-any-elimination-scope.md) — `TsType::Any` is
  eliminated in full, a 2–3-site residual named and deferred to R7.7's runtime-typing work rather
  than re-opening phase 6's IR;
  [ADR 0388](../decisions/0388-typescript-tree-r8-scope.md) — R8.1–R8.22 splits four ways: twelve
  rules already closed, five closing as a byproduct of this track's own conversion, two (R8.2,
  R8.14) getting named slices, one shared with phase 8), then run as six arcs. **Arc A** (5
  slices, P7.0–P7.4, independent of the tree) landed the `ts_writes`/`ts_any` gated probes
  ([#1296](https://github.com/accuser/bynk/issues/1296)), verified R7.7 already closed, narrowed
  `ts_any` 55 → 31, and gave `wrangler.toml` its own `TomlDocument`/printer, closing R7.6/R8.20.
  **Arc B** (5 slices, P7.5–P7.9) carved the `bynk-ts` crate per ADR-A, replaced `CompiledFile`
  with a typed `Artefacts`/`Document` (R7.8), named the printer's existing readability guarantee
  (R7.5, partial), and built the first real node algebra (`TsStmt`/`TsExpr`/`TsType`/`TsDecl`)
  against `events_fanout.rs`'s own concrete shape before converting the `ts_type_ref`/`ts_ty`
  type-building family (P7.9) to build real `TsType` internally instead of hand-`format!`-ing
  text. **Arc D** (P7.d1–P7.d3, the R8 rule closures) carved `bynk-ir`/`bynk-lower` out of
  `bynk-emit` with no code deleted — the split ADR 0332 deferred in phase 6 for want of a second
  consumer, landing once `bynk-ts` supplied one
  ([ADR 0392](../decisions/0392-p7d1-ir-lower-crate-carve.md)) — unified `bynk-check`'s and
  `bynk-emit`'s independently-maintained brand-predicate copies
  ([ADR 0393](../decisions/0393-p7d2-brand-predicate-unification.md)), and revisited P6.56's
  declined JSON-codec-seed attempt for real, now that it could read `Callee::Intrinsic`
  ([ADR 0394](../decisions/0394-p7d3-json-codec-seed-callee.md)). **Arc C** (the bulk of the
  track, dozens of slices) converted `bynk-emit`'s own emission call sites to real `bynk-ts` trees
  file by file — `contracts.rs`/`secrets.rs`/`runtime_use.rs`, Arc C's own originally-named
  first-slice trio, turned out not to need conversion at all (they build JSON or aren't emission
  code, found by P7.8/[#1313](https://github.com/accuser/bynk/issues/1313), a correction rather
  than an error since the JSON/TS distinction was invisible before Arc B's own `Document` type
  existed) — `events_fanout.rs`, `workers.rs`, `workers_entry.rs`, `project.rs`'s `emit_test_main`/
  `emit_composition_root` and its per-item dispatch, `emitter/emit.rs`'s `emit_free_fn`/
  `emit_provider`/`emit_service`/`emit_agent`/`emit_stub_class`, and `project/tests_emit.rs`'s own
  wrapper-function family all converted, `lower.rs`'s per-splice-point opaque output staying a
  deliberate, permanent exclusion throughout
  ([ADR 0391](../decisions/0391-arc-c-lower-rs-permanent-exclusion.md)). **Arc E** (7 slices)
  converted `emitter/serialisation.rs` in four bounded clusters plus two caller-side wrappers
  ([ADR 0398](../decisions/0398-arc-e-serialisation-rs-conversion-decomposition.md)). **Arc F and
  the closing floor-arguing arc** ([#1449](https://github.com/accuser/bynk/issues/1449)–
  [#1502](https://github.com/accuser/bynk/issues/1502)) resolved every named residual rather than
  leaving it open-ended: `pred_condition_and_message` converted for real once two missing
  `TsBinaryOp` variants (`>=`/`<=`) were added, the same "add the operator, don't wall it off"
  precedent `LessThan`/`InstanceOf`/`In` each already used; `inject_runtime_imports` turned out to
  be a plain construction-order fix, not entangled with the source-map question it was first
  thought to depend on; and the `verbatim_sites` capstone
  ([#1486](https://github.com/accuser/bynk/issues/1486)) converted `emit_project`/
  `emit_test_module`/`emit_integration_module` — the three orchestrator functions that stayed
  `String`-typed at their own top level regardless of how completely their internals converted —
  to return real trees printed once at the write boundary.

  **All four gated probes retire at an argued floor, not the flat zero §5 first proposed — the
  same honesty `ast_importers` (floor 5, not 0) already modelled for phase 6.** `ts_any` retires
  at **26**
  ([ADR 0404](../decisions/0404-ts-any-residual-six-families.md),
  [#1459](https://github.com/accuser/bynk/issues/1459)/[#1460](https://github.com/accuser/bynk/issues/1460)):
  26 sites across seven files collapse into six already-(or newly-)argued families (collection-
  kernel element types, the Durable Object stub, cross-context dispatch casts, and R7.7's own
  runtime-error-type residual); no site among them turned out newly tractable. `verbatim_sites`
  retires at **2**
  ([ADR 0399](../decisions/0399-ts-any-verbatim-sites-floor-correction.md)/
  [ADR 0407](../decisions/0407-verbatim-sites-capstone-callee-cascade-and-nested-checkpoint.md),
  confirmed unchanged by the #1486 capstone): `project.rs`'s adapter-binding copy loop (an
  adapter binding's own foreign, user-authored TypeScript, copied in verbatim so `compose`'s
  import resolves and the `tsc` gate checks the `implements` contract) and its `runtime.ts`
  staging (a committed npm build artifact — `emitter::emit_runtime_module()`'s own return
  value), neither ever generated by `bynk-emit`. `ts_writes` retires at **809**
  ([ADR 0409](../decisions/0409-ts-writes-final-floor-after-1486.md),
  [#1501](https://github.com/accuser/bynk/issues/1501)): 614 permanent and individually argued
  (`lower.rs`'s 371 under ADR 0391; the four Decision-C hand-written class wrappers
  `emit_provider`/`emit_service`/`emit_agent`/`emit_stub_class`, 126 together, each building its
  own wrapper into a local buffer and wrapping the whole thing as one `TsStmt::raw`;
  `emit_contract_guarded_body`'s 8 message-text-and-source-map-splice-entangled sites;
  `workers_entry.rs`'s and `tests_emit.rs`'s already-read-end-to-end 106
  ([ADR 0408](../decisions/0408-ts-writes-sampled-files-end-to-end.md)); `__eventsDispatch`'s
  opaque carve-out, 3), 190 a newly-named permanent structural category (identifier/type-name/
  message-text `String` construction feeding an already-real node's leaf field, the same
  representational choice P7.9 already made explicit for `TsType::Named`'s pre-rendered text), and
  5 real, small, tractable sites named but not scheduled (a bare blank-line `writeln!` in a
  handful of functions not yet promoted to their own top-level `Vec<TsStmt>` signature).
  `verbatim_origins` retires at **1**
  ([ADR 0410](../decisions/0410-verbatim-origins-floor-at-retirement.md),
  [#1502](https://github.com/accuser/bynk/issues/1502)): only the `NotYetConverted` variant has a
  live reference anywhere in `bynk-emit/src`, at the identical two sites `verbatim_sites` already
  names permanent; `Contracts`/`Secrets`/`RuntimeUse` are dead in production (only `bynk-ts`'s own
  unit-test fixtures still reference them), kept rather than removed per this track's own §9
  "Risks" precedent — orthogonal, later cleanup, not a retirement blocker.

  Surface lives in `bynk-ts/src/{lib,program,printer,source_map,lint}.rs` (the new crate, ~9,500
  LOC), `bynk-emit/src/emitter.rs`, `emitter/{emit,lower,workers,workers_entry,serialisation,
  events_fanout,toml_doc,wrangler}.rs`, `project.rs`, `project/tests_emit.rs`, the carved
  `bynk-ir`/`bynk-lower` crates, and `xtask/src/greenfield_status.rs` (four gated probes —
  `ts_writes`, `ts_any`, `verbatim_origins`, `verbatim_sites` — stay in the tree, not deleted at
  retirement, the same regression-ratchet precedent `ast_importers` set for phase 6). Twenty-one
  ADRs (0385–0410, minus five numbers — 0396, 0397, 0400, 0401, 0402 — that belong to a
  concurrent, unrelated property-generator track) carry this track's own decisions in full.
  **Deferred follow-ons, named rather than left implicit:** incrementality — query granularity,
  `UnitSignature`, the query firewall — gated on exactly the four probes this retirement settles
  (phase 8); R8.16's deferred data-model half, a typed `ProjectGraph`, named by phase 4's own
  retirement note (phase 8); a further crate re-graph beyond `bynk-ts`/`bynk-ir`/`bynk-lower`,
  e.g. R10.5's `bynk-driver` consolidation (named in the reference, *unopened, no trigger yet*);
  removing the three dead `VerbatimOrigin` variants (§9, separate cleanup); the small `ts_writes`
  bucket-C residual, 5 sites (§5/#1501, named but not scheduled). Retired 29 August 2026. Per the
  trajectory's own "a phase's track opens when the previous phase's probe reads zero" rule, this
  retirement is what makes phase 8 openable — but §10 ("What this phase causes") already names
  phase 8 as needing phases 3 and 4 *together with* this one, and its own settling review still
  needs to ground a fresh spine issue against the current tree, the same way this track's own
  opening did against phase 6's, rather than assuming the trigger alone is sufficient.
- **`incrementality.md`** — phase 8 of [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md),
  spine [#1507](https://github.com/accuser/bynk/issues/1507), **the trajectory's last phase**: every
  compiler output decomposed to the granularity at which it is invalidated —
  `Tokens(FileId)`/`Ast(FileId)` at file level, `UnitSignature(UnitId)` at unit level (declarations
  only, no bodies), `Body(DefId)`/`TypeOf(DefId)` at definition level, `ProjectGraph` at project
  level — with `UnitSignature` proved stable under any edit to a body inside that unit (the R3.14
  firewall). The scheduler that would actually memoise these queries (R3.15) is a separable
  decision this phase commits the granularity for and explicitly defers, per Q3 below.

  Settled across five design questions under review on the settling branch
  ([ADR 0412](../decisions/0412-incrementality-unit-signature-shape.md)–
  [ADR 0414](../decisions/0414-incrementality-no-memo-table-this-phase.md)). Three (Q1, Q2, Q4) each
  turned on a concrete fact the draft hadn't yet checked, narrowing the option space rather than
  reversing the draft's own leaning: **Q1** found no existing type in the workspace is already
  signature-shaped enough to widen — ADR 0200's `combined_types_for` computes only one of design
  notes §15's four required-annotation categories, and every closer candidate (`UnitTable`'s own
  `FnDecl`/`Handler`/`StoreField` types) carries a full body or initialiser — so `UnitSignature` is
  a new type wrapping `combined_types_for`'s existing output unchanged, plus fresh projections read
  from `UnitTable`, compared through a canonical, span/trivia/documentation-erased rendering
  extending ADR 0200's own `canon_type`/`service_normal_form` rather than a new erasure scheme
  ([ADR 0412](../decisions/0412-incrementality-unit-signature-shape.md)). **Q2** found sharing
  completion's own `PROJECT_UNIT_CACHE` with the diagnostics path was never actually available —
  `bynk-check` cannot depend on `bynk-ide`, the crate graph runs the other way — so the settled
  answer builds one new, shared `Tokens(FileId)`/`Ast(FileId)` cache in `bynk-project` instead, plus
  the durable path↔`FileId` interning table it needs, since `FileId` was reallocated fresh on every
  `phase_parse` call rather than interned across them
  ([ADR 0413](../decisions/0413-incrementality-shared-file-level-cache.md)). **Q3** settled that this
  track builds no memo table of any kind — R3.15's own scheduler decision defers whole, on the
  reasoning that its own trigger ("a hand-rolled table measurably becoming the bottleneck") cannot
  fire before this phase's own granularity exists to be a bottleneck in
  ([ADR 0414](../decisions/0414-incrementality-no-memo-table-this-phase.md)). **Q4** audited
  `UnitSignature`'s field list field-by-field against the real `FnDecl`/`Handler`/`StoreField`/
  `ProviderDecl`/`ServiceDecl` shapes, excluding every body or body-adjacent field
  (`requires`/`ensures`, `StoreField.init`/`.annotations`) and — found only once P8.2's own fixture
  was reasoned through — every field's own `Span`/`trivia`/`documentation`, which shift under an
  edit elsewhere in the same file even when nothing semantically relevant changed. **Q5** settled the
  gated probe's own shape as a one-time existence-and-proof check, not a shrinking count — the first
  probe on this trajectory shaped as a proof rather than a floor.

  All six settled slices shipped: **P8.0** ([#1510](https://github.com/accuser/bynk/issues/1510)) —
  the `incremental_query_types`/`keystroke_latency` probes themselves; **P8.1**
  ([#1517](https://github.com/accuser/bynk/pull/1517)) — `UnitId`/`UnitSignature` in `bynk-check`;
  **P8.2** ([#1518](https://github.com/accuser/bynk/pull/1518)) — the property test proving
  `UnitSignature`'s canonical rendering is stable under a body-only edit; **P8.3**
  ([#1519](https://github.com/accuser/bynk/pull/1519)) — a typed `ProjectGraph`, landing in
  `bynk-check` beside `UnitId` rather than in `bynk-project` as the track doc originally assumed,
  since `bynk-project` cannot depend on `bynk-check`'s own `UnitId`
  ([ADR 0415](../decisions/0415-p8-3-project-graph-shape-and-placement.md)); **P8.4**
  ([#1520](https://github.com/accuser/bynk/pull/1520)) — the durable path↔`FileId` interning table
  and the shared parse cache Q2 specified, plus two real forks the settling review didn't examine:
  `ExprId` allocation needed the identical durability treatment as `FileId` (a cached file's stale
  `ExprId`s could collide with a freshly-parsed sibling file's fresh ones), and the shared cache
  stores the strict parse only, not completion's own recovery-tolerant parse, since the two are
  genuinely different parser configurations
  ([ADR 0416](../decisions/0416-p8-4-durable-parse-cache-expr-id-and-strict-vs-recovery.md));
  **P8.5** ([#1521](https://github.com/accuser/bynk/pull/1521)) — `DefId`/`Body(DefId)`/
  `TypeOf(DefId)` in `bynk-check`, split into `DefId::Fn`/`DefId::Handler`/`DefId::ProviderOp`
  (a provider op turned out to need its own identity variant — reusing `HandlerDefId`'s shape let
  two ops of the same provider collide on one key, caught in this PR's own review) and built with a
  fresh `CheckSinks` per call, not wired into any production check path
  ([ADR 0417](../decisions/0417-p8-5-defid-split-and-fresh-sinks.md)).

  **`incremental_query_types` retires at *satisfied*, not a floor** — the first gated probe on this
  trajectory shaped as a proof rather than a shrinking count: `UnitSignature`, `ProjectGraph`,
  `Body`/`TypeOf` all exist as real code in `bynk-check`, the shared file-level cache is migrated
  (`PROJECT_UNIT_CACHE` deleted), and P8.2's own stability test is present. `keystroke_latency`
  (trend-only) stays "not measured," per Q3/Q5's own settled scope — no scheduler ships in this
  phase to produce a real number, and none is owed by this phase's own completion criterion.

  Six ADRs, 0412–0417, carry every decision in full — the first three (0412–0414) front-loaded at
  the settling PR merge, the remaining three (0415–0417) each recording a real fork an implementing
  PR's own review found that the settling review had not examined, the same "flag the fork, don't
  silently absorb it" discipline every prior track on this trajectory has applied.
  **Deferred follow-ons, named rather than left implicit:** R3.15's scheduler decision (salsa or a
  hand-rolled memo table — *unopened, no trigger yet*: needs a hand-rolled table measurably
  becoming the bottleneck, which cannot fire before this phase's own granularity exists to be a
  bottleneck in — tracked as [#1523](https://github.com/accuser/bynk/issues/1523)); R10.5's
  `bynk-driver` consolidation (*unopened, no trigger yet* —
  [#1525](https://github.com/accuser/bynk/issues/1525)); a lossless CST (rowan) (*unopened, no
  trigger yet*: needs a real per-file reparse timing measured as costly, which P8.4's own interning
  table is the first place such a timing could be collected, but collecting it was not this phase's
  job — [#1524](https://github.com/accuser/bynk/issues/1524)); an emit-side
  `UnitSignature`-equivalent keyed on `Artefacts` (R7.8) (*unopened, no trigger yet* — Q1's own
  settled scope covers the check side only — [#1526](https://github.com/accuser/bynk/issues/1526)).
  Retired 30 August 2026.

  **Postscript (2 September 2026, [#1537](https://github.com/accuser/bynk/issues/1537)):** the 30
  August post-restructuring review found that of the four levels above, only P8.4's shared cache had
  a production consumer and only P8.2's test read `UnitSignature`; `ProjectGraph` (P8.3) and
  `Body`/`TypeOf` (P8.5) — 990 lines — were reachable from their own tests alone, with no scheduler
  to call them and, per R3.15/#1523, no trigger yet for one. Both were deleted, the same P5 decision
  the IR cutover (#1542) reached for phase 6's expression IR; `UnitSignature` and its stability test
  stay as the R3.14 proof #1523's trigger presupposes. `incremental_query_types` was re-settled to
  certify the decision in both directions — the surviving levels present, the deleted ones absent —
  so re-adding either without a consumer changes the committed reading. ADR 0415 and ADR 0417 stand
  as the record of what was built; the ADR #1537's own PR carries supersedes their "landed" status.

  **This is the trajectory's last phase.** Per `bynk-compiler-trajectory.md` §1, its endpoint — "the
  compiler Bynk ships today, feature for feature, rebuilt on the architecture in
  `bynk-greenfield-compiler.md`" — is reached at this retirement, not before. This retirement PR
  therefore closes `../bynk-compiler-trajectory.md` itself alongside this track and its spine, per
  that document's own §1 and this track's own §12 — the one retirement on this trajectory that
  closes two documents, not one. What the trajectory's own eight phases do not close, named so a
  future reader does not mistake silence for completeness: R3.15's scheduler decision, R10.5's
  `bynk-driver` consolidation, rowan's lossless-CST question, and an emit-side signature concept for
  `Artefacts` — each a real, later decision with its own trigger, not inherited from any phase that
  came before it.

- **`the-ir-cutover.md`** — the follow-on to phase 6 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), spine
  [#1542](https://github.com/accuser/bynk/issues/1542): opened 30 August 2026 (settling PR
  [#1543](https://github.com/accuser/bynk/pull/1543)) to execute the "cutover" `the-ir.md` settled as
  its own Q7/#1175 but never sliced — routing `bynk-emit/src/emitter/lower.rs`'s dispatch *reads*
  through `bynk-lower`'s fifteen then-unconsumed entry points and `bynk-ir`'s twenty-one unconsumed
  types, after the 30 August post-restructuring review
  ([`../reviews/2026-08-30-post-restructuring-review.md`](../reviews/2026-08-30-post-restructuring-review.md))
  found phase 6 had built an IR the emitter never consumed. **Retired 2 September 2026 on the opposite
  decision to the one it opened with: the cutover stops, and the unconsumed lowering is deleted.**

  What shipped as planned: **Slice 1** ([#1556](https://github.com/accuser/bynk/issues/1556)/
  [#1558](https://github.com/accuser/bynk/pull/1558), [ADR 0418](../decisions/0418-un-defer-http-method-rendering.md))
  closed the four build-then-discard detours the review named and the `HttpMethod` rendering surface
  ADR 0355 had deferred; **Slice 2** was found already satisfied (both "unconsumed" signature helpers
  had a same-crate production wrapper); **Slice 3.1** ([#1564](https://github.com/accuser/bynk/issues/1564)/
  [#1565](https://github.com/accuser/bynk/pull/1565)) closed `bynk-lower`'s two live `todo!()` gaps.

  What did not: **Slice 3.2**, the expr/stmt-core cutover, was accepted on two premises — a mechanical,
  byte-identical retype, landing as one slice so the lowering family never existed in two copies —
  and its own branch (`archive/slice3-2-expr-stmt-core`, 19 commits, never merged) falsified both.
  Against `main`: `emitter/lower.rs` 6,321 → 10,117 lines; 56 `_v2` sibling functions duplicating
  AST-typed ones, none of which was retyped or deleted; a per-body static gate choosing between the two
  paths at each of the 3 of 7 flipped entry points; 6 production `todo!()`s; `ts_writes` 809 → 1,079;
  two goldens accepted as "structurally unrecoverable" diffs; seven follow-on issues for parity gaps.
  Every flip found a real behavioural difference between the paths, each a bug in the IR path, and the
  residual diffs needed `bynk-ir` widened. That is a second code generator being brought to parity with
  the first, gated per body — `bynk-compiler-trajectory.md` §6's question 3 and P5, reproduced by the
  track opened to close them. The re-settling
  ([#1573](https://github.com/accuser/bynk/pull/1573), the track doc's own §10) priced finishing to
  parity (not less than the cost already paid, open-ended, for an end state that still emits strings)
  against deletion, and chose deletion per the trajectory's own §8: "a phase's estimate is wrong by a
  large factor … the phase boundary is the stopping point."

  **A finding the review missed, found while pricing:** the expression lowerer *was* reachable in
  production on `main` — through `lower_event_subscriber_shapes_ir → lower_service_item_ir →
  lower_service_handler_ir → lower_block_ir → lower_expr_ir`, for every `from Events(E)` service,
  lowering every handler body and keeping two booleans. The review's "zero callers" counted direct
  callers only. `lower_ident_ir`'s terminal `unreachable!()` was live on that path with a safety
  argument scoped to a different caller.

  The four D-slices then executed the decision, `rustc` as the worklist rather than the inventory:
  **D0** ([#1574](https://github.com/accuser/bynk/issues/1574)/[#1575](https://github.com/accuser/bynk/pull/1575))
  repointed the detour at the two shape-only helpers it actually needed, zero-diff by construction;
  **D1** ([#1576](https://github.com/accuser/bynk/issues/1576)/[#1577](https://github.com/accuser/bynk/pull/1577))
  deleted 48 `bynk-lower` functions, four `LowerIrCtx` fields and their methods, and every `todo!()` the
  crate carried — `bynk-lower/src/lib.rs` 10,195 → 2,123 lines — finding 121 of 134 tests went (not the
  ≤73 estimated: 51 reached the lowerer through a shared helper) and re-creating the twenty-one that had
  pinned a *kept* helper only through a deleted constructor; **D2**
  ([#1578](https://github.com/accuser/bynk/issues/1578)/[#1579](https://github.com/accuser/bynk/pull/1579))
  deleted 22 `bynk-ir` items — `bynk-ir/src/lib.rs` 1,923 → 634 lines — finding `EmbedIr` had an
  in-crate consumer and `StoreFieldIr::init` was `IrExpr`'s last use (the field went instead), and
  rewrote the crate doc and every surviving doc comment that narrated a deleted item; **D3**
  ([#1580](https://github.com/accuser/bynk/issues/1580), this retirement) recorded the refusal in
  `bynk-greenfield-compiler.md` Part 15.1's four-field form, added the gated `unconsumed_ir_items`
  adoption probe the review's Part 5 §8 asked for, and closed the spine. The probe earned its place
  before it merged: its first run found two more `pub` items with no reader outside their crate
  (`EmbedIr`, `LowerIrCtx`); its own review then found it let the two IR crates vouch for each other —
  run against pre-D0 `main` it would have missed every `bynk-ir` type, since `bynk-lower`'s own
  unconsumed constructors named them — and, once both owners were excluded, five more (`IndexIr` and
  the four `MUTATING_*_OPS` tables, read only from `bynk-lower`). All resolved by inlining the two
  aliases, demoting the struct and moving the tables beside their one reader, never by arguing a
  floor: the final accounting is 47 `bynk-ir` public items = 23 deleted + 2 inlined + 4 relocated +
  1 demoted-in-`bynk-lower`-territory aside, **19 kept**, each with a reader outside both crates.

  **What stays declined, named rather than left implicit:** ADR 0381's six conversions and ADR 0366's
  `TypeShape::Refined` AST embedding (unchanged from the track's own §2); `emit_worker_compose`'s
  `Message`-arm protocol check (ADR 0355, reconfirmed for a stronger reason — the per-unit
  `CheckedProgram` drop); R5.9's is-binding scopes (ADR 0338), moot with the lowering that needed them;
  the seven Slice 3.2 satellite issues ([#1566](https://github.com/accuser/bynk/issues/1566)–[#1572](https://github.com/accuser/bynk/issues/1572)),
  closed as superseded. Phase 6's own retirement floor (`ast_importers` = 5) and the trajectory's §1
  endpoint are not reopened. Phase 8's twin decision — the unadopted query layer,
  [#1537](https://github.com/accuser/bynk/issues/1537) — is the same question on different evidence
  and is not decided here. Two ADRs carry the decisions: ADR 0418 (Slice 1) and the retirement ADR this
  slice adds, superseding `the-ir.md`'s Q7 and ADR 0338.

- **`runtime-semantics.md`** — spine [#1648](https://github.com/accuser/bynk/issues/1648), opened from the
  [2026-10-01 language-implementation review](../reviews/2026-10-01-language-implementation-review.md)
  ([#1647](https://github.com/accuser/bynk/pull/1647)). The review found that the gates certified "the
  output type-checks and matches its golden", not "the program behaves as the spec says". Goldens had
  blessed an agent-state reload fault for months. The track's theme was that emitted programs do what the
  spec says, and that the gates check it. Settled 1 October 2026
  ([#1681](https://github.com/accuser/bynk/pull/1681), v0.290.1); every slice shipped by 4 October
  (v0.290.2–v0.302.0).

  **The four settled questions, each with its ADR.**
  - **`==` is structural**, and defined only on equality-supporting types (S3,
    [#1652](https://github.com/accuser/bynk/issues/1652), ADR 0421). It shipped with or before the
    state-shape slice, as §3.1 required: once state decodes into fresh objects, a reference `==` made an
    invariant like `status == Paid implies …` silently never fire.
  - **Agent state is stored in the wire shape** and decoded on load, with no tolerant loader (S0,
    [#1649](https://github.com/accuser/bynk/issues/1649), the track's P0, ADR 0422). Both S3 and S0 shipped
    in [#1687](https://github.com/accuser/bynk/pull/1687), v0.291.0.
  - **`Matches` patterns are admitted by an automaton ambiguity check** (S2,
    [#1651](https://github.com/accuser/bynk/issues/1651), ADR 0423), with `String.replace` inserting
    literally (S1, [#1650](https://github.com/accuser/bynk/issues/1650)). Both shipped in
    [#1689](https://github.com/accuser/bynk/pull/1689), v0.292.0.
  - **`Int` is the JS safe-integer domain**, enforced at every entry (S8,
    [#1657](https://github.com/accuser/bynk/issues/1657), ADR 0425,
    [#1693](https://github.com/accuser/bynk/pull/1693), v0.295.0).

  **The other correctness slices.**
  - **S4** identifier hygiene ([#1653](https://github.com/accuser/bynk/issues/1653), ADR 0428) and **S7**
    unreachable match arms ([#1656](https://github.com/accuser/bynk/issues/1656), ADR 0429), both in
    [#1698](https://github.com/accuser/bynk/pull/1698), v0.299.0.
  - **S5** `is` bindings across `&&` and a negated `else`
    ([#1654](https://github.com/accuser/bynk/issues/1654), ADR 0427) and **S6** tsc-clean workers builds
    ([#1655](https://github.com/accuser/bynk/issues/1655)), both in
    [#1695](https://github.com/accuser/bynk/pull/1695), v0.297.0.
  - **S9** an unbound `Effect` is an error ([#1658](https://github.com/accuser/bynk/issues/1658),
    ADR 0426), in [#1694](https://github.com/accuser/bynk/pull/1694), v0.296.0.
  - **S10** inference and suite-diagnostic locations
    ([#1659](https://github.com/accuser/bynk/issues/1659)), in
    [#1696](https://github.com/accuser/bynk/pull/1696), v0.298.0.
  - Found while settling:
    - **S11** workers agent calls use the boundary codec
      ([#1678](https://github.com/accuser/bynk/issues/1678), ADR 0424,
      [#1692](https://github.com/accuser/bynk/pull/1692), v0.294.0);
    - **S12** handler signature types must resolve
      ([#1679](https://github.com/accuser/bynk/issues/1679), #1694);
    - **S13** store keys must be keyable ([#1680](https://github.com/accuser/bynk/issues/1680), #1696).
  - Found in review:
    - **S14** store collection keys are own properties
      ([#1685](https://github.com/accuser/bynk/issues/1685),
      [#1690](https://github.com/accuser/bynk/pull/1690), v0.293.0);
    - **S15** a generic function's comparisons bound its callers' type arguments
      ([#1688](https://github.com/accuser/bynk/issues/1688), ADR 0430), with
      [#1700](https://github.com/accuser/bynk/issues/1700), visibility rules holding in handler bodies.
      Both shipped in [#1702](https://github.com/accuser/bynk/pull/1702), v0.300.0.
  - **#291** platform capabilities under `bynkc test`, re-scoped onto the track
    ([#291](https://github.com/accuser/bynk/issues/291), ADR 0431,
    [#1705](https://github.com/accuser/bynk/pull/1705), v0.301.0):
    - deterministic doubles;
    - per-operation `stub`;
    - case-scoped stubs that no longer leak;
    - every example's suite run in CI.

    Its follow-on was a context's optional brand on a `uses`-commons type
    ([#1704](https://github.com/accuser/bynk/issues/1704), ADR 0432,
    [#1707](https://github.com/accuser/bynk/pull/1707), v0.301.1).

  **The gates.**
  - **G0** behavioural fixtures ([#1660](https://github.com/accuser/bynk/issues/1660),
    [#1683](https://github.com/accuser/bynk/pull/1683), v0.290.2). A positive fixture's `expected_run.txt`
    runs its suites through the real `bynkc test`, strictly in both directions. `InMemoryStorage` now
    clones, so `bynkc test` observes storage as workerd does. Each later slice added its runtime proof
    there. The baseline fixture's expected failures were deleted one slice at a time, reaching
    `passed=10 failed=0` at #1690.
  - **G1** the doc gate checks every `bynk` block ([#1661](https://github.com/accuser/bynk/issues/1661)),
    and **G2** brought diagnostic coverage and registry drift under the gated `diagnostic_coverage`
    probe, at a floor of 4 ([#1662](https://github.com/accuser/bynk/issues/1662)). Both shipped in
    [#1701](https://github.com/accuser/bynk/pull/1701), v0.299.1.
  - **G3** diagnostic recovery ([#1663](https://github.com/accuser/bynk/issues/1663), ADR 0433,
    [#1709](https://github.com/accuser/bynk/pull/1709), v0.302.0):
    - per-declaration resolve-then-check;
    - a skipped declaration's name still known;
    - error-typed bindings for failed patterns and `let`s;
    - every syntax error reported by the CLI;
    - an exact-set mode for negative fixtures, so "no spurious diagnostics" is now checkable.

  **Done-when, met.**
  - Every §4 slice landed.
  - The four §5 ADRs are written (0421, 0422, 0423, 0425).
  - `behaviour_fixtures.rs` runs in CI under `BYNK_REQUIRE_TSC`.
  - `InMemoryStorage` clones.

  **Follow-ons, named rather than left implicit; all stay open:**
  - [#1697](https://github.com/accuser/bynk/issues/1697): emitted names derived from user names (S4);
  - [#1691](https://github.com/accuser/bynk/issues/1691): held-map coverage (S14);
  - [#1686](https://github.com/accuser/bynk/issues/1686): leaked workerd processes;
  - [#1703](https://github.com/accuser/bynk/issues/1703): a suite whose target uses a generic type fails
    `tsc`;
  - [#1706](https://github.com/accuser/bynk/issues/1706): a stub `fails` throws where the docs promise
    an `Err`. This one needs a language decision;
  - [#1708](https://github.com/accuser/bynk/issues/1708): `bynkc check` panics on a suite property body
    with a type error, found by G3's mutation sweep;
  - [#1710](https://github.com/accuser/bynk/issues/1710): partial-parse checking on the project path,
    which G3 named as out of scope.

  The 2026-10-01 review's other track, toolchain pins as gates
  ([#1670](https://github.com/accuser/bynk/issues/1670)), is separate and unaffected. Retired 4 October 2026.

- **Toolchain pins as gates** — spine [#1670](https://github.com/accuser/bynk/issues/1670), opened
  from the [2026-10-01 language-implementation review](../reviews/2026-10-01-language-implementation-review.md)
  ([#1647](https://github.com/accuser/bynk/pull/1647)). Part 0 of that review re-measured the eight asks
  of the [3 September toolchain review](../reviews/2026-09-03-compiler-toolchain-review.md) and found that
  none had landed or been filed. The Rust half of the toolchain was pinned with care; the Node half (the
  tools that run emitted code) stated versions to users as if they were tested contracts. The track's
  theme was the review's own: "the fix in every case is a gate, not a bump". Its end state was every
  external-tool version the toolchain states to users either checked by a gate or covered by a written
  policy, and the release running the same suite, the same way, as the PR gate.

  The track never had a doc in `design/tracks/`. Its open questions were small enough that each slice's
  issue carried its own decisions, and the spine's checklist served as the track. So this retirement
  removes no doc and changes no row in the tracks table.

  **What shipped** (all seven slices, 5 October 2026):
  - **T1 + T4** ([#1671](https://github.com/accuser/bynk/issues/1671),
    [#1674](https://github.com/accuser/bynk/issues/1674);
    [#1713](https://github.com/accuser/bynk/pull/1713), v0.303.1):
    - `NODE_MAJOR_FLOOR` raised from 18 to 22, the oldest supported Node;
    - the CI and release test legs on Node 22, so the strip-types gate runs for real;
    - its skips panic under `BYNK_REQUIRE_TSC`.
  - **T2** ([#1672](https://github.com/accuser/bynk/issues/1672),
    [#1714](https://github.com/accuser/bynk/pull/1714), v0.303.2):
    - emitted TypeScript verified under TypeScript 5 (the floor) and 7 (the current major);
    - `bynk doctor` checks the `tsc` major, warning below the floor and reporting an untested newer major
      without failing `--strict`;
    - every `npx` fallback aligned on one constant.
  - **T5** ([#1675](https://github.com/accuser/bynk/issues/1675),
    [#1727](https://github.com/accuser/bynk/pull/1727), v0.303.3,
    [ADR 0434](../decisions/0434-act-on-compiler-skew.md)):
    - wherever `bynk` runs a second compiler, it acts on `doctor`'s skew classification;
    - that is `bynk test` always, and `check`, `fmt`, `dev` and `deploy` under `BYNK_BYNKC`;
    - a minor skew warns once per process, and a major skew refuses unless allowed.
  - **T6** ([#1676](https://github.com/accuser/bynk/issues/1676),
    [#1726](https://github.com/accuser/bynk/pull/1726)):
    - the release and bootstrap gates run `cargo nextest run --workspace --locked --profile ci`, like the
      PR gate;
    - the retry policy is stated once, in `.config/nextest.toml`;
    - drift guard: `xtask/tests/suite_harness.rs`.
  - **T7** ([#1677](https://github.com/accuser/bynk/issues/1677),
    [#1728](https://github.com/accuser/bynk/pull/1728)):
    - every `wasm-bindgen-cli` install must be pinned to `Cargo.lock`'s `wasm-bindgen` version
      (`xtask/tests/wasm_bindgen_pin.rs`);
    - the stale 0.2.126 pin moved to 0.2.127;
    - the Workers `compatibility_date` policy is Part 3 of
      [`../bynk-release-discipline.md`](../bynk-release-discipline.md): reviewed at each release, moved
      only after the workerd smokes pass. The date itself stayed at `2024-11-01`.
  - **T3** ([#1673](https://github.com/accuser/bynk/issues/1673),
    [#1729](https://github.com/accuser/bynk/pull/1729), v0.303.4):
    - the VS Code extension's `bynkServerVersion` names the last shipped release, not the workspace
      version. It had named releases that didn't exist since `v0.290.0`;
    - `release.yml`'s `server-pin` job moves it after each release;
    - `scripts/check-server-pin.sh` checks the release on every CI run and in `verify`;
    - the extension judges a `PATH` server by its own version.

    Its Decision B, the release cadence, was the maintainer's call. Monthly milestones are the cadence
    from 1.0. **Before 1.0, a release is tagged at each track retirement** (step 6 of the lifecycle in
    [`../tracks/README.md`](../tracks/README.md)), plus any user-facing fix that can't wait. This
    retirement is the first release under that rule.

  **Done-when, met.** Each version the toolchain states to users is now gated or written down:
  - TypeScript: by the 5/7 verification and `doctor`;
  - Node: by the floor and the Node 22 legs;
  - the LSP server release: by `check-server-pin.sh` and the offline `server_pin.rs`;
  - `wasm-bindgen-cli`: by its drift test;
  - the compatibility date: by a written policy.

  The release runs the PR gate's harness and profile.

  **Not duplicated:** the review's ask 8, repointing the dead `design/tracks/*.md` citations, is slice S8
  of the crate-hygiene track [#1533](https://github.com/accuser/bynk/issues/1533) and stays there.

  **Follow-ons, named rather than left implicit:**
  - [#1686](https://github.com/accuser/bynk/issues/1686): leaked workerd processes. This stays open and
    affects local runs of the gates this track tightened.
  - On 0.x every release is a minor skew, so ADR 0434's major refusal can't trigger before 1.0. This is
    recorded in the ADR. Treating 0.x minor skew as major would change `Skew::classify`, and with it what
    `doctor` reports, so it is left as a question for 1.0 rather than a filed issue.

  Retired 5 October 2026.
- **`interop.md`** — spine [#1973](https://github.com/bynk-lang/bynk/issues/1973): adopting Bynk one
  context at a time beside existing TypeScript Workers, in both directions. The cross-context wire
  format becomes a published contract, a caller that is not Bynk gets an identity a handler can tell
  apart from a Bynk context, that caller builds against a generated typed client, and a Bynk context
  can call a Worker that is not Bynk over a Service Binding. Settled 16 October 2026 (settling PR
  [#1996](https://github.com/bynk-lang/bynk/pull/1996)), with all nine settling questions resolved
  with the maintainer that day.

  **The settling survey found a live defect before any slice ran:** `/_bynk/call/` was
  reachable on every route a Worker served, so `X-Bynk-Caller` could be forged from the public
  internet, not only by a Worker holding a Service Binding. That contradicted ADR 0092's premise. It
  was fixed first, outside the track (Q1).

  **What shipped**, in order (all 16 October 2026):
  - **I0, out of track:** a per-deployment call secret, `BYNK_CALL_SECRET`, sent as
    `X-Bynk-Call-Secret` and checked on every `/_bynk/call/` and `/_bynk/event/` request before
    anything is decoded ([#2004](https://github.com/bynk-lang/bynk/pull/2004), v0.335.0,
    [ADR 0479](../decisions/0479-deployment-call-secret.md)).
  - **I5 (D4, #1972):** experimental `bynk.cloudflare` `Service`,
    `capability Billing = Service @worker("legacy-billing")`, a derived capability bound as
    `SERVICE_BILLING`. `bynk deploy` warns when the named Worker is missing, and `bynk dev` binds a
    stand-in ([#2008](https://github.com/bynk-lang/bynk/pull/2008), v0.335.1,
    [ADR 0480](../decisions/0480-foreign-worker-service-capability.md)).
  - **I1 (D1, #1969):** wire format version 1, generated from the compiler's `WireModel` with a drift
    guard, published as the [wire format reference](../../site/src/content/docs/book/reference/wire-format.md); callers send
    `X-Bynk-Wire: 1` ([#2009](https://github.com/bynk-lang/bynk/pull/2009), v0.338.0,
    [ADR 0483](../decisions/0483-wire-format-is-a-published-surface.md)).
  - **I2 (D2 mechanism, #1971):** every cross-context call and event delivery is signed with
    HMAC-SHA256 under a key one caller shares with one callee (`BYNK_CALL_TO_<CALLEE>` /
    `BYNK_CALL_FROM_<CALLER>`), replacing I0's shared secret
    ([#2012](https://github.com/bynk-lang/bynk/pull/2012), v0.340.0,
    [ADR 0485](../decisions/0485-per-edge-call-signature.md)).
  - **I3 (D2 surface, #1971):** a context admits callers that are not Bynk by declaring each as an
    actor with the `Foreign` scheme, `actor Ledger { auth = Foreign(secret = "…", worker = "…") }`;
    `bynk deploy` mints the edge key and prints the `wrangler secret put` hand-off
    ([#2015](https://github.com/bynk-lang/bynk/pull/2015), v0.341.0,
    [ADR 0486](../decisions/0486-foreign-caller-actors.md)).
  - **I4 (D3, #1970):** a context that declares a foreign caller gets a typed TypeScript client,
    `workers/<worker>/bynk-client.ts`, typed per caller so an unadmitted call fails `tsc`, with its
    runtime in `@bynk/wire-client` (`bynk-emit/wire-client`) and foreign callers pinned in
    `bynk.foreign.toml`, whose breaking hash change `bynk deploy` refuses
    ([#2023](https://github.com/bynk-lang/bynk/pull/2023), v0.343.0; no ADR: the track's ADR plan assigned none to I4, whose decisions D3/Q6–Q7 are recorded below).

  **The settled decisions**, for the code comments that cite them:
  - **D1 / Q2:** the wire format is versioned independently of the compiler, like ADR 0310's ABI;
    the callee accepts a range of `X-Bynk-Wire` versions, and the contract hash still detects
    signature skew within a version (ADR 0483).
  - **D2 / Q3–Q5:** a `Foreign` actor scheme, with `CallerId` staying a `String`; the deploy mints
    edge secrets and prints the hand-off; every internal request is signed, binder-less `on call`
    handlers included (ADRs 0485, 0486).
  - **D3 / Q6–Q7:** the callee's deploy *refuses* a hash change that breaks a declared foreign
    caller's pin (updating the pin is the override); the client runtime is a separate package
    versioned with the wire format, not part of ADR 0310's emit ABI.
  - **D4 / Q8:** deploy warns, never refuses, on a missing named Worker; dev binds a per-instance
    stand-in (ADR 0480).
  - **Q9:** native `WorkerEntrypoint` RPC is recorded as a candidate for a future track, not built.

  **Follow-ons, named rather than left implicit:**
  - Native `WorkerEntrypoint` RPC (Q9): a candidate for a future track, worth doing if Bynk-to-Bynk
    calls move to RPC too.
  - `@bynk/wire-client` is not published to npm; the docs say to depend on it from a file path or
    git. The generated client does not compile under `noUncheckedIndexedAccess`, documented as a
    limitation.
  - [ADR 0490](../decisions/0490-contract-mismatch-body-keeps-expected.md) (#2054) keeps `expected`
    in the `409 ContractMismatch` body, since only an authenticated caller can reach it and removing
    it would need wire format version 2.

  This track's doc, `design/tracks/interop.md`, is removed. Code comments that cited its sections now
  cite this entry. Retired 17 October 2026.

- **`documentation.md`** — spine [#557](https://github.com/bynk-lang/bynk/issues/557): documentation and web
  presence, from the mdBook book to a single site at `bynk-lang.org`. It pre-dates the GitHub-native flow,
  so its doc was committed by an ordinary PR and its slices were not filed as sub-issues. They shipped as
  ordinary PRs:
  - **Slice 0 (#401):** the playground deploys to Cloudflare Pages, with the app and its cross-origin
    `sandbox.` execution document as two origins (`deploy-playground.yml`, ADR 0140).
  - **Slice 1 (#404):** the Astro + Starlight shell on the apex, Shiki fed the editor's own
    `bynk.tmLanguage.json`, Pagefind search, and an internal link-check gate
    ([ADR 0141](../decisions/0141-documentation-framework.md)).
  - **Slice 2 (#406, #408, #410):** the Book ported to Starlight, with the grammar and diagnostics embeds
    reimplemented as build steps and the mdBook generators and gates rewired to `site/`.
  - **Slice 3:** the verification harness is `bynkc/tests/doc_examples.rs`, which compiles every fenced
    `bynk` block in the Book, developer docs and landing page, with `fail`, `fail=<code>`, `fragment` and
    `ignore` forms ([#1661](https://github.com/bynk-lang/bynk/issues/1661),
    [#1701](https://github.com/bynk-lang/bynk/pull/1701)).
  - **Slice 4 (#417, #418):** Bynk by Example, with project pages from `examples/` and a snippets tier,
    each runnable block carrying a build-time playground deep link.
  - **Slice 5 (#420, #424):** the developer docs (CLI, manifest, emission, tooling) re-homed under `/docs/`,
    plus generated crate API docs at `/docs/api/`.
  - **Slice 6 (#415, #499):** the real landing page and first brand pass; the placeholder `noindex` was lifted.
  - **Slice 7 (#428, #430):** inline playground embeds (`<Example runnable embed />`), used by the first tutorial.

  **The settled decisions**, for the code comments that cite them:
  - **Framework:** Astro + Starlight, unifying the Book, Bynk by Example and the developer docs (ADR 0141).
  - **Highlighting:** one grammar, `bynk.tmLanguage.json`, for the editor and the site; the playground's
    wasm tree-sitter highlighter stays the exact fallback if it proves lossy.
  - **URLs:** transient before 1.0, with a single "latest" and no legacy redirects.
  - **Repository identity:** the repository and crate metadata are unchanged; only the docs moved.
  - **Search:** Pagefind, local and static.

  **Follow-ons, named rather than left implicit** (unfiled):
  - A **grammar-agreement check** between the tmLanguage and tree-sitter (§5.1's highlighting corpus and
    node-type → scope mapping). Only `bynkc/tests/textmate_keywords.rs` shipped: every reserved keyword
    appears in the grammar, which is weaker than the mapping the doc specified.
  - A **deep-link round-trip conformance test**. `site/src/lib/examples.mjs` is a port of
    `playground/src/deeplink.ts`, and nothing yet asserts the two encodings stay in step.
  - The **manifest page's final shape**, which waits on the packaging track
    ([#843](https://github.com/bynk-lang/bynk/issues/843)); until then it documents today's `bynk.toml`.
  - Decisions the doc deferred to 1.0 or on demand: versioned docs and permalink stability, analytics,
    and a feedback affordance.

  This track's doc, `design/tracks/documentation.md`, is removed. Code comments that cited its sections now
  cite this entry. Retired 19 October 2026.

- **`end-to-end-testing.md`** — spine [#2133](https://github.com/bynk-lang/bynk/issues/2133): a
  project's whole-system scenarios as `system` cases, written in Bynk, type-checked against the
  routes they call, run in process under `bynk test`, and run unchanged against `bynk dev` or a
  deployed preview with one runner flag. It extends the testing track's "tier is a dial" pillar
  ([ADR 0153](../decisions/0153-tier-is-a-dial-on-the-case-header.md)) to the rung ADR 0207 had left
  outside the language, and takes up the follow-ons the `system`-tier ADRs named (queue at `system`,
  a `Signature` signer). The worked example was `bynk-lang/shop`'s `e2e/scenarios.sh`, about 200
  lines of Bash run against `bynk dev`. Settled 18 October 2026 (settling PR
  [#2140](https://github.com/bynk-lang/bynk/pull/2140)), with all nine questions (§3.0–§3.8) settled
  in the direction the draft leaned.

  **What shipped** (v0.353.4–v0.371.0):
  - **Slice 0, honesty fixes:** check and emit made to agree on what `system` couldn't do yet. A
    cron or queue address in a `system` case was refused instead of emitting `/* unknown */`
    ([#2131](https://github.com/bynk-lang/bynk/issues/2131), #2141), and so was a call to a
    `Signature`-secured route, which could only fail
    ([#2132](https://github.com/bynk-lang/bynk/issues/2132), #2143). Two follow-ons closed the same
    class of gap: a call to an `Oidc`-secured route, which could only get a `401`, was refused
    ([#2150](https://github.com/bynk-lang/bynk/issues/2150), #2151), and an actor-sum route's
    credential is now picked per call from the call-site principal rather than the primary member,
    which retired #2132's last refusal
    ([#2155](https://github.com/bynk-lang/bynk/issues/2155), #2160, v0.368.0,
    [ADR 0529](../decisions/0529-system-tier-sum-route-credential.md)).
  - **Slice 1, suite configuration (#2134):** `env { NAME = "value" … }` in a suite or case body,
    one map for every participant, legal at every tier
    ([#2153](https://github.com/bynk-lang/bynk/pull/2153), v0.364.0,
    [ADR 0524](../decisions/0524-suite-env-configuration.md)).
  - **Slice 2, a `Signature` signer (#2135):** the `system` driver signs every call to a
    `Signature` route as the actor declares, with reserved `Forged` and `Stale` principals for the
    failures ([#2154](https://github.com/bynk-lang/bynk/pull/2154), v0.365.0,
    [ADR 0525](../decisions/0525-system-tier-signature-signer.md)).
  - **Slice 3, `cron` and `queue` at `system` (#2136):** driven through the Worker's real
    `scheduled` and `queue` entries, yielding the handler's own result
    ([#2152](https://github.com/bynk-lang/bynk/pull/2152), v0.362.0,
    [ADR 0522](../decisions/0522-cron-and-queue-at-the-system-tier.md)).
  - **Slice 4, the harness clock (#2137):** one clock per case from the epoch, moved only by
    `advance Clock by <Duration>`, at every tier
    ([#2156](https://github.com/bynk-lang/bynk/pull/2156), v0.363.0,
    [ADR 0523](../decisions/0523-the-test-harness-owns-the-clock.md)).
  - **Slice 5, run against a real runtime (#2138),** in five PRs:
    - `bynk dev --ready-json <file>`, written once every context answers a probe
      ([#2158](https://github.com/bynk-lang/bynk/pull/2158), v0.366.0,
      [ADR 0526](../decisions/0526-bynk-dev-readiness-file.md));
    - `bynk test --against <name>` for a target under `[test.targets]`, with the remote refusals
      ([#2159](https://github.com/bynk-lang/bynk/pull/2159), v0.367.0,
      [ADR 0527](../decisions/0527-end-to-end-testing-is-the-languages.md), which supersedes ADR
      0207's "e2e is external" line, and
      [ADR 0528](../decisions/0528-test-against-a-named-target.md));
    - `bynk test --against dev`, one local `bynk dev` per distinct `env`
      ([#2161](https://github.com/bynk-lang/bynk/pull/2161), v0.369.0,
      [ADR 0530](../decisions/0530-test-against-a-local-bynk-dev.md));
    - `--settle`, retrying a failing remote `expect` by a static replay rule
      ([#2164](https://github.com/bynk-lang/bynk/pull/2164), v0.370.0,
      [ADR 0531](../decisions/0531-settle-retries-against-a-real-runtime.md));
    - `run.id`, the `bynk.test.remote_clock_dependent` warning, and the guide
      [*Testing against a running system*](../../site/src/content/docs/book/guides/testing/against-a-running-system.md)
      ([#2165](https://github.com/bynk-lang/bynk/pull/2165), v0.371.0,
      [ADR 0532](../decisions/0532-test-run-identity.md),
      [ADR 0533](../decisions/0533-remote-clock-dependent-warning.md)).

  **The settled decisions**, for the code comments that cite them:
  - **§3.0:** end-to-end testing is the language's. The non-determinism of a remote run is
    contained, not avoided: the run is opt-in (`--against`), retries are reported per case, and the
    in-process `system` tier stays the default and the gate. ADR 0431's determinism holds for every
    run without `--against` (ADR 0527).
  - **§3.1:** test configuration lives in source as `env { … }`, one map for every participant, a
    case's map layered over its suite's, `String` values only. At `system` the entries go into each
    participant's `env`; at `unit`/`integration` they are what the `Secrets` double answers. An entry
    naming an actor's secret replaces the fixed test secret for signing and verification. No
    `[test.env]` manifest table (ADR 0524).
  - **§3.2:** plain calls to a `Signature` route are signed with the actor's declared `secret`,
    `header` and `timestamp`, over exactly the bytes sent. `by Nobody` sends no signature, `by Forged`
    signs with a wrong secret, and `by Stale` signs `tolerance + 60` seconds in the past; `Stale` is
    refused where the actor declares no `timestamp` or no `tolerance` (ADR 0525). On an actor sum the
    credential follows the call-site principal (ADR 0529).
  - **§3.3:** `queue` is admitted to `system` as a serialisation edge; `cron` is legal only in a
    suite that already qualifies. The address yields the handler's own result (`Ack`/`Retry` for a
    queue, the stored `Result` for cron), a throwing handler maps as the platform would, and the
    scheduled time stays a required argument (ADR 0522).
  - **§3.4:** the harness owns the `Clock` capability, and only that, at every tier: it starts at
    the epoch and moves only by `advance Clock by`, the principled exception to
    `bynk.stub.at_system`. The runtime's own seams keep wall-clock time, and the deploy output is
    unchanged. It does not promote to a remote run: `advance Clock` is refused remotely, and
    `bynk.test.remote_clock_dependent` warns on an `expect` comparing instants that are not all
    run-derived (ADRs 0523, 0533).
  - **§3.5:** where the Workers run is a property of the run, not the case: no `as e2e` tier.
    `--against dev` or `--against <name>`; `bynk dev --ready-json` for readiness; one transport
    function in the drivers (ADRs 0526, 0528, 0530).
  - **§3.6:** no new syntax. Under `--against`, a failing `expect` is retried up to `--settle`
    (default `5s` remotely, `0` in process) by re-running the addresses since the last unsafe one,
    marked at compile time; retries are reported per case (ADR 0531).
  - **§3.7:** when a remote run is requested the checker refuses (`bynk.test.remote_unsupported_*`)
    a case that reads an agent, addresses an `on call` service, or uses `advance Clock` or
    `svc.event(…)`; against a named target, it also refuses a case whose non-secret `env` disagrees
    with the target's `vars`, or that names a secret. `--skip-unsupported` skips such cases instead,
    naming each one. `run.id` is fixed in process and fresh per remote run (ADRs 0528,
    0532).
  - **§3.8:** `--against` takes only `dev` or a name under `[test.targets]`, never a bare URL; a
    `production = true` target is refused; a named target's secrets come only from the environment;
    the runner prints the target and each Worker's URL before the first request (ADR 0528).

  **Follow-ons, named rather than left implicit:**
  - **Porting `bynk-lang/shop`'s scenarios.** The track doc's acceptance criterion (§4, §8) was that
    the shop's `e2e/scenarios.sh` and the `bynk-dev` step in its `e2e.yml` are deleted, with its
    scenarios as `system` cases run in process and with `--against dev`. At retirement the shop had
    not been ported. The maintainer ruled this downstream adoption in `bynk-lang/shop`, not track
    scope: everything it needs from the language has shipped.
  - [#2175](https://github.com/bynk-lang/bynk/issues/2175): review polish on `run.id` and the
    remote clock warning, from #2165's review.
  - Decisions the settling pass left re-openable: per-context `env` maps (§3.1), on the first
    project that needs two contexts to see different values under one name; a `[test.env]`
    project-wide default (§3.1), as a re-settle; an explicit `by Signed(secret = …, at = …)` (§3.2),
    if a test needs one specific timestamp.

  This track's doc, `design/tracks/end-to-end-testing.md`, is removed. Code comments that cite its
  sections now resolve to this entry. Retired 19 October 2026.

- **`agent-state-views.md`** — spine [#2190](https://github.com/bynk-lang/bynk/issues/2190): what an
  agent's `on call` handlers do to its state, not who they talk to. The sequence diagram drew an
  agent handler as a box of branches with none of its writes in it; the Book's state-machine guide
  drew the `Order` lifecycle by hand. The track made that view mechanical: a state model derived from
  the handlers, rendered live in the editor, with `transition` step invariants
  ([ADR 0107](../decisions/0107-agent-invariant-predicate-surface.md)) checked against it. Editor
  tooling, no language surface. Settled 19 October 2026 (settling PR
  [#2191](https://github.com/bynk-lang/bynk/pull/2191)), with all seven questions (§3.1–§3.7) settled
  in the direction the draft leaned.

  **What shipped** (v0.371.6–v0.372.2):
  - **Slice 0, state writes in the sequence diagram**
    ([#2194](https://github.com/bynk-lang/bynk/issues/2194), #2200, v0.371.6,
    [ADR 0534](../decisions/0534-sequence-diagram-state-writes-are-notes.md)): each `:=` and mutating
    store operation in an agent handler is a note on the entry lifeline, in branch order, linked to
    the write. The store-op registry gained a `mutates` flag, now the single source for this
    recogniser and the emitter's commit detection.
  - **Slice 1, the agent state model**
    ([#2195](https://github.com/bynk-lang/bynk/issues/2195), #2202, v0.371.7,
    [ADR 0535](../decisions/0535-agent-state-model-data-source.md)): `bynk_ide::agent_state`, a pure
    function of an `AgentDecl` and the type table, walks each handler's paths to edges
    (`from` set × handler × guards → target, outcome) per state field, with reachability from the
    initialiser and a 256-path budget.
  - **Slice 2, the state view**
    ([#2196](https://github.com/bynk-lang/bynk/issues/2196), #2206, v0.371.8,
    [ADR 0536](../decisions/0536-agent-state-view.md)): the `bynk/agentStateModel` request, a
    `Show State` lens on each agent, and an agent-scoped live panel with a Mermaid state diagram and
    the handler × state table, both linking to source, highlighting the handler under the cursor.
  - **Slice 3, the `transition` overlay**
    ([#2197](https://github.com/bynk-lang/bynk/issues/2197), #2208, v0.372.1,
    [ADR 0539](../decisions/0539-transition-overlay-is-a-view-annotation.md)): edges a `transition`
    refuses from a reachable state are flagged, known or possible per start state, in handlers that
    commit; a `transition` outside the evaluated fragment is listed as not evaluated.
  - **Slice 4, the per-handler effect summary**
    ([#2198](https://github.com/bynk-lang/bynk/issues/2198), #2212, v0.372.2,
    [ADR 0540](../decisions/0540-agent-effect-summary.md)): each handler's writes, reads, agent calls
    and outcomes per merged path, in place of the empty state for an agent with no state field and
    collapsed under the machine otherwise.

  **The settled decisions**, for the code comments that cite them:
  - **§3.1:** a state field is a `store` `Cell` of a user enum or sum type, each constructor a state
    with payloads abstracted; `Option`, `Result`, records and scalars are not. One diagram per state
    field, chosen with a selector. An agent with none gets the effect summary.
  - **§3.2:** the view is agent-scoped, in its own live panel (ADR 0504), opened by a `Show State`
    lens on the agent or the editor title bar. It retargets when the enclosing agent changes and only
    moves the highlight between handlers. It does not share the sequence diagram's panel.
  - **§3.3:** the model is a re-parse of the committed snapshots, not retained checker callees, so
    `ProjectAnalysis` is unchanged (the analogue of ADR 0301). Writes are recognised syntactically,
    respecting shadowing. Paths are enumerated over the sequence diagram's statement-level scope
    (ADR 0259), merged at joins when they produce the same edge, and bounded by a path budget; a
    computed write (`f.update(…)`, `f := g(x)`) goes to `?`, which counts as reaching every state.
    Reads after a write on the same path see the written value.
  - **§3.4:** both a diagram and a table, with the table the exact record: total over handler ×
    state, each cell listing every path with its guard and outcome. The diagram draws state changes
    and `[*] →` the initialiser; unchanged outcomes are self-loops behind a toggle. Click-to-code maps
    the rendered SVG back to the model, because Mermaid's `click` in `stateDiagram-v2` takes a URL
    only.
  - **§3.5:** a statically violable `transition` is a view annotation, not a diagnostic. The overlay
    evaluates a closed fragment (`old.f`/`new.f` `is`/`==` a variant, under `!`, `&&`, `||`,
    `implies`); anything else is not evaluated, never guessed. Unchanged paths count as `S → S` only
    in a handler that commits, and only reachable starts are flagged. A flagged edge is never hidden.
  - **§3.6:** state writes are notes on the entry lifeline, not a lifeline: an agent's store is its
    own storage, not a runtime boundary (ADR 0258 unchanged). Agent handlers only.
  - **§3.7:** the edge record is the natural denotation of a future declared transition table, so
    the extractor stays a dependency-free function of `AgentDecl` and the type table that a checker
    rule could reuse from `bynk-check`. Nothing is built or promised about table syntax.

  **Follow-ons:** a checker diagnostic for a statically violable `transition` (§3.5 keeps it a
  separate decision), and the declared transition table language increment the agents reference
  defers (§3.7), which would move the extractor below `bynk-ide`.

  This track's doc, `design/tracks/agent-state-views.md`, is removed. Code comments that cited its
  sections now cite this entry. Retired 20 October 2026.

- **`transition-diagnostics.md`** — spine [#2215](https://github.com/bynk-lang/bynk/issues/2215): the
  agent-state-views track's §3.5 follow-on. A `transition` step invariant
  ([ADR 0107](../decisions/0107-agent-invariant-predicate-surface.md)) is checked only at commit; the
  state view's overlay ([ADR 0539](../decisions/0539-transition-overlay-is-a-view-annotation.md))
  flagged a move a handler can make that one refuses, but only for someone who opened the view. This
  track brought the finding to `bynkc check`, and through it to every editor and CI run. Settled 20
  October 2026 (settling PR [#2218](https://github.com/bynk-lang/bynk/pull/2218)), with all nine
  questions (§3.1–§3.9) settled in the direction the draft leaned. Drafting found that the repository's
  corpus held one state-field violation in 242 agents, and that the shipped overlay ignored the genesis
  commit, which runs no `transition`.

  **What shipped** (v0.375.1–v0.377.0):
  - **Slice 0, genesis-aware reachability**
    ([#2219](https://github.com/bynk-lang/bynk/issues/2219), #2225, v0.375.1,
    [ADR 0546](../decisions/0546-transition-overlay-genesis-commit.md)): the state model records the
    states an agent can be in after a commit, and the overlay checks only moves from those, so a
    one-way move out of the initial state is no longer flagged.
  - **Slice 1, the model in `bynk-check`**
    ([#2220](https://github.com/bynk-lang/bynk/issues/2220), #2228, v0.375.3,
    [ADR 0547](../decisions/0547-agent-state-model-in-bynk-check.md)): `agent_state`,
    `store_write` and the shared AST text helpers moved below `bynk-ide`, which re-exports them. A
    `bynk-lower` test pins the model's commit condition to `body_writes_state`; it found that a
    `let`, match-arm or lambda binding named like a store field was taken for the field, which was
    fixed. A `bynkc` test pins the overlay's findings across the corpus.
  - **Slice 2, the warning**
    ([#2221](https://github.com/bynk-lang/bynk/issues/2221), #2231, v0.377.0,
    [ADR 0551](../decisions/0551-transition-may-violate-warning.md)): `bynk.transition.may_violate`,
    emitted after `check_transitions`. Run over `bynk-lang/shop` it raised three warnings, each a
    real refused move at the agent boundary that shop's own flow never reaches (recorded on #2221).

  **The settled decisions**, for the code comments that cite them:
  - **§3.1:** the model moves into `bynk-check`, taking a `bynk-fmt` dependency for its guard
    labels, and keeps its syntactic recogniser so the view and the checker agree. The commit
    condition is pinned to the emitter's by a test in `bynk-lower`, not shared.
  - **§3.2:** known violations only: a known target, or a refused unchanged path in a handler that
    commits. A computed write that only may land badly stays amber in the view; a truncated handler
    fires nothing.
  - **§3.3:** a path with guards the model can't evaluate still warns, and the message names them.
  - **§3.4:** one code, `bynk.transition.may_violate`, always a warning, never an error, with no
    quick fix.
  - **§3.5:** the warning sits on the write, or an unchanged path's tail; its labels give the
    `transition` and one handler that leaves the agent in the start state. A warning that depends
    on another handler is accepted.
  - **§3.6:** a warning is resolved in code, by a guard on the state field the model understands.
    There is no suppression surface.
  - **§3.7:** a `transition` outside the evaluated fragment is silent in the checker.
  - **§3.8:** the repository's corpus can't measure a false-positive rate, so the scope is
    conservative, the probe is pinned as a test, and one downstream run was recorded before the
    warning merged.
  - **§3.9:** a move can fault only from a state the agent can be in after a commit: every
    reachable state but the initial one, and the initial one only when a committing path leaves the
    agent there.

  **Follow-ons:** warning on `Possible` violations, widening the evaluated fragment, or a per-site
  `allow` would each be their own proposal; none is promised.

  This track's doc, `design/tracks/transition-diagnostics.md`, is removed. Code comments that cited
  its sections now cite this entry. Retired 20 October 2026.

- **`state-migrations.md`** — spine [#2188](https://github.com/bynk-lang/bynk/issues/2188): Gate 3 of
  [`../bynk-1.0-definition.md`](../bynk-1.0-definition.md), the last unmet 1.0 gate.
  - **The problem.** A deployed agent's `store` fields hold user data, so the first change to their
    shape needed a path that neither loses that data silently nor bricks live instances.
  - **What it built.** It built what [ADR 0124](../decisions/0124-rehydration-validation-and-migration.md)
    D5 deferred, and the class rename and deletion that [ADR 0443](../decisions/0443-agents-declared-as-durable-object-exports.md)
    Decision 3 left to [#539](https://github.com/bynk-lang/bynk/issues/539).
  - **Settling.** It settled 21 October 2026 (settling PR [#2189](https://github.com/bynk-lang/bynk/pull/2189)),
    with all seven questions (§3.1–§3.7) settled. §3.3 was re-settled for S2 in
    [#2227](https://github.com/bynk-lang/bynk/pull/2227) (a named old type and a `:=` body).
  - **What the live checks changed.** They found the Cloudflare objects listing's lag, which added
    slice S4b.

  **What shipped** (v0.372.0–v0.381.0, then S4b):
  - **S0, agent state shapes in the lock**
    ([#2204](https://github.com/bynk-lang/bynk/issues/2204), #2205, v0.372.0,
    [ADR 0537](../decisions/0537-agent-state-shapes-in-the-schema-lock.md)).
    - `bynk.schema.lock` v2 records each agent class's stored shape per version under `[agents]`,
      with a `floor`.
    - A build refuses a change deployed data can't be read through
      (`bynk.agent.non_additive_state_change`, which names a likely rename) and a recorded class that
      disappears (`class_removed`). A refinement-only change warns (`refinement_changed`).
  - **S1, the `__v` marker**
    ([#2211](https://github.com/bynk-lang/bynk/issues/2211), #2213, v0.375.0,
    [ADR 0538](../decisions/0538-stored-state-version-marker-and-frozen-encoding.md) and
    [ADR 0545](../decisions/0545-stored-state-schema-version-at-runtime.md)).
    - Every stored record carries its schema version.
    - A newer record faults `NewerSchema` on load (so a rollback is loud), and an unreadable one
      `NoMigrationPath`. Neither is decoded or written back.
    - A stored key the definition no longer declares is logged once by name and kept.
  - **S2, `migrate from N` steps**
    ([#2224](https://github.com/bynk-lang/bynk/issues/2224), #2243, v0.378.0,
    [ADR 0552](../decisions/0552-agent-migrate-steps.md)).
    - **The surface.** `migrate from N (old: T) { f := e; let x = e; drop f }` declares a step: pure,
      key-free, checked against the lock's recorded shape, and required to cover every change since
      `N`.
    - **Range.** A step also covers older versions whose path to `N` was additive. It takes
      precedence over the zero-merge.
    - **Faults.** A throw faults `MigrationFailed`.
    - **The fixture.** The `owner → ownerName` fixture turned positive, and a workerd smoke migrates
      real stored state.
  - **S3, class rename and removal**
    ([#2248](https://github.com/bynk-lang/bynk/issues/2248), #2253, v0.380.0,
    [ADR 0557](../decisions/0557-agent-class-rename-and-removal.md)).
    - **Rename.** `agent New replaces Old` emits a `renamed` `exports` tombstone and moves the lock
      entry.
    - **Removal.** `removed agent Old` emits a `deleted` one. `bynk deploy` refuses a deletion until it
      is confirmed by name (`--confirm-delete <context>.<Class>`; `--yes` never deletes), and the
      ledger records it once pushed.
  - **S4, `bynk migrate`**
    ([#2259](https://github.com/bynk-lang/bynk/issues/2259), #2263, v0.381.0,
    [ADR 0558](../decisions/0558-agent-migration-sweep-and-floor.md)).
    - **`status`** shows each class's version, floor, steps and the versions they cover.
    - **`sweep`** lists stored instances through Cloudflare's API and wakes each through a signed
      `/_bynk/migrate/<Class>` route, under a key minted per run and deleted afterwards. It raises a
      class's floor after one complete run over every recorded environment. A step below the floor
      warns `migrate_below_floor`.
  - **S4b, the settling margin**
    ([#2276](https://github.com/bynk-lang/bynk/issues/2276), #2279).
    - **The guard.** A floor rises only when every swept Worker's last code deployment is at least 30
      minutes older than the listing, read from the deployments API and skipping secret changes. A
      pushed rename now reads as applied in later plans.

  **Live checks** (recorded on #2188, run on a Free-plan scratch account, 21 October 2026):
  - **Renames.** A rename moves stored data, and the namespace keeps its id.
  - **Deletions.** A deletion is refused until confirmed. Later deploys print `stale_tombstone`.
  - **Unknown classes.** A rename tombstone for a class the Worker never had is only a notice.
  - **The listing.** It covers SQLite-backed objects, but shows a new one only 5–11 minutes after
    its first write.
  - **The sweep.** It migrates and raises the floor end to end, and its key is gone afterwards. A
    sweep straight after a deploy saw no instances and S4b's guard held the floor. Thirty minutes
    later it migrated the instance and raised it.

  **The settled decisions**, for the code comments that cite them:
  - **§3.1:** the lock records a deep, structural snapshot of each class's stored fields per version
    (kind, type with refinements stripped, refinement kept separately), keyed
    `<unit>.<Agent>`. The lock moved from v1 to v2, and a v1 lock reads as v2 with no agents.
  - **§3.2:** the version lives inside the stored record as a reserved `__v` field, stamped on
    every commit. An absent marker is version 1. The stored encoding is frozen: a 1.x release may
    change it only by shipping the compiler-generated re-encoding step (§3.7).
  - **§3.3:** one construct, `migrate from N`, inside the agent:
    - one hop from `N` to the current shape;
    - additive predecessors covered;
    - a step beats the zero-merge.

    The `floor` is the oldest version an instance may hold, and only a complete sweep raises it.
  - **§3.4:** a non-additive change is an error naming the likely rename, never an inferred one, and
    an unknown stored key is kept, never deleted.
  - **§3.5:** class rename and deletion are source declarations emitting ADR 0443 tombstones.
    Deletion is confirmed by name at deploy.
  - **§3.6:** migration is lazy. `bynk migrate status` is offline. `sweep` enumerates through the
    API and wakes through a toolchain-authenticated route that only loads and commits.
  - **§3.7:** the migration surface is Foundations.

  **Follow-ons:**
  - a local sweep for `bynk dev`. Miniflare's local explorer implements the objects listing, but
    local storage starts empty, so nothing needs one yet;
  - `bynk migrate status` at a workspace root;
  - a step reading a `Set`, `Log` or `Cache` field.

  None is promised.

  This track's doc, `design/tracks/state-migrations.md`, is removed. Code comments that cited its
  sections now cite this entry. Retired 22 October 2026.

- **`test-explorer-depth.md`** — spine [#2257](https://github.com/bynk-lang/bynk/issues/2257): the
  VS Code Test Explorer using the testing vocabulary the language already has, in
  [`../bynk-tooling-roadmap.md`](../bynk-tooling-roadmap.md) §5.2.
  - **The problem.** Testing is part of the language: three tiers, seeded `property` tests, history
    properties over generated call histories (ADR 0155), `stub` doubles, a harness-owned clock and
    `system` cases that run against a named deployment. The Test Explorer used almost none of it. It
    listed suites and cases, ran the whole project or one case, and reported pass or fail with a source
    link, so a failed property was one message string and a violated `invariant` was a bare
    `Error: InvariantViolation: Wallet.nonneg`.
  - **What it built.** It added no language surface. It extended the `bynk test` driver and the
    generated test runtime where the editor needed data the document did not carry, and the extension
    where it did not.
  - **Settling.** It settled 21 October 2026 (settling PR
    [#2258](https://github.com/bynk-lang/bynk/pull/2258), corrected in
    [#2264](https://github.com/bynk-lang/bynk/pull/2264) and
    [#2268](https://github.com/bynk-lang/bynk/pull/2268)), with all eight questions (§3.1–§3.8) carried as
    recommendations and the slices built on them. Slice G was added after settling, in
    [#2275](https://github.com/bynk-lang/bynk/pull/2275), because three slices waited on a repeatable
    `--case` and no slice owned that driver change.
  - **What the build found.** Three findings along the way changed the plan. The runner already
    streamed a suite at a time and only the driver blocked, so stage 1 of the stream needed no emitter
    change. Per-case coverage disagreed with the whole-run report because of a source-map bug
    ([#2270](https://github.com/bynk-lang/bynk/issues/2270), fixed in
    [#2278](https://github.com/bynk-lang/bynk/pull/2278)). And the Slice F spike found that a violation
    inside a driven history is not an unshrunk failure but data on the step (`accepted: false`,
    ADR 0155 D4), which changed what that slice built.

  **What shipped** (v0.383.1–v0.397.4):
  - **Slice A, close the controller's gaps** ([#2260](https://github.com/bynk-lang/bynk/issues/2260),
    [#2283](https://github.com/bynk-lang/bynk/pull/2283), v0.383.1). The run honours the selection,
    reports a skipped case as skipped, links a suite whose cases share a file to it, and **Bynk: Run
    Tests in This File** runs a file's tests. Its follow-up
    ([#2317](https://github.com/bynk-lang/bynk/pull/2317), v0.387.1,
    [ADR 0581](../decisions/0581-test-explorer-selection-as-a-set.md)) runs and debugs a multi-item
    selection as one process, once Slice G allowed it.
  - **Slice B, tiers and run targets** ([#2261](https://github.com/bynk-lang/bynk/issues/2261),
    [#2288](https://github.com/bynk-lang/bynk/pull/2288), v0.383.3,
    [ADR 0567](../decisions/0567-test-json-optional-trailing-case-fields.md)). The test JSON gains an
    optional per-case `tier` that the driver takes from the compile, tests carry a tier tag, and the
    **Run against…** profile runs the `system` suites against `dev` or a named `[test.targets]` entry,
    passing only the name so the driver's refusal of a production target stays the one gate. The ADR
    fixes how optional trailing `Case` fields are appended.
  - **Slice C, reproducible property failures** ([#2266](https://github.com/bynk-lang/bynk/issues/2266),
    [#2294](https://github.com/bynk-lang/bynk/pull/2294), v0.385.1,
    [ADR 0572](../decisions/0572-test-json-generative-case-fields.md)). A failed `property` or history
    reports its `kind`, `seed` and `counterexample` as data. The extension offers **Re-run with This
    Seed** and **Pin This Seed**, which is editor-local and marked stale once its suite's generative
    cases change.
  - **Slice G, a repeatable `--case` and a `--suite`**
    ([#2273](https://github.com/bynk-lang/bynk/issues/2273),
    [#2304](https://github.com/bynk-lang/bynk/pull/2304), v0.386.1,
    [ADR 0576](../decisions/0576-test-case-suite-filter.md)). One process runs a chosen set, and a value
    that selects nothing fails the run instead of passing vacuously.
  - **Slice D, streaming results and durations**
    ([#2267](https://github.com/bynk-lang/bynk/issues/2267)). Stage 1
    ([#2315](https://github.com/bynk-lang/bynk/pull/2315), v0.386.3,
    [ADR 0578](../decisions/0578-test-ndjson-result-stream.md)) made `--format ndjson` a supported,
    pinned stream at suite granularity, with a driver-emitted `error` event. Stage 2
    ([#2319](https://github.com/bynk-lang/bynk/pull/2319), v0.388.1,
    [ADR 0583](../decisions/0583-test-stream-per-case-events-and-durations.md)) reports each case as it
    finishes, with its `durationMs`.
  - **Slice E, continuous runs and single-case coverage**
    ([#2269](https://github.com/bynk-lang/bynk/issues/2269),
    [#2328](https://github.com/bynk-lang/bynk/pull/2328), v0.389.1, no ADR since no contract changed). A
    **Watch** toggle on the Run profile reruns the watched tests after a quiet period when a `.bynk`
    file or `bynk.toml` changes, cancelling a run in flight; **Run with Coverage** on one case measures
    that case alone and says so. Turning Watch on does not itself run anything.
  - **Slice F, explain failures** ([#2272](https://github.com/bynk-lang/bynk/issues/2272)), a spike
    first ([#2333](https://github.com/bynk-lang/bynk/pull/2333), fixtures that pin the five findings),
    then:
    - A violation is a shrinkable failure and a failing `expect` reports its own `path:line:col`
      ([#2337](https://github.com/bynk-lang/bynk/pull/2337), v0.393.1).
    - A failed case carries `violation: { kind, agent, name, location }`, so an `invariant` and a
      `transition` of one name are told apart and the declaration opens
      ([#2348](https://github.com/bynk-lang/bynk/pull/2348), v0.394.2). The `violation` field and the
      shrink carry no ADR of their own; the CLI reference documents them and ADR 0594 extends them.
    - A system suite's refusal is pinned as not attributed, because the agent runs behind the service
      boundary and the case sees only `CalleeFaulted` or a non-`Ok` response
      ([#2346](https://github.com/bynk-lang/bynk/pull/2346), tests and docs, no release of its own).
    - A failed history reports `refusals`, the declaration that refused each step of its shrunk
      sequence ([#2357](https://github.com/bynk-lang/bynk/pull/2357), v0.395.2,
      [ADR 0594](../decisions/0594-test-json-refusals-field.md)). The step record is unchanged: the
      refusal is a non-enumerable property the runner reads.
    - The Testing view adds a line per violation and per refused step, each opening its declaration
      ([#2358](https://github.com/bynk-lang/bynk/pull/2358), v0.397.2), and a second line per refused
      step that opens the handler it called, placed from the agent file's document symbols
      ([#2359](https://github.com/bynk-lang/bynk/issues/2359),
      [#2362](https://github.com/bynk-lang/bynk/pull/2362), v0.397.4, with a test of the lookup in
      [#2370](https://github.com/bynk-lang/bynk/pull/2370)).

  **Settled decisions** (the sections code comments cited):
  - **§3.1, the tree's hierarchy.** Suite stays the parent. A suite item has a `uri` when all its cases
    share one file and none otherwise, which is correct whether or not a suite can span files, and a
    file-level run is a command that builds a request from the cases in that file.
  - **§3.2, the result stream.** `--format ndjson` is a supported, pinned stream, delivered in two stages
    (suite granularity, then per case with `durationMs`). `suite-begin.tests` counts the cases that pass
    the filter before the suite runs. Per-case output was dropped from the track.
  - **§3.3, structured data for a failed property.** Additive optional `Case` fields appended last:
    `kind`, `seed` and the runner's rendered `counterexample`, absent for every other case.
  - **§3.4, where a pinned seed lives.** Editor-local, in workspace state, never in `bynk.toml` or source,
    shown beside the test and cleared by one command. Stale-pin detection was chosen over a name-stable
    seed derivation, which would have stopped every existing `reproduce:` line reproducing.
  - **§3.5, per-test coverage.** A single case only. Anything wider runs the whole project with coverage
    and says so, and coverage is not merged across processes.
  - **§3.6, explaining failures.** A spike first, then the steps it supported; the fields are
    `violation` and `refusals`.
  - **§3.7, continuous runs.** A whole-project rerun on a source change, cancelling a run in flight.
    Affected-only reruns were deferred.
  - **§3.8, a multi-item selection.** An interim of one process per case, then a repeatable `--case`
    and a `--suite` (combining as "or" within a flag and "and" across the two), with the extension
    running the selection as one process.

  **Named follow-ons:**
  - Coverage of several cases or a file, and merging coverage across processes. §3.5 held these back
    while [#2270](https://github.com/bynk-lang/bynk/issues/2270) stood; it has since been fixed, and
    whether per-case reports now agree with the whole-run report has not been measured again.
  - Affected-only reruns and a persistent line-to-tests index, which need a language-server request.
  - Per-case output in the Testing view, which is a language and runtime decision.
  - The rejected state and the call that provoked a refusal, which exist only inside `commitState`
    and need their own proposal.
  - A refusal in a `system` suite or a remote run, which does not reach the case today.

  This track's doc, `design/tracks/test-explorer-depth.md`, is removed. Code comments that cited its
  sections now cite this entry. Retired 24 October 2026.

- **`patterns.md`** — spine [#2616](https://github.com/bynk-lang/bynk/issues/2616): destructuring
  and richer patterns, the next slice ADR 0169 F named ("field patterns on a record type … the natural
  next slice").
  - **The problem.** Bynk's patterns were a wildcard, a literal, a binding, a variant with nested
    payload patterns (ADR 0169), an or-pattern (ADR 0252) and the match-arm-only refined pattern
    (ADR 0253). A record was read only through `.field`, a list only through `first()`, `get(i)` and
    `length()`, and an integer range only through a guard or `_ where InRange(lo, hi)`, which binds
    nothing. Coverage was conservative for any multi-field pattern, so matches that covered every case
    still needed `_`, and their witnesses (`Pair(…)`) could not be written as arms.
  - **What it built.** Record patterns, open with a required `..`, in `match`, `is`, `let` and lambda
    parameters; list patterns with a rest binding; integer range patterns sharing one production with
    events' `via schema(...)`; and one usefulness engine that decides exhaustiveness and reachability
    for all of them.
  - **Settling.** It settled 1 November 2026 (settling PR
    [#2637](https://github.com/bynk-lang/bynk/pull/2637)), with all eight questions (§5 Q1–Q8) closed
    and the maintainer's confirmation of the adopted answers. Slice 7 (tuple patterns) was dropped at
    settling because the concurrent-effects track (#2615) adopted a binding block, not tuples. Slice 6
    was conditional ("only if usage asks for it") and was built at the maintainer's request.
  - **What the build found.** Every slice ran its parse-position spike first and none hit its stop
    condition. Slice 3 ran the old and new coverage engines side by side over the whole corpus before
    deleting the old one: all 14,034 reachability checks agreed and no program newly failed
    `unreachable_arm`, so the stop point for a source-breaking tightening was not needed. Its review
    found that the step budget did not count the witnesses built, so a wide match could produce
    millions; the engine now charges for them. Slice 4 confirmed that no `List` value is mutated in
    place at runtime, so `[..rest]` binds the scrutinee itself without a copy.

  **What shipped** (v0.455.0–v0.474.0):
  - **Slice 1, record patterns in `match` and `is`** ([#2641](https://github.com/bynk-lang/bynk/issues/2641),
    [#2644](https://github.com/bynk-lang/bynk/pull/2644), v0.455.0,
    [ADR 0669](../decisions/0669-open-record-patterns-with-required-rest.md),
    [ADR 0670](../decisions/0670-record-pattern-parenthesised-after-is.md)). `TypeName { f, f: pat, .. }`
    with the type name and the trailing `..` required, parenthesised after `is`, with the
    opaque-inspection rule applied at the pattern and the conservative coverage rule of ADR 0169 D.
  - **Slice 2, record destructuring in `let`** ([#2654](https://github.com/bynk-lang/bynk/issues/2654),
    [#2659](https://github.com/bynk-lang/bynk/pull/2659), v0.460.0,
    [ADR 0675](../decisions/0675-record-destructuring-in-let.md)). `let T { … } = e` (or `<-`) with no
    `else` when the pattern is irrefutable, desugared as a one-arm `match` (ADR 0484), plus a
    "remove the `else`" fix for an irrefutable `let … else`.
  - **Slice 3, precise exhaustiveness and reachability** ([#2665](https://github.com/bynk-lang/bynk/issues/2665),
    [#2674](https://github.com/bynk-lang/bynk/pull/2674), v0.464.0,
    [ADR 0680](../decisions/0680-usefulness-based-exhaustiveness.md), superseding ADR 0169 D). A
    Maranget usefulness engine (`bynk-check/src/checker/usefulness.rs`) with concrete, pasteable
    witnesses, a witness cap and a step budget with a sound fallback.
  - **Slice 4, list patterns** ([#2680](https://github.com/bynk-lang/bynk/issues/2680),
    [#2687](https://github.com/bynk-lang/bynk/pull/2687), v0.468.0,
    [ADR 0685](../decisions/0685-list-patterns.md)). `[]`, `[p, …]`, `[p, …, ..]` and `[p, …, ..rest]`,
    with length-based coverage and the `slice` cost of `..rest` stated in the spec.
  - **Slice 5, integer range patterns** ([#2699](https://github.com/bynk-lang/bynk/issues/2699),
    [#2708](https://github.com/bynk-lang/bynk/pull/2708), v0.471.0,
    [ADR 0689](../decisions/0689-range-patterns.md)). Inclusive `lo..hi`, `lo..` and `..hi` over `Int`,
    with interval coverage, built jointly with events slice 4b
    ([#990](https://github.com/bynk-lang/bynk/issues/990)) so `via schema(...)` ranges and `_` use the
    same production. The earlier, separate #990 implementation
    ([#1601](https://github.com/bynk-lang/bynk/pull/1601)) was closed as superseded.
  - **Slice 6, record patterns as lambda parameters** ([#2712](https://github.com/bynk-lang/bynk/issues/2712),
    [#2714](https://github.com/bynk-lang/bynk/pull/2714), v0.474.0,
    [ADR 0692](../decisions/0692-record-patterns-as-lambda-parameters.md)). An irrefutable record
    pattern in place of a lambda parameter's name, desugared to a hidden parameter and slice 2's
    plain `let`.
  - **Slice 7, tuple patterns.** Dropped at settling; the language has no tuples to match.

  **Settled decisions** (the questions code comments and the spec cite):
  - **Q1, open or closed record patterns.** Always open, with `..` required, so adding a field to a
    record never breaks a pattern (ADR 0669).
  - **Q2, syntax.** The type name is required. After `is`, and nowhere else, a record pattern is
    parenthesised, because there the `{` would also open the `if` block (ADR 0670).
  - **Q3, visibility.** A pattern may read only what `.field` may, through
    `bynk.context.opaque_inspection`. A type the consumer cannot name has no record pattern.
  - **Q4, exhaustiveness.** Conservative in slice 1, then one usefulness algorithm for every pattern
    form (ADR 0680).
  - **Q5, destructuring outside `match`.** `let` and lambda parameters; function signatures stay
    plain names.
  - **Q6, list patterns.** Exact and at-least lengths, the rest last and at most once, `..rest` a
    stated O(n) copy and `..` without a name free (ADR 0685).
  - **Q7, range patterns and the `..` rule.** Inclusive `Int` ranges shared with `via schema(...)`.
    After `..`, a name or nothing is a rest marker and a literal is a range bound (ADR 0689).
  - **Q8, tuple patterns.** Dropped.

  **Named follow-ons:**
  - Suffix list patterns (`[.., last]`), left out of slice 4.
  - Range patterns directly after `is` (`age is 13..17`), rejected in slice 5 like literals, and
    `Float`, `String`, `Duration` or `Instant` ranges.
  - Bindings deeper than one level after `is`, noted in slice 1's review.
  - As-patterns (`n @ 0..9`), a §10 non-goal for this track.
  - The tree-sitter grammar's narrower lambda-parameter pattern and the comma it needs before a
    `[`-led arm ([#2700](https://github.com/bynk-lang/bynk/issues/2700)), and `is`-bound names
    missing from the editor's locals ([#2701](https://github.com/bynk-lang/bynk/issues/2701)).
  - Two pre-existing bugs the slices found: bare `via schema(...)` subscribers emit TypeScript that
    does not import `EventEnvelope` ([#2720](https://github.com/bynk-lang/bynk/issues/2720)), and a
    parenthesised match-arm guard is parsed as a lambda
    ([#2721](https://github.com/bynk-lang/bynk/issues/2721)).

  This track's doc, `design/tracks/patterns.md`, is removed. Code comments that cited its questions
  now cite this entry. Retired 1 November 2026.

- **`idempotency-capability.md`** — spine [#921](https://github.com/bynk-lang/bynk/issues/921):
  the `Idempotency` capability, mechanical dedup for at-least-once delivery (design notes §4, §12).
  It scoped the `Idempotency` item of [#554](https://github.com/bynk-lang/bynk/issues/554) out of that
  review finding.
  - **The problem.** At-least-once producers (queues, cron, `~>`, and later events) had shipped, but the
    dedup mechanism the consistency model rests on had not. `Idempotency` did not exist, and §12's
    worked example did not parse against the shipped grammar in three places: labelled arguments, the
    `24h` duration literal, and a `?` that could not short-circuit to another invocation's outcome.
  - **Settling.** The settling PR (#922) was merged without review. A genuine re-settling pass (#924,
    #927) then closed §3.1, §3.2 and §3.4 and deferred §3.3.
  - **What the build found.** The settled single-op closure shape does not compile: a closure cannot
    cross the capability boundary (`bynk.types.function_at_boundary`). The capability shipped as two
    ops instead. Slice 0 also shipped without the call-site key scoping §3.4 had settled, and a
    follow-up closed that gap.

  **What shipped** (v0.236.0–v0.237.0):
  - **Generic capability methods** ([#926](https://github.com/bynk-lang/bynk/issues/926),
    [ADR 0281](../decisions/0281-generic-capability-methods.md)), the prerequisite cut out of §3.1.
  - **Slice 0, `dedup`/`remember` and the in-memory provider** ([#929](https://github.com/bynk-lang/bynk/issues/929),
    v0.236.0, [ADR 0282](../decisions/0282-idempotency-capability-slice0.md)).
    `dedup[T](key: String) -> Effect[Option[T]]` and
    `remember[T](key: String, value: T, expiresAfter: Duration) -> Effect[()]`, with the type argument
    always explicit. Proven by a real `tsc --strict` pass over
    `bynkc/tests/fixtures/positive/924_idempotency_dedup_basic`.
  - **Call-site key scoping** ([#934](https://github.com/bynk-lang/bynk/issues/934), v0.237.0,
    [ADR 0283](../decisions/0283-idempotency-key-scoping.md)). This is a correctness fix to slice 0,
    not a slice of its own. Pinned by `934_idempotency_key_scoping`.
  - **Slice 1, event-subscriber sugar.** Settled as a documented convention, with no syntax
    ([ADR 0294](../decisions/0294-events-idempotency-idiom-is-documented-convention.md)). Nothing was
    built.

  **Settled decisions** (the sections code comments and the Book cite):
  - **§3.1, the short-circuit.** No new control-flow construct. The caller `match`es the
    `Effect[Option[T]]` that `dedup` returns, and on `None` it computes the outcome and calls
    `remember`. Where the call goes relative to the handler's other effects is convention, not
    enforced, the same trade-off §13 accepts for `Sagas.compensate`.
  - **§3.2, one provider, scope narrowed.** There is a single ambient in-memory provider, identical on
    every platform, so ADR 0016 (no selectable providers) is not implicated. §12's durable half is
    deferred, not dropped. The direction it points to is a capability with a portable default that a
    specific platform adapter (`bynk.cloudflare`) may override at the composition root. That is a
    different axis from the cross-platform portability ADR 0016 rejected, and it would leave the
    `given Idempotency` call site unchanged. No track was filed: there is no concrete durable-storage
    design to hang one on yet.
  - **§3.3, joining the agent's atomic commit.** Deferred with the durable provider. A durable provider
    would need capability state that commits or aborts with an agent it does not own, and services
    have no `store` to join at all.
  - **§3.4, keys and eviction.** Keys are `String`s, usually `Json.encode(...)` at the call site, and
    calls are positional. Eviction is lazy, matching `Cache` (decision 0113). Every key is prefixed
    with the calling handler's qualified name (`<unit>.<service or agent>.<handler>`), so two
    unrelated call sites can never collide. Two callers of the *same* handler can still collide on a
    key they choose, and keeping those apart is the caller's documented responsibility.

  **Named follow-ons:**
  - The durable, platform-native provider and the default-plus-platform-override model (§3.2), with
    §3.3's transactional question. These are unfiled.
  - Enforcing where the `dedup` call is placed, for example with a lint (§3.1).

  This track's doc, `design/tracks/idempotency-capability.md`, is removed. Code comments that cited
  its sections now cite this entry or its ADRs. Retired 2 November 2026.

- **`events.md`** — spine [#936](https://github.com/bynk-lang/bynk/issues/936): in-system pub-sub
  for cross-context decoupling (design notes §7, and the §12 event-subscriber idiom).
  - **The problem.** Contexts could call each other but not publish facts to an open set of
    subscribers. §7 was a large, opinionated spec, so settling was mostly triage. The two
    substrate-level unknowns, the fan-out substrate and per-publisher ordering on Cloudflare, were
    the genuinely open questions.
  - **What it built.** `event` declarations, `given Events` emission, and `from Events(E)` subscriber
    services. Subscriptions filter by payload pattern and by `via schema(...)` version. Every delivery
    carries an envelope, and additive versioning rests on a cross-build schema registry.
  - **What the build found.** The pattern filter is an Events-local node, not the shared
    refined-pattern machinery §3.3 claimed. Delivery is filtered, but the handler's parameter is not
    statically narrowed. `publisherId` is the emitting *context*, because a keyless service handler
    can emit too. Per-publisher FIFO is narrower than §7 asserted. Two defects were found and fixed
    along the way: on Workers, an event's payload and envelope were never validated on receipt
    ([#973](https://github.com/bynk-lang/bynk/issues/973)), and a consumed type nested in a generic
    was emitted unqualified in a subscriber's codec
    ([#977](https://github.com/bynk-lang/bynk/issues/977)).

  **What shipped** (v0.238.0–v0.244.0, then v0.471.0):
  - **Foundational ADRs, before slice 0:**
    [ADR 0284](../decisions/0284-events-fanout-substrate.md) (the substrate),
    [ADR 0285](../decisions/0285-events-protocol-set-extension.md) (the sixth protocol),
    [ADR 0286](../decisions/0286-events-pattern-dispatch-deliver-and-filter.md) (deliver-and-filter)
    and [ADR 0287](../decisions/0287-events-replay-out-of-scope.md) (replay split out).
  - **Slice 0, the emit/subscribe loop** ([#939](https://github.com/bynk-lang/bynk/issues/939),
    [ADR 0288](../decisions/0288-events-slice0-fanout-implementation.md),
    [ADR 0289](../decisions/0289-events-owner-only-emission-check.md)), on all three platforms.
  - **Per-publisher FIFO, measured** ([ADR 0290](../decisions/0290-events-per-publisher-fifo-scope.md)),
    by `bynkc/tests/events_ordering_workerd.rs` on real `workerd`.
  - **Slice 1, subscription pattern filtering** ([#966](https://github.com/bynk-lang/bynk/issues/966),
    [ADR 0291](../decisions/0291-events-subscription-pattern-local-node.md)).
  - **Slice 2, the envelope and the idempotency idiom** ([#968](https://github.com/bynk-lang/bynk/issues/968),
    [ADR 0292](../decisions/0292-events-envelope-publisher-id-amendment.md),
    [ADR 0293](../decisions/0293-events-envelope-mint-once-and-minting-mechanism.md),
    [ADR 0294](../decisions/0294-events-idempotency-idiom-is-documented-convention.md)).
  - **Boundary validation** ([#973](https://github.com/bynk-lang/bynk/issues/973),
    [ADR 0295](../decisions/0295-events-boundary-validation.md)).
  - **Slice 3a, event field defaults** ([#972](https://github.com/bynk-lang/bynk/issues/972),
    [ADR 0297](../decisions/0297-events-field-defaults.md)).
  - **Slice 3b, `@schema(N)`** ([#978](https://github.com/bynk-lang/bynk/issues/978),
    [ADR 0298](../decisions/0298-events-schema-annotation.md)).
  - **Slice 3c, the cross-build schema registry** ([#980](https://github.com/bynk-lang/bynk/issues/980),
    [ADR 0299](../decisions/0299-events-schema-registry.md)). This is `bynk.schema.lock`. An
    additive change bumps the version automatically, and any other change fails the build.
  - **Slice 4, `via schema(N)` dispatch** ([#985](https://github.com/bynk-lang/bynk/issues/985),
    [ADR 0300](../decisions/0300-events-schema-dispatch.md)), on literal versions only.
  - **Slice 4b, range patterns and `_` in `via schema(...)`** ([#990](https://github.com/bynk-lang/bynk/issues/990)).
    This was built jointly with patterns slice 5 ([#2699](https://github.com/bynk-lang/bynk/issues/2699),
    v0.471.0, [ADR 0689](../decisions/0689-range-patterns.md)) through one shared range production. The
    earlier, separate implementation ([#1601](https://github.com/bynk-lang/bynk/pull/1601)) was closed
    as superseded.

  **Settled decisions** (the sections code comments and design docs cite):
  - **§3.0, what §7 already settled.**
    - **Type-as-topic routing:** every emission of `E` is offered to every subscriber of `E`.
    - **Owner-only emission:** only the context that declares `E` may emit it.
    - **Release-at-commit:** emission is buffered and flushed when the handler commits, so an aborted
      handler emits nothing (as for outbound agent calls, ADR 0106).
    - **Subscribers are services, not agents.**
    - **Failure isolation:** each subscriber has its own invocation and transaction.
    - **Additive versioning:** by field defaults; breaking changes are new event types by convention.
    - **At-least-once:** effectful subscribers dedup on `env.eventId` with `Idempotency`.
  - **§3.1, the substrate.** Emission fans out through a Durable Object. It is the only candidate that
    can honestly deliver per-publisher ordering and failure isolation, and it is the natural owner of
    a future replay log. Queue-per-topic stays a documented future optimisation for the high-fan-out,
    ordering-relaxed case (ADR 0284).
  - **§3.2, the protocol set.** Events is the sixth member of ADR 0079's closed protocol set, and its
    header takes an event-type argument (ADR 0285).
  - **§3.3, subscription patterns.** Deliver-and-filter. The guard is generated from the type-checked
    pattern and runs as the first line of the subscriber's body. There is no cross-subscriber
    ambiguity check and no static narrowing (ADRs 0286, 0291).
  - **§3.4, per-publisher FIFO.** Ordering holds within one emission batch and across successive,
    non-overlapping calls to one agent. It does **not** hold across concurrent invocations of the same
    agent. The fan-out DO is a stateless router that yields at every delivery, and the publisher's
    flush runs after `commitState` reopens the agent's storage gate. There is no cross-publisher
    ordering. The emitter was deliberately left unchanged (ADR 0290), so a subscriber that must not
    see those reorderings carries its own sequence number.
  - **§3.5, the schema registry.** `bynk.schema.lock` is written on a clean build. A declared
    `@schema(N)` is verified against the registry, not trusted (ADR 0299).
  - **§3.6, replay and backfill.** Split out to a future, unfiled track, together with the actors Q8
    ([#260](https://github.com/bynk-lang/bynk/issues/260)). Replay needs a durable event log and the
    durable `Idempotency` provider, and neither exists. This track ships the seams: `eventId` and
    `schemaVersion` on every envelope, and a substrate that can own a log (ADR 0287).
  - **§6, the threat model.**
    - **Owner-only emission** is a compile error, and the primary boundary guarantee: a context cannot
      fabricate a peer's facts.
    - **Pattern filtering** is proven in both directions by `events_pattern_behaviour.rs`.
    - **Validation:** payload and envelope are validated at the receiving `/_bynk/event/` route.
      Anything malformed gets a `400`, which the fan-out DO's per-subscriber catch logs. That one
      delivery is lost, and its siblings are unaffected. There is no dead-letter policy for Events;
      that exists only for a native `on queue` consumer.
    - **Missing keys:** a missing key for a field with a default is filled, not rejected.
    - **Dedup across restarts:** the in-memory `Idempotency` provider does not survive a crash, so a
      duplicate across an isolate restart is not deduped.

  **Named follow-ons:**
  - Replay and backfill, and the actors Q8 (§3.6, #260).
  - Queue-per-topic as a high-fan-out optimisation (§3.1).
  - Server-side pre-filtering of subscriptions, which would preserve semantics (§3.3).
  - Static narrowing of a matched subscription's fields (§3.3).
  - Ordering across concurrent invocations of one agent, which would need a substrate change (§3.4).

  Every "done when" item in the track doc was met. The one unticked box, stating that replay is not
  delivered, is satisfied by §3.6 and ADR 0287. This track's doc, `design/tracks/events.md`, is
  removed. Code comments that cited its sections now cite this entry or its ADRs. Retired
  2 November 2026.

- **`post-trajectory-crate-hygiene.md`** — spine [#1533](https://github.com/bynk-lang/bynk/issues/1533):
  READMEs, crate-local unit tests, a comment rewrite, and module decomposition, proposed after the
  compiler trajectory closed (30 August 2026). **Withdrawn before it settled**: no slice was cut and
  no ADR landed. It is superseded by the `crate-hygiene.md` entry below (spine [#2775](https://github.com/bynk-lang/bynk/issues/2775)), which takes
  the crate graph itself as its theme. What became of each workstream:
  - **READMEs** are done. Every workspace crate has one.
  - **Unit tests** were not carried. The one structural finding, that `bynk-ir` depends on
    `bynk-check` only through `block_uses_emit`, moved to the successor's system-model question
    (its §6 Q1).
  - **Comment rewrite** was not carried. It is independent of crate shape.
  - **Module decomposition** was not carried as a workstream, because its numbers went stale.
    Files over 2,000 lines went from 20 to 42 by 2 November 2026. Its split tests remain the rule
    for any split the successor makes:
    - **T1, named family.** The extracted set has a domain noun phrase, never "part 2".
    - **T2, import cut.** The child's `use` list is a strict subset of the parent's, and at least
      one parent import becomes unused.
    - **T3, test travel.** Every `#[test]` naming an extracted item moves with it, into exactly one
      child.
    - **Veto.** No seam may need a new `&mut Ctx` parameter.
    - **Floor.** No child below ~600 production lines, except a pure, independently testable
      family.

  It also recorded the gated-probe traps every module move must check, now carried in the
  successor's §3:
  - `test_mod_ranges` sees only the two-line `#[cfg(test)]` / `mod … {` form.
  - `emit_diagnostics` has no test-range exclusion.
  - `ast_importers` misses named `use super::{…}` imports.

  The doc is removed. Withdrawn 2 November 2026.

- **`constrained-generics.md`** — spine [#2614](https://github.com/bynk-lang/bynk/issues/2614):
  declared bounds on type parameters, over a closed set of constraints (`Eq`, `Ord`, `Key`,
  `Codable`). Settled in [#2630](https://github.com/bynk-lang/bynk/pull/2630) on 1 November 2026,
  then sliced and shipped; the spine closed with every slice done or dropped.
  - **The problem.** Generic code had no way to say what it needed of a type parameter. Equality was
    inferred (ADR 0430), ordering was a five-base-type rule on `sortBy`, `Map` keys and `Set` members
    were limited to `String` and `Int`, and a generic function could not require "`T` can cross the
    boundary", so the standard library could not offer a typed `Queue.send[T]`.

  **What shipped:**
  - **Slice 0, bounds and `Eq`** ([#2639](https://github.com/bynk-lang/bynk/issues/2639),
    [ADR 0674](../decisions/0674-declared-eq-bounds.md)). `fn same[T: Eq](a: T, b: T)`, or `where A:
    Eq` on a method for its receiver type's parameter, replaces the inferred equality requirement. It
    is a breaking change with a machine-applicable fix, and the one slice that had to land before the
    1.0 freeze.
  - **Slice 1, `Ord`** ([#2660](https://github.com/bynk-lang/bynk/issues/2660),
    [ADR 0681](../decisions/0681-ord-derives-and-comparator-witnesses.md)). Ordering is declared with
    `derives Ord` and bounded with `T: Ord`; a bounded generic takes hidden comparator witnesses. Every
    `Float` ordering uses a total order (`NaN` last and equal to itself, `-0` equal to `0`) while the
    comparison operators keep IEEE. The comparator is built where it is used, from the concrete type.
  - **Slice 2, `Key`** ([#2684](https://github.com/bynk-lang/bynk/issues/2684),
    [ADR 0690](../decisions/0690-key-structural-map-and-set-keys.md)). `Key` is automatic, needs no
    witness, implies `Eq`, and excludes `Float` at any depth. `Map` keys and `Set` members may be
    structural types, held under a canonical encoding; statically primitive-keyed sites emit
    byte-identically. A type parameter in a key position must be declared `K: Key`.
  - **Slice 3, `Codable`** ([#2715](https://github.com/bynk-lang/bynk/issues/2715),
    [ADR 0696](../decisions/0696-codable-codec-witnesses-and-typed-capability-writes.md)). `Codable`
    means exactly what `Json.decode` accepts. A `Codable` parameter takes a hidden codec witness, and a
    capability operation may take `Codable` parameters, encoded whole at the call site, so the emit ABI
    does not grow. `Queue.sendValue[T: Codable]` ships.
  - **Slice 4, static methods on generic types** ([#2766](https://github.com/bynk-lang/bynk/issues/2766),
    [ADR 0702](../decisions/0702-static-methods-on-generic-types.md)). A static is generic over its
    type's parameters, then its own; the expected type becomes the last source of a generic call's type
    arguments.
  - **Slice 5, `Show`: not adopted** ([#2785](https://github.com/bynk-lang/bynk/issues/2785), decided
    no-go on 2 November 2026). It would have overturned ADR 0075's scalar-only interpolation line for no
    consumer, and widened a leak surface with no redaction story (ADR 0107 defers one). The constraint
    set is final at `Eq`, `Ord`, `Key`, `Codable`; revisit only when a standard-library API needs a
    renderer or a redaction convention exists, by a new proposal.
  - **Follow-ons that shipped:** the boundary `Map` decoder rejects a repeated key
    ([ADR 0701](../decisions/0701-map-decoder-rejects-duplicate-keys.md)); crypto keys are not `Codable`
    ([ADR 0704](../decisions/0704-crypto-keys-are-not-codable.md)); a codec factory per generic
    declaration ([ADR 0705](../decisions/0705-codec-factory-for-generic-types.md)); `Query` keys widen to
    `Key` and `Ord` ([ADR 0706](../decisions/0706-query-keys-widen-to-key.md),
    [ADR 0709](../decisions/0709-query-ord-keys.md)); explicit type arguments on instance methods
    ([ADR 0707](../decisions/0707-instance-method-explicit-type-args.md)); typed delayed and batch queue
    sends, with `Analytics.write` left non-generic
    ([ADR 0708](../decisions/0708-queue-typed-send-variants.md)).

  **Settled decisions** (the sections ADRs and code comments cite):
  - **Q1, closed.** The set is compiler-known; users cannot declare constraints. User-declared traits
    and higher-kinded types stay non-goals, and Q4's witness design leaves room for traits.
  - **Q2, how a type satisfies a constraint.** Structurally for `Eq`, `Key` and `Codable`; by
    declaration (`derives Ord`) for `Ord`, because structural ordering would make declaration order
    semantic.
  - **Q3, declared `Eq` with a codemod**, retiring the inference of ADR 0430; **Q8**, slice 0 therefore
    lands before the 1.0 freeze and slices 1 to 5 are 1.x.
  - **Q4, witnesses.** A constraint that needs run-time behaviour (`Ord`, `Codable`) takes a hidden
    trailing witness argument, ordered by declaration order, comparator before codec.
  - **Q5, `Ord`'s total order** for `Float`; **Q6, `Key`** as above; **Q7, `Codable`** and generic
    capability operations as above.

  **Named follow-ons** (each with an issue when the track closed). Closed as completed: `Query` `sortBy`,
  `min`, `max` widened to `Ord` ([#2787](https://github.com/bynk-lang/bynk/issues/2787)), `Query` keys
  widened to `Key` ([#2789](https://github.com/bynk-lang/bynk/issues/2789)), the opaque `StructuralOnly`
  decode gap ([#2794](https://github.com/bynk-lang/bynk/issues/2794)), crypto keys satisfying `Codable`
  ([#2784](https://github.com/bynk-lang/bynk/issues/2784)), reserved words as member names after `.`
  ([#2778](https://github.com/bynk-lang/bynk/issues/2778)), and string interpolation accepting `Bytes`,
  `Duration` and `Instant` beyond ADR 0075 ([#2799](https://github.com/bynk-lang/bynk/issues/2799)).
  Closed as not planned for now, to be reopened by a new need: `Codable` in capability operation return
  types such as `Kv.get[T]` ([#2791](https://github.com/bynk-lang/bynk/issues/2791)), composite keys for
  store `Map`, `Set`, `Cache` and `@indexed`, which need a new frozen stored-key format
  ([#2788](https://github.com/bynk-lang/bynk/issues/2788)), a `Map` or `Set` as a key
  ([#2798](https://github.com/bynk-lang/bynk/issues/2798)), hoisting comparator construction out of hot
  loops ([#2796](https://github.com/bynk-lang/bynk/issues/2796)), and a lint for reordering a
  `derives Ord` type's fields ([#2797](https://github.com/bynk-lang/bynk/issues/2797)).

  This track's doc, `design/tracks/constrained-generics.md`, is removed. Code comments and ADRs that
  cited it now point here.

- **`concurrent-effects.md`** — spine [#2615](https://github.com/bynk-lang/bynk/issues/2615):
  composing different effects concurrently, with defined failure semantics: a join, a timeout and a
  race. Settled in [#2635](https://github.com/bynk-lang/bynk/pull/2635) on 1 November 2026. Before it,
  concurrency existed only over a homogeneous collection (`parTraverse` and its siblings), so two
  different effects in a handler always ran one after the other.

  **What shipped:**
  - **Slice 0, the concurrent binding block** ([#2640](https://github.com/bynk-lang/bynk/issues/2640),
    #2646, [ADR 0672](../decisions/0672-par-concurrent-binding-block.md)). A `par { … }` block issues
    independent effects together and waits for all of them, settle-all, raising the first fault in source
    order. The language gains no tuple type. An independence check forbids one binding depending on
    another, and `store` writes are excluded.
  - **Slice 0b, settle-all for the `parTraverse` family**
    ([#2662](https://github.com/bynk-lang/bynk/issues/2662), #2669,
    [ADR 0679](../decisions/0679-par-traverse-settle-all.md)). It changes behaviour only when an element
    faults.
  - **Slice 3, a general timeout** ([#2683](https://github.com/bynk-lang/bynk/issues/2683), #2693,
    [ADR 0687](../decisions/0687-effect-within-timeout.md)). `e.within(d)` bounds an effect's time and
    hands the abandoned work to `waitUntil`; tests drive it on virtual time. It is legal only in a
    service handler body.
  - **Slice 4, race** ([#2711](https://github.com/bynk-lang/bynk/issues/2711), #2713,
    [ADR 0691](../decisions/0691-effect-race.md)). `a.race(b)` takes the first effect to succeed and
    hands the loser to `waitUntil`, never cancelled.
  - **Slice 1, `Result` and `?` in a join: dropped.** `?` takes a `Result`, not an effect, so a `Result`
    bound in the block is unwrapped after it and Q2's source-order rule already holds. **Slice 2, agent
    handlers: folded into slice 0**, because the workerd gate test found no new interleaving, so `par`
    stays legal in agent handlers.

  **Settled decisions** (the sections ADRs and code comments cite):
  - **Q1, the join is a block**, not tuples or a record-shaped combinator, so no result carrier type is
    added.
  - **Q2 and Q3, source order and settle-all.** A join waits for every binding, then reports the first
    `Err` and the first fault in source order, never completion order, so a failure does not depend on
    timing. A fast `Err` therefore waits for a slow sibling.
  - **Q4, agent handlers.** Joins are legal; handler atomicity (ADR 0109) is unaffected, and `store`
    writes stay sequential.
  - **Q5, observation.** The recorder keeps logging a call when it is made, and `expect A.op before
    B.op` compares issue order, not completion order; a test that needs completion order is testing a
    race.
  - **Q6, timeouts and Q7, races.** Both hand abandoned or losing work to `waitUntil`, the one
    deliberate exception to settle-all: a timed-out effect may still complete and commit.
  - **Cancellation is a non-goal** (Q7 (c)): it would need an abort signal through every capability,
    adapter and binding.

  **Named follow-ons.** `within` in a `fn` is refused until `~>` in a function
  ([#2682](https://github.com/bynk-lang/bynk/issues/2682)) is resolved; a general `ctx.waitUntil`
  surface, background tasks beyond `~>` (now `e.detach()`, [#3437](https://github.com/bynk-lang/bynk/issues/3437): a lambda, `forEach` or helper can detach, and a failure is reported) and the timeout handover, parallel CPU work and streams as a
  concurrency primitive remain non-goals.

  This track's doc, `design/tracks/concurrent-effects.md`, is removed. Code comments and the status
  document that cited it now point here.

- **`crate-hygiene.md`** — spine [#2775](https://github.com/bynk-lang/bynk/issues/2775): the crate
  graph after the crate-decomposition track, with no change to emitted output, diagnostics or editor
  behaviour. Settled in [#2776](https://github.com/bynk-lang/bynk/pull/2776) on 2 November 2026, and it
  superseded `post-trajectory-crate-hygiene.md` (spine [#1533](https://github.com/bynk-lang/bynk/issues/1533)).
  - **The problem.** Dependency edges carried almost nothing (`bynk-lsp` on `bynk-emit` for one
    function, `bynk-check` on `bynk-fmt` for three calls), crate boundaries did not match their
    consumers (`bynk_emit::project` was the orchestration API), the published set was wider than what
    installs, and three installables did the work of one.

  **What shipped** (every slice done; the spine closed 8 November 2026):
  - **A1–A3, near-empty edges cut**
    ([#2937](https://github.com/bynk-lang/bynk/issues/2937)): `bynk` no longer declares `bynk-render`,
    `bynk-lsp` no longer depends on `bynk-emit` for one function, and the expression printer moved into
    `bynk-syntax` so `bynk-check` no longer depends on `bynk-fmt`. **A4**
    ([#2976](https://github.com/bynk-lang/bynk/issues/2976)) added the `unused_deps` probe.
  - **C1–C3, the published set and test crate.** `bynk-grammar` unpublished and free of its
    `preserve_order` leak ([#2938](https://github.com/bynk-lang/bynk/issues/2938)); the integration
    corpus, `bynk-testkit` and `bynk-grammar` consolidated into one unpublished `bynk-tests` crate
    ([#2979](https://github.com/bynk-lang/bynk/issues/2979)); published-set rule in
    [ADR 0734](../decisions/0734-published-set.md). **C4, tiered CI**: measured first
    ([#2940](https://github.com/bynk-lang/bynk/issues/2940)), every test classified into unit,
    integration or system, and CI gates the tiers cheapest first without lengthening the green path
    (the single-crate test move was deferred).
  - **B1–B4, the system model.** `bynk-ir` became `bynk-model`, with `bynk-lower` merged in, after the
    proof slice passed ([#2939](https://github.com/bynk-lang/bynk/issues/2939),
    [ADR 0735](../decisions/0735-system-model-scope-and-placement.md)); OpenAPI, the smoke runner and
    entry signatures moved onto it ([#2999](https://github.com/bynk-lang/bynk/issues/2999),
    [ADR 0740](../decisions/0740-system-model-b2-b3.md)); B4 settled that it stays above the checker,
    with the wire contract and architecture map left where they are
    ([#3012](https://github.com/bynk-lang/bynk/issues/3012),
    [ADR 0742](../decisions/0742-system-model-b4.md)).
  - **D1–D2, boundaries.** The orchestration API moved into `bynk-driver`
    ([#2982](https://github.com/bynk-lang/bynk/issues/2982)); `bynk-render` merged into it, with
    diagnostic rendering guarded by a test instead of the crate graph
    ([ADR 0743](../decisions/0743-render-module-guard.md)).
  - **E1–E5, installables.** `bynk test` and `bynk compile` run in-process and the version-skew gate
    is retired ([#2998](https://github.com/bynk-lang/bynk/issues/2998),
    [ADR 0741](../decisions/0741-retire-bynkc-lookup-and-skew-gate.md)); `bynk` and `bynk-lsp` are the
    only release binaries ([ADR 0736](../decisions/0736-installables.md)); `bynkc-lsp` became `bynk-lsp`
    with one release of overlap and was then dropped ([#2936](https://github.com/bynk-lang/bynk/issues/2936),
    [#3023](https://github.com/bynk-lang/bynk/pull/3023)); the `bynkc` binary retired and its assets
    stopped shipping from v0.512.9 ([#3013](https://github.com/bynk-lang/bynk/issues/3013)); the emitted
    `// Generated by` header changed as an isolated re-bless ([#3038](https://github.com/bynk-lang/bynk/pull/3038)).

  **Settled decisions** (the sections ADRs and code comments cite):
  - **§5, edges.** Q-A1 `pred_condition_and_message` lives in `bynk-ts`; Q-A2 the expression printer
    lives in `bynk-syntax`; Q-A3 `unused_deps` is a gated probe at 0.
  - **§6, the model.** It sits above `bynk-check`, `bynk-lower` merges in, and the name is `bynk-model`;
    a public interface is deferred past 1.0 with a trigger.
  - **§7, published set and CI.** `bynk-wasm` stays; CI runs three tiers, each gated on the one before.
  - **§9 E4 and §11 Q-E2, installables.** `bynkc` was an `argv[0]` alias for one release, then dropped; `bynkc-lsp`
    retired before 1.0.0.

  **Named follow-on.** `EntryShape` and a public model interface were deferred past 1.0 by B4.

  This track's doc, `design/tracks/crate-hygiene.md`, is removed. Code comments, ADRs and the
  greenfield compiler document that cited it now point here.

- **`standard-library.md`** — spine [#1936](https://github.com/bynk-lang/bynk/issues/1936): what the
  standard library is, where it sits, what may join it, and the order in which the Workers surface is
  admitted. Direction settled on 14 October 2026 (decisions D1–D9, all argued with the maintainer before
  the spine opened), then sliced; the spine closed on 1 November 2026 with all 28 sub-issues done. The
  track did not aim for a complete Workers surface; it built the mechanism and the first wave.
  - **The problem.** The "standard library" was a miniature spread across four layers (the compiler
    kernel, Bynk-written commons, the portable `adapter bynk` surface, and a `bynk.cloudflare` adapter
    offering one fixed KV namespace), with no admission rules, no stability promise, and no way to name
    more than one instance of a platform resource.

  **What shipped:**
  - **Prerequisites.** S0, the data-only `bynk-std` crate
    ([#1940](https://github.com/bynk-lang/bynk/issues/1940),
    [ADR 0463](../decisions/0463-bynk-std-owns-the-first-party-sources.md)); S1, one first-party unit
    registry replacing seven hand-coded injection blocks, with the four layers and their admission
    rules ([#1945](https://github.com/bynk-lang/bynk/issues/1945),
    [ADR 0465](../decisions/0465-stdlib-layers-and-admission.md)); S2, a standalone binding test
    scaffold ([#1952](https://github.com/bynk-lang/bynk/issues/1952)); S3, stable/experimental marking
    with the `[unstable] allow` opt-in and extensible enums
    ([#1963](https://github.com/bynk-lang/bynk/issues/1963),
    [ADR 0468](../decisions/0468-stdlib-stability-tiers.md)).
  - **Instances, S4.** Derived capabilities, `capability Sessions = Kv`, name context-owned platform
    resources ([ADR 0469](../decisions/0469-derived-capabilities.md)): the language and build half
    ([#1966](https://github.com/bynk-lang/bynk/issues/1966)) and the deploy half, a ledger keyed by
    environment, Worker and instance, with one namespace provisioned per instance
    ([#1967](https://github.com/bynk-lang/bynk/issues/1967)).
  - **Core.** `Bytes` operations, hex and base64url (K1, [ADR 0497](../decisions/0497-bytes-operations.md));
    `bynk.crypto`, effectful Web Crypto with non-storable key handles (K4,
    [ADR 0588](../decisions/0588-bynk-crypto-effectful-web-crypto.md)); URLs and percent-encoding (K2);
    ISO-8601 for `Instant` (K3); more `Method`s, `Fetch.sendWith` and `Logger` levels (K5a), `Bytes`
    bodies (K5b) and streamed bodies (K5c); the built-in `Set[T]` (K6a), integer and `Float` maths
    (K6b) and literal-pattern regex methods (K6c); byte streams across capability signatures
    (K-streams).
  - **Platform.** Complete KV (P1); Queue producers
    ([P2, ADR 0652](../decisions/0652-queue-producer-derived-capability.md)); Rate Limiting (P3) and
    Analytics Engine ([P3b, ADR 0653](../decisions/0653-analytics-engine-derived-capability.md)); D1
    ([P4a, ADR 0662](../decisions/0662-d1-derived-capability.md)), its migrations (P4b), `Json.decodeSql`
    (P4c) and graduation to stable
    ([P4d, ADR 0673](../decisions/0673-d1-stable.md)); R2 (P5) with streamed bodies and multipart
    uploads (P5b); and purgeable edge caching, filed by the first-party registry track
    ([L7, ADR 0613](../decisions/0613-edge-cache.md)).

  **Settled decisions** (the sections ADRs and code comments cite):
  - **D1, owning crate:** a new data-only `bynk-std`, with the platform layer in its own subtree; **D9**
    keeps the option of unbundling `bynk.cloudflare` open without renames.
  - **D2, a tiered 1.0 promise:** items are stable or experimental, experimental items need an explicit
    `[unstable] allow`, and error enums such as `FetchError` and `Method` are extensible (wildcard arm
    required).
  - **D3, instances:** a derived capability's meaning, implied provision, `@annotation` options, the
    three-name `wrangler.toml` mapping, ownership and six checker rules.
  - **D4, two-step decode:** a structured platform payload decodes in two steps (rows as JSON text, then
    `Json.decode`).
  - **D5, crypto is effectful** over Web Crypto, with a purity rule for the portable core (pure only if
    synchronous on every platform without third-party code); **D6**, new capabilities are flat sibling
    units.
  - **D7, time zones deferred; D8, Workflows held for sagas** as a candidate post-1.0 substrate
    (see [#3185](https://github.com/bynk-lang/bynk/issues/3185)).
  - **§4, admission rules** and §2's four layers: L0–L2 portable, L3 Cloudflare-shaped.

  **Named follow-ons.** Cloudflare bindings not yet admitted (Hyperdrive, Workers AI, Vectorize and
  Email) are tracked in [#3184](https://github.com/bynk-lang/bynk/issues/3184). Routed out of the
  track as language or runtime work: inbound `email` and `tail` handlers and Durable Object `alarm`,
  `ctx.waitUntil`, `request.cf`, compile-time-checked SQL, and Workflows and sagas. The Cache API
  beyond `EdgeCache`, TCP sockets and `HTMLRewriter` were listed as "later, case by case" and have no
  issue.

  This track's doc, `design/tracks/standard-library.md`, is removed. Code comments, ADRs and the
  first-party registry track that cited it now point here.

- **`per-entry-storage.md`** — spine [#3195](https://github.com/bynk-lang/bynk/issues/3195), proposal
  [#3189](https://github.com/bynk-lang/bynk/issues/3189), originating issue
  [#3159](https://github.com/bynk-lang/bynk/issues/3159): each `Map`, `Set`, `Cache` and `Log` entry
  and each `@indexed` posting under its own Durable Object key, a `__layout` marker beside `__v`, a
  lazy upgrade and a forward-compatibility guard, before 1.0 froze the stored-state encoding
  ([ADR 0538](../decisions/0538-stored-state-version-marker-and-frozen-encoding.md)). The surface
  (grammar, AST, checker) did not change. The direction was accepted in #3189, then the track was
  sliced and shipped; the spine closed with every slice done.
  - **The problem.** An agent's state was one value under the key `"state"`. A one-entry `put` read
    and wrote all of it, the commit's CPU grew with every collection, and one stored value (about
    8 MB on SQLite-backed Durable Objects) bounded the whole state.

  **What shipped:**
  - **Slice 0, the forward-compatibility guard**
    ([ADR 0774](../decisions/0774-stored-layout-marker-and-forward-compat-guard.md)). `__layout` is
    reserved beside `__v`; absent is the wholesale layout; any marker a build does not know faults
    `NewerLayout` before anything is decoded or written back. It shipped a release ahead of the
    writer so a rollback after the writer lands cannot misread a per-entry record.
  - **Slice 1, runtime primitives**
    ([ADR 0777](../decisions/0777-per-entry-storage-runtime-primitives.md)). The key shapes
    (`m/ s/ l/ i/ x/ c/`), an `EntryOverlay` that stages writes and flushes them with the `"state"`
    record in one chunked transaction, the wholesale split, and an in-memory storage that enforces
    the platform's limits.
  - **Handlers serialised** ([#3202](https://github.com/bynk-lang/bynk/issues/3202),
    [ADR 0781](../decisions/0781-serialise-agent-handlers.md)). The spike found a lost update on the
    single record whenever a handler awaits a non-storage effect between load and commit; an agent
    instance now runs one handler at a time (`ReentrantAgentCall`, `AgentBusy`).
  - **Slices 2–4, the writer** ([ADR 0785](../decisions/0785-per-entry-storage-layout.md)). `Map`,
    `Set`, `Cache` and `Log` entries and `@indexed` postings are written per entry and only what
    changed; an older record is split by its next commit; the layout is frozen for 1.0. Cache
    reaping at commit ([ADR 0791](../decisions/0791-cache-reaping-at-commit.md)) deletes up to 64
    expired entries by the clock the program read.
  - **Slice 5, the rollout** ([ADR 0778](../decisions/0778-migrate-sweep-reports-layout.md),
    [ADR 0784](../decisions/0784-revert-refuses-a-layout-rollback.md)). `bynk migrate sweep`
    reports each instance's layout and how far the upgrade has got; a revert refuses a rollback to a
    build that writes an older layout when instances hold stored data.
  - **Lazy and indexed reads**, the track's last slice (decision F of #3189), in four increments:
    insertion-ordered handles behind an interface every method of which may be asynchronous
    ([ADR 0794](../decisions/0794-ordered-store-collection-handles.md)); storage-backed handles that
    read per entry, list posting prefixes and key ranges, and stage their writes, with a `Log`
    `skew` field whose absence means unknown, never zero
    ([ADR 0795](../decisions/0795-lazy-storage-handles.md)); the lowering awaiting every handle call
    and chaining store queries through `__bynkThen`
    ([ADR 0796](../decisions/0796-async-ready-store-lowering.md)); and `loadState`/`commitState`
    attaching those handles to a current-version record, with per-key read-modify-write and refined
    keys checked as they are read back
    ([ADR 0801](../decisions/0801-lazy-load-and-commit.md)). A handler's storage cost now follows what it
    touches: a write to a 2000-entry `Map` fell from 29.9 ms to 3.6 ms on workerd while the
    hand-written twin stayed flat.
  - **Docs** ([#3323](https://github.com/bynk-lang/bynk/pull/3323)): the agents reference, the two
    guides and the orders README say what reads one entry and what still scans.

  **Observable changes the track accepted.** A stored value that no longer decodes faults when a
  handler first touches it, not on every call; a refined textual key faults when a scan reaches it,
  not at load. Single-call operations on a key are atomic per key; two concurrent branches doing `get` then
  `put` on one key in separate statements could lose an update, as on the single record before the
  track, so the checker now refuses a store write inside a `par` block or a `parTraverse`-family
  closure.

  **Also shipped alongside:** the checker rule refusing store writes inside `parTraverse`-family
  closures ([#3297](https://github.com/bynk-lang/bynk/issues/3297),
  [#3298](https://github.com/bynk-lang/bynk/issues/3298),
  [ADR 0797](../decisions/0797-par-closure-store-write.md)).

  **Named follow-ons.** A plain `bynk deploy` preflight for a
  layout rollback (the revert preflight covers `bynk deploy revert`). Streaming terminals over a scan, which
  still reads a collection in pages. Upkeep of the writer's vocabulary list when a collection kind is
  added.

  This track's doc, `design/tracks/per-entry-storage.md`, is removed. Code comments and ADRs that
  cited it now point here.

- **`dev-request-traces.md`** — `bynk dev` emits a structured `request` trace event per request a dev
  Worker serves: its context, route, status and duration, and an ordered list of steps (capability
  ops, agent calls and cross-context calls), each with its kind, target, duration, outcome and the
  `.bynk` span that made the call. Settled on
  [#3580](https://github.com/bynk-lang/bynk/issues/3580), the spine; no language surface.
  Four slices shipped: **1a** — the emitter and runtime, a `trace` runtime module emitted only for a
  traced dev build (so deploy output is byte-identical, pinned by a golden), the wrapped sites and
  the `fetch` wrapper
  ([#3593](https://github.com/bynk-lang/bynk/pull/3593),
  [ADR 0860](../decisions/0860-dev-request-traces.md)); **1b** — the driver and CLI, `bynk dev
  --trace-events` (implying `--format json`) and `DevEvent::Request` parsed from the
  `__bynk_trace:` stdout line ([#3594](https://github.com/bynk-lang/bynk/pull/3594)); **1c** — the
  docs and a behavioural fixture that runs one suite with recording on and off under real workerd and
  compares the outcomes, which proved `AsyncLocalStorage` (reached through
  `process.getBuiltinModule`, with the `nodejs_als` flag added for a traced build only) there
  ([#3595](https://github.com/bynk-lang/bynk/pull/3595)); and **2** — cross-Worker stitching, in
  which the caller wraps the Service Binding it hands `callService` so the callee's record carries
  the caller's id as its `parent` and the caller's `call` step names the callee's request, with the
  ids honoured only on `/_bynk/call/` paths so an outside request cannot forge them
  ([#3597](https://github.com/bynk-lang/bynk/pull/3597)).

  **Observable changes the track accepted.** None for a deploy build or a `bynk dev` run without the
  flag. A traced build adds the `nodejs_als` compatibility flag and a wrapper around the generated
  `fetch`; steps carry no argument values (Decision D).

  **Named follow-ons.** The editor overlay of a request's path on its handler's sequence diagram
  ([vscode-bynk#143](https://github.com/bynk-lang/vscode-bynk/issues/143)), which was never part of
  this track. A `--trace-values` option, if wanted. A step still unsettled at the flush reports
  `pending`, and work after the response (`waitUntil`, a streamed body) is out of the record.

  This track's doc, `design/tracks/dev-request-traces.md`, is removed. Code comments and ADRs that

- **`dev-agent-inspection.md`** — spine [#3581](https://github.com/bynk-lang/bynk/issues/3581), the
  proposal's accepted direction in its decision comment. Under `bynk dev`, list the local agent
  instances and read their state and transition history. No language surface, and the storage layout
  is untouched.

  **What shipped.**
  - **List and read** ([ADR 0865](../decisions/0865-dev-agent-inspection.md)). A dev-only registry
    Durable Object per Worker, written by the agent factory on first address, and a dev-only,
    read-only `/_bynk/inspect/` route, signed as an internal call is by the reserved caller
    `bynk.dev` under the local call key. A read applies only the layout and schema-version gates to
    the raw record: it never migrates, runs a handler or commits, and pages each collection. The
    emitter option `inspect_agents` is set only by `bynk dev`, and a golden asserts a deploy build
    is byte-identical to one without the feature. `bynk dev inspect agents` and
    `bynk dev inspect agent <Class> <key>` read a session through `.bynk/dev/session.json` and
    print JSON, documented for the editor consumer
    ([vscode-bynk#145](https://github.com/bynk-lang/vscode-bynk/issues/145)). A behavioural
    fixture under real workerd shows outcomes are unchanged with inspection on.
  - **History** (`dev-agent-inspection-history`). `commitState` in a dev build appends
    `{handler, old, new, at}` to a ring buffer of the last 50, under the reserved key
    `__bynk_dev/history`, outside every layout-2 namespace. `old` and `new` hold cell values and
    collection sizes, `old` is `null` for a first commit, and a refused transition leaves no entry.

  **Named follow-ons.** The editor side (vscode-bynk#145). A `pid` in the session file would let
  `inspect` tell a stale session from a live one.

  This track's doc, `design/tracks/dev-agent-inspection.md`, is removed. Code comments and ADRs that
  cited it now point here.

- **`web-presence.md`** — spine [#3861](https://github.com/bynk-lang/bynk/issues/3861), settled in
  [#3859](https://github.com/bynk-lang/bynk/pull/3859) with its open questions closed with the
  maintainer on 21 November 2026. It realised the brief of the retired documentation track and
  [ADR 0141](../decisions/0141-documentation-framework.md): one coherent web presence under one
  domain and design system. bynk-lang.org was arranged by history (the Book held every kind of
  documentation, the changelog, the specification, troubleshooting and contributing notes;
  Reference was split with Developer Docs; the blog carried its own copy of the brand), and is now
  arranged by use. No language surface moved.

  **What shipped.**
  - **The Book's shape** ([ADR 0880](../decisions/0880-book-organised-by-kind-then-concern.md)). The
    contents listed every page, with a completeness check in `generate-sidebar.mjs` (slice 1,
    #3863), and the Book regrouped into Start, Learn Bynk, Concepts and Guides behind a short front
    page (slice 2, #3866). The Concepts pages moved to `/book/concepts/<concern>/` (slice 5b, #4005).
  - **Releases** ([ADR 0881](../decisions/0881-release-pages-cut-before-tagging.md)). One page per
    release tag and an `unreleased` page that `xtask stamp` writes (slice 3, #3871).
  - **Diagnostics by code** ([ADR 0882](../decisions/0882-compiler-links-name-codes.md)). A
    generated page for every registry code, and the toolchain links `/d/<code>`, never a page
    (slice 4, #3893). The troubleshooting pages folded into their codes' `Explain` entries
    (slice 4b, #3913).
  - **One Reference.** The language reference, the specification and Developer Docs became one
    surface at `/reference/`, with its own contents and splat redirects (slice 5, #3944).
  - **One brand** ([ADR 0883](../decisions/0883-one-site-theme-package.md)). The
    `@bynk-lang/site-theme` package, in its own repository and published to GitHub Packages,
    themes the docs site (slice 6, #4012) and the blog (slice 7, bynk-lang/blog#18), with
    cross-site search (#4023, bynk-lang/blog#24). The site shell (header, footer, the home page)
    followed the mockups (slice 8, #4032, theme 0.3.0), with the licences of
    [ADR 0886](../decisions/0886-docs-and-blog-licences.md).
  - **Learn Bynk in ten chapters.** Four new chapters on the one running project, the URL shortener:
    Handle failure with `Result` (slice 9, #4052), Reach out with capabilities (slice 10, #4058),
    Split into contexts (slice 11, #4065, with the examples gate's `bynk,project=` fence) and Deploy
    it (slice 12, #4078). The chapter files lost their numbers, with a redirect each.
  - **Project pages.** Contributing and the roadmap left the Book for `/project/`, with their own
    contents (`site/src/PROJECT.md`), and *Why Bynk exists* folded into *What is Bynk?* (slice 13,
    #4082).

  **Named follow-ons.** An automated check of `_redirects` against the built site beyond
  `check-redirects.mjs` (the slice 5b review). The blog's links into moved docs pages ride its next
  release (L5). A CI gate that runs `bynk deploy --dry-run` on the "Deploy it" chapter's project
  (slice 12, decision B).

  This track's doc, `design/tracks/web-presence.md`, is removed. Code comments that say "web presence
  slice N" refer to the slices above.

- **`queue-batch-handler.md`** — `on batch` for `from queue` consumers
  ([#3882](https://github.com/bynk-lang/bynk/issues/3882)): a queue consumer takes its whole decoded
  batch in one call and names the messages to retry. Settled 2 December 2026 on the maintainer's ruling
  (v1, `from queue` consumers only, handle-keyed `BatchResult { retry }`), with all eight open questions
  decided as leaned; eight slices shipped on 2–3 December 2026. **Slice 0**: the ADR
  ([#4843](https://github.com/bynk-lang/bynk/pull/4843)). **Slice 1**: `HandlerKind::Batch` in the
  syntax, the model, `bynk-fmt` and `tree-sitter-bynk`, and `Queued[T]`, the opaque `Handle` and
  `BatchResult` in `bynk.cloudflare` ([#4859](https://github.com/bynk-lang/bynk/pull/4859)). **Slice 2**:
  the checker — handler shape, one consumer per queue, refusal on an event subscriber and on any other
  protocol, `Handle` containment (`bynk.queue.handle_escapes`), and `bynk.queue.batch_by_sum`
  ([#4883](https://github.com/bynk-lang/bynk/pull/4883)). **Slice 3**: the batch route of the generated
  `queue` entry for single-context and Worker-group output — per-message admission and decode first, one
  handler call over the list, `retry()`/`ack()` from `BatchResult`, `retryAll()` and a fault report on a
  throw or an invalid handle, `ackAll()` only when nothing is retried and the consumer is unsigned, a
  signed consumer releasing only the claims it had not settled — with the build refusing `on batch`
  until it landed (`bynk.queue.batch_unavailable`, removed in the same slice)
  ([#4913](https://github.com/bynk-lang/bynk/pull/4913)). **Slice 4**: `svc.batch(messages[, deliveries])`
  and `BatchOutcome` at `unit` and `integration`, and `bynk.test.queue_address_mismatch`
  ([#4923](https://github.com/bynk-lang/bynk/pull/4923)). **Slice 5**: the `system` tier's batch double,
  which reads the outcome off the real `queue` entry under Cloudflare's precedence, and
  `bynk.test.queue_type_shadowed` ([#4925](https://github.com/bynk-lang/bynk/pull/4925)). **Slice 6**: the
  editor — hover, completion, the `batch` keyword token and signature help — and the `HandlerKind` coverage
  test ([#4932](https://github.com/bynk-lang/bynk/pull/4932)). **Slice 7**: the docs
  ([#4934](https://github.com/bynk-lang/bynk/pull/4934)). The decisions are in the ADR
  (`design/pending/queue-batch-handler-adr.md`, numbered when the stamp runs), the queue reference's
  "Batch handler" section and the spec's static-semantics and emission chapters.

  **Settled by the build, not the doc.** A duplicate inside one batch is *deferred* (an `in_flight` retry,
  as for `on message`), not refused as a replay: only a message replayed from an earlier batch is
  `skipped`. A suite cannot name a `BatchOutcome` or `QueueDelivery` of its own beside the prelude's, since
  types are known by their declared name. Slice 5's behaviour for a worker group's output is covered by an
  integration test rather than a positive golden, because a group fixture trips the single-Worker corpus
  checks.

  **Named follow-ons.** A per-message `RetryAfter` or delay in `BatchResult` (the ruling's Q3/Q4: not in v1).
  `on batch` for a `from Events` subscriber (refused: its delivery is idempotent per event). A `by` sum on
  `on batch` (refused: a list carries no signer per message). Typed completion inside a case, which has no
  recorded expression types, so `r.` on a `BatchOutcome` is read lexically from its binding.

  This track's doc, `design/tracks/queue-batch-handler.md`, is removed.

- **`api-keys.md`** — an `ApiKey` actor scheme whose minting, verification and revocation the compiler
  generates ([#3939](https://github.com/bynk-lang/bynk/issues/3939)). Settled 26 November 2026; slices 0
  to 5 shipped on 26 to 29 November 2026. **Slice 0**: the ADRs
  ([#4548](https://github.com/bynk-lang/bynk/pull/4548)). **Slice 1**: the scheme, `mint` and the
  generated key store ([#4567](https://github.com/bynk-lang/bynk/pull/4567)), then the `system` tier's
  key principals and the deploy pepper ([#4595](https://github.com/bynk-lang/bynk/pull/4595)). **Slice
  2**: `list`, `revoke` and `key: identity` ([#4638](https://github.com/bynk-lang/bynk/pull/4638)).
  **Slice 3**: expiry, last use and pepper rotation
  ([#4646](https://github.com/bynk-lang/bynk/pull/4646)). **Slice 4**: an `ApiKey` actor in an HTTP
  actor sum ([#4692](https://github.com/bynk-lang/bynk/pull/4692)). **Slice 5**: OpenAPI, the client's
  `apiKeys` option and the guide ([#4698](https://github.com/bynk-lang/bynk/pull/4698)). Live checks K1
  and K2 passed on the Scratch account. The decisions are in ADRs
  [1082](../decisions/1082-api-key-format-opaque-handle.md), [1102](../decisions/1102-api-key-mint.md),
  [1127](../decisions/1127-api-key-test-and-deploy.md),
  [1128](../decisions/1128-api-key-list-and-revoke.md),
  [1152](../decisions/1152-api-key-expiry-and-rotation.md), [1154](../decisions/1154-api-key-sums.md).

  **Named follow-ons and limits.** Scopes on a key (this track's slice 6), which belong to envelope
  refinement ([#918](https://github.com/bynk-lang/bynk/issues/918), S8). API keys on a WebSocket
  upgrade, refused until the upgrade has a liveness check. An atomic key roll; `mint` then `revoke`
  covers it today.

  This track's doc, `design/tracks/api-keys.md`, is removed.

- **`capability-parameters.md`** — a commons function uses a capability its caller binds, `given Store:
  Kv` ([#3959](https://github.com/bynk-lang/bynk/issues/3959)). Settled 26 November 2026; all five
  slices shipped on 26 and 27 November 2026. **Slice 0**: decisions D1 and D2
  ([#4546](https://github.com/bynk-lang/bynk/pull/4546)). **Slice 1**: declare, bind and call
  ([#4563](https://github.com/bynk-lang/bynk/pull/4563)). **Slice 2**: forwarding and generics
  ([#4574](https://github.com/bynk-lang/bynk/pull/4574)). **Slice 3**: tests in commons and context
  suites ([#4594](https://github.com/bynk-lang/bynk/pull/4594)). **Slice 4**: tooling and the book
  ([#4625](https://github.com/bynk-lang/bynk/pull/4625)). The surface is additive and experimental. The
  decisions are in ADRs [1079](../decisions/1079-capability-parameters-and-binding.md),
  [1080](../decisions/1080-commons-capability-kinds-and-shared-capabilities.md),
  [1091](../decisions/1091-capability-parameters-emission-and-checks.md),
  [1100](../decisions/1100-capability-parameters-forwarding.md),
  [1116](../decisions/1116-capability-parameters-tests.md),
  [1130](../decisions/1130-capability-parameters-tooling.md).

  **Named follow-ons and limits.** None is scheduled. The doc ruled out structural bounds, a commons
  that declares its own capability contract, capability parameters on context functions, and inferring a
  binding.

  This track's doc, `design/tracks/capability-parameters.md`, is removed.

- **`agent-context-moves.md`** — `bynk deploy --move-agent` moves a context that hosts agents between
  Workers and keeps its state ([#3565](https://github.com/bynk-lang/bynk/issues/3565)). Settled 27
  November 2026; shipped by 29 November 2026. **Slice 0**: the live check S1 to S15, except S9
  ([#4611](https://github.com/bynk-lang/bynk/pull/4611)). **Slice 1**: the ledger and facts shapes
  ([#4603](https://github.com/bynk-lang/bynk/pull/4603)). **Slice 2**: the emitter's phase variants
  ([#4617](https://github.com/bynk-lang/bynk/pull/4617)). **Slice 3**: planning
  ([#4629](https://github.com/bynk-lang/bynk/pull/4629)). **Slice 4**: apply, resume and cancel
  ([#4649](https://github.com/bynk-lang/bynk/pull/4649),
  [#4650](https://github.com/bynk-lang/bynk/pull/4650),
  [#4664](https://github.com/bynk-lang/bynk/pull/4664)). **Slice 5**: revert refuses across a move
  ([#4666](https://github.com/bynk-lang/bynk/pull/4666)). **Slice 6**: the docs and the ADR
  ([#4676](https://github.com/bynk-lang/bynk/pull/4676)). Later fixes followed the live runs, the last
  being [#4711](https://github.com/bynk-lang/bynk/pull/4711) and
  [#4715](https://github.com/bynk-lang/bynk/pull/4715). The final live run kept the agent's state
  through every move, an interrupted run and a cancel. The decisions are in ADR
  [1149](../decisions/1149-agent-context-moves.md).

  **Named follow-ons and limits.** Still refused: a group renamed in place, a Worker that is both source
  and receiver in one run, a context that carries its own class tombstones, and a move that would carry
  a route or custom domain (S9 was not run).

  This track's doc, `design/tracks/agent-context-moves.md`, is removed.

- **`typed-html.md`** — `template` declarations and `html"…"` fragments, checked at compile time and
  escaped by context ([#3927](https://github.com/bynk-lang/bynk/issues/3927)). Settled 27 November 2026;
  every slice shipped by 30 November 2026. **Slice 1**: the checker's groundwork
  ([#4638](https://github.com/bynk-lang/bynk/pull/4638)) and templates
  ([#4641](https://github.com/bynk-lang/bynk/pull/4641)). **Slice 2**: `Href` and URL contexts
  ([#4688](https://github.com/bynk-lang/bynk/pull/4688)). **Slice 3**: fragments and `Html.unsafe`
  ([#4699](https://github.com/bynk-lang/bynk/pull/4699),
  [#4705](https://github.com/bynk-lang/bynk/pull/4705)). **Slice 4**: `Page` and `PageError`
  ([#4735](https://github.com/bynk-lang/bynk/pull/4735),
  [#4738](https://github.com/bynk-lang/bynk/pull/4738)). **Slice 5**: grammars, formatter and editor
  ([#4716](https://github.com/bynk-lang/bynk/pull/4716),
  [#4718](https://github.com/bynk-lang/bynk/pull/4718),
  [#4721](https://github.com/bynk-lang/bynk/pull/4721),
  [#4722](https://github.com/bynk-lang/bynk/pull/4722),
  [#4724](https://github.com/bynk-lang/bynk/pull/4724),
  [#4728](https://github.com/bynk-lang/bynk/pull/4728)). **Slice 6**: the book
  ([#4729](https://github.com/bynk-lang/bynk/pull/4729),
  [#4736](https://github.com/bynk-lang/bynk/pull/4736),
  [#4739](https://github.com/bynk-lang/bynk/pull/4739)). **Slice 7**: JSON data blocks
  ([#4741](https://github.com/bynk-lang/bynk/pull/4741)). **Slice 8**: `csp: computed`
  ([#4742](https://github.com/bynk-lang/bynk/pull/4742),
  [#4743](https://github.com/bynk-lang/bynk/pull/4743)). A closing audit added a real-browser test
  ([#4749](https://github.com/bynk-lang/bynk/pull/4749)). The surface is additive and experimental
  behind one gate. The decisions are in ADRs [1121](../decisions/1121-html-is-not-a-string.md),
  [1136](../decisions/1136-typed-html-templates-first-cut.md),
  [1155](../decisions/1155-typed-html-urls.md), [1158](../decisions/1158-typed-html-fragments.md),
  [1161](../decisions/1161-typed-html-editor-grammar.md),
  [1162](../decisions/1162-html-fragment-holes-are-formatted.md),
  [1163](../decisions/1163-template-placeholders-in-the-index.md),
  [1164](../decisions/1164-template-quote-attribute-quick-fix.md),
  [1165](../decisions/1165-template-completion-and-fragment-hole-notes.md),
  [1169](../decisions/1169-typed-html-page.md),
  [1171](../decisions/1171-typed-html-json-data-blocks.md),
  [1172](../decisions/1172-typed-html-computed-csp.md).

  **Named follow-ons and limits.** Streaming HTML; `srcset`; placeholders in SVG, MathML and `style`;
  script placeholders other than JSON data; templates in package dependencies; and rich-text messages.
  Each is refused today, so it can be admitted later. `HtmlRewriter` was built separately under
  [#3519](https://github.com/bynk-lang/bynk/issues/3519), in `bynk.html.rewriter`.

  This track's doc, `design/tracks/typed-html.md`, is removed.

- **`durable-event-delivery.md`** — one compiler-owned queue and dead-letter queue per subscribing
  service, in place of the publisher's fan-out Durable Object
  ([#3898](https://github.com/bynk-lang/bynk/issues/3898)). Settled 26 November 2026; slices 0 to 8
  shipped by 2 December 2026. **Slice 0**: the ADRs
  ([#4608](https://github.com/bynk-lang/bynk/pull/4608)). **Slice 1**: edge-key rotation keeps the
  previous key ([#4526](https://github.com/bynk-lang/bynk/issues/4526)). **Slice 2**: reserved queue
  names ([#4615](https://github.com/bynk-lang/bynk/pull/4615)). **Slice 3**: size warnings, the
  subscriber's queue entry and provisioning ([#4628](https://github.com/bynk-lang/bynk/pull/4628),
  [#4658](https://github.com/bynk-lang/bynk/pull/4658),
  [#4674](https://github.com/bynk-lang/bynk/pull/4674)). **Slice 4**: the cut-over to queues
  ([#4703](https://github.com/bynk-lang/bynk/pull/4703),
  [#4710](https://github.com/bynk-lang/bynk/pull/4710)). **Slice 5**: the agent outbox
  ([#4727](https://github.com/bynk-lang/bynk/pull/4727),
  [#4734](https://github.com/bynk-lang/bynk/pull/4734),
  [#4755](https://github.com/bynk-lang/bynk/pull/4755)). **Slice 6**: filtering at the publisher
  ([#4790](https://github.com/bynk-lang/bynk/pull/4790)). **Slice 7**: subscriber delivery settings, and
  `bundle` retries ([#4793](https://github.com/bynk-lang/bynk/pull/4793)). **Slice 8**: the legacy route
  is removed ([#4885](https://github.com/bynk-lang/bynk/pull/4885)). The live cost check L9 is recorded
  in [#5075](https://github.com/bynk-lang/bynk/pull/5075). The decisions are in ADRs
  [1108](../decisions/1108-event-delivery-queue-per-subscriber.md),
  [1110](../decisions/1110-event-ordering-best-effort.md),
  [1111](../decisions/1111-event-queues-reserved-signed-deduplicated.md),
  [1159](../decisions/1159-event-publisher-queue-bindings.md),
  [1160](../decisions/1160-events-are-sent-to-the-subscribers-queues.md),
  [1167](../decisions/1167-the-agent-outbox-row-is-versioned-and-keyed-by-emission-time.md),
  [1174](../decisions/1174-an-agents-emissions-are-written-in-its-commit.md),
  [1196](../decisions/1196-outbox-agents-take-no-events-callback-on-workers.md),
  [1216](../decisions/1216-the-legacy-event-route-is-removed.md).

  **Named follow-ons and limits.** Opt-in ordering through an envelope `sequence`, and replay and
  backfill from an event log: both are on [#3545](https://github.com/bynk-lang/bynk/issues/3545).
  Deduplicating repeat webhook deliveries is envelope refinement's S7
  ([#918](https://github.com/bynk-lang/bynk/issues/918)). Agent alarms
  ([#3934](https://github.com/bynk-lang/bynk/issues/3934)) must share each Durable Object's single alarm
  with the outbox.

  This track's doc, `design/tracks/durable-event-delivery.md`, is removed.

- **`collection-length-refinements.md`** — `MinLength`, `MaxLength`, `Length` and `NonEmpty` on `List`,
  `Map`, `Set` and `Bytes` ([#3806](https://github.com/bynk-lang/bynk/issues/3806)). Settled 2 December
  2026; shipped on 2 and 3 December 2026. **Slice 0**: the ADRs
  ([#4854](https://github.com/bynk-lang/bynk/pull/4854)). **Slice 1**: the surface and the gate
  ([#4876](https://github.com/bynk-lang/bynk/pull/4876)). **Slice 2**: the type-level semantics
  ([#4912](https://github.com/bynk-lang/bynk/pull/4912)) and the runtime
  ([#4931](https://github.com/bynk-lang/bynk/pull/4931)). **Slice 3**: the contract surfaces
  ([#4936](https://github.com/bynk-lang/bynk/pull/4936)). **Slice 4**: stored state
  ([#4943](https://github.com/bynk-lang/bynk/pull/4943)). The gate lifted in
  [#4950](https://github.com/bynk-lang/bynk/pull/4950), and the grammar followed in
  [#4951](https://github.com/bynk-lang/bynk/pull/4951). **Slice 5**: `Bytes`
  ([#4955](https://github.com/bynk-lang/bynk/pull/4955)). **Slice 6**: the editor
  ([#4961](https://github.com/bynk-lang/bynk/pull/4961)). The decisions are in ADRs
  [1201](../decisions/1201-collection-length-predicates.md),
  [1202](../decisions/1202-collection-bounds-on-the-wire.md).

  **Named follow-ons and limits.** By design, a list literal is not counted against its bound at compile
  time; an over-bound collection in a record literal or an emitted event faults at run time. Not added:
  element predicates (`All(…)`), a default limit on boundary collections, a byte bound for a collection,
  and an alias with no predicate.

  This track's doc, `design/tracks/collection-length-refinements.md`, is removed.

- **`agent-onboarding.md`** — the toolchain teaches an AI agent that knows no Bynk
  ([#4990](https://github.com/bynk-lang/bynk/issues/4990)). Settled 3 December 2026; closed by the
  maintainer on 12 December 2026 after the second benchmark set. **S0**: the benchmark, its harness and
  a baseline ([#4998](https://github.com/bynk-lang/bynk/pull/4998),
  [#4999](https://github.com/bynk-lang/bynk/pull/4999)). **S1**: Book search that answers task questions
  ([#5001](https://github.com/bynk-lang/bynk/pull/5001)). **S2**: five diagnostic hints that name forms
  that compile ([#5002](https://github.com/bynk-lang/bynk/pull/5002)). **S3**: CI applies every negative
  fixture's fixes and requires that they compile ([#5305](https://github.com/bynk-lang/bynk/pull/5305)).
  **S4**: recipes and the alias table ([#5347](https://github.com/bynk-lang/bynk/pull/5347),
  [#5376](https://github.com/bynk-lang/bynk/pull/5376)). The search tiers are in ADR
  [1221](../decisions/1221-search-tiers-and-release-notes-excluded-by-default.md). The benchmark, in
  `bynk-tests/agent-onboarding/`, and the check on fixes outlive the track.

  **Named follow-ons and limits.** S5 to S8 were not built: a generated `AGENTS.md`, capability cards,
  "Coming from TypeScript" pairs and `bynk new --template`. The maintainer's closing decision was that
  any further gap gets its own issue. Six of the 16 benchmark runs were blocked by safeguards and not
  re-run, so three of the six tasks have no median.

  This track's doc, `design/tracks/agent-onboarding.md`, is removed.

- **`first-party-registry.md`** — the hosted registry that every organisation not routed elsewhere
  resolves on, written in Bynk; packaging's slice 4b
  ([#2308](https://github.com/bynk-lang/bynk/issues/2308)). Settled 22 October 2026
  ([#2309](https://github.com/bynk-lang/bynk/pull/2309)); all 22 sub-issues are closed. **Language and
  library prerequisites**: raw request bodies ([#2320](https://github.com/bynk-lang/bynk/issues/2320)),
  wasm behind an adapter ([#2321](https://github.com/bynk-lang/bynk/issues/2321)), raw caching
  ([#2335](https://github.com/bynk-lang/bynk/issues/2335)), external HTTP contracts
  ([#2341](https://github.com/bynk-lang/bynk/issues/2341)), `Oidc` claims
  ([#2380](https://github.com/bynk-lang/bynk/issues/2380)), `RawCreated`
  ([#2403](https://github.com/bynk-lang/bynk/issues/2403)) and `EdgeCache`
  ([#2414](https://github.com/bynk-lang/bynk/issues/2414)). **Protocol**: the conformance suite
  ([#2311](https://github.com/bynk-lang/bynk/issues/2311)), key delegation and revocation
  ([#2316](https://github.com/bynk-lang/bynk/issues/2316)) and withdrawn versions
  ([#2330](https://github.com/bynk-lang/bynk/issues/2330)). **Service**: the read path
  ([#2334](https://github.com/bynk-lang/bynk/issues/2334)), publishing
  ([#2336](https://github.com/bynk-lang/bynk/issues/2336)), accounts and organisations
  ([#2363](https://github.com/bynk-lang/bynk/issues/2363),
  [#2378](https://github.com/bynk-lang/bynk/issues/2378),
  [#2383](https://github.com/bynk-lang/bynk/issues/2383)), trusted publishing
  ([#2381](https://github.com/bynk-lang/bynk/issues/2381)), abuse limits, export and deploys
  ([#2390](https://github.com/bynk-lang/bynk/issues/2390),
  [#2391](https://github.com/bynk-lang/bynk/issues/2391),
  [#2392](https://github.com/bynk-lang/bynk/issues/2392)) and operator takedowns
  ([#2397](https://github.com/bynk-lang/bynk/issues/2397)). **Extraction** to `bynk-lang/registry`
  ([#2415](https://github.com/bynk-lang/bynk/issues/2415)). **Go-live**
  ([#2413](https://github.com/bynk-lang/bynk/issues/2413),
  [#5323](https://github.com/bynk-lang/bynk/issues/5323)): `FIRST_PARTY` holds
  `https://registry.bynk-lang.dev/` and its root key from `v1.0.0-rc.1`. The decisions are in ADRs
  [0579](../decisions/0579-registry-conformance-suite.md),
  [0580](../decisions/0580-idempotent-publish-retry.md),
  [0582](../decisions/0582-registry-key-delegation-and-revocation.md),
  [0586](../decisions/0586-raw-http-request-bodies.md),
  [0590](../decisions/0590-caching-raw-responses.md),
  [0591](../decisions/0591-first-party-registry-architecture.md),
  [0593](../decisions/0593-withdrawn-versions.md), [0595](../decisions/0595-http-external-contract.md),
  [0597](../decisions/0597-registry-service-r2.md), [0599](../decisions/0599-registry-service-r3.md),
  [0610](../decisions/0610-raw-created.md), [1213](../decisions/1213-first-party-registry-go-live.md).

  **Named follow-ons and limits.** A web front end was a non-goal for launch. It and its browser sign-in
  are now tracked in `bynk-lang/registry` (its issues 35, 36 and 55). Also left out: download counts,
  semver checks at publish, mirrors run by Bynk, and sign-in providers beyond GitHub.

  This track's doc, `design/tracks/first-party-registry.md`, is removed.

- **`back-half-paydown.md`** — a feature freeze to pay down the code generator, driver and deploy debt
  ([#3676](https://github.com/bynk-lang/bynk/issues/3676)). Settled 17 November 2026 on the
  [back-half debt review](../reviews/2026-11-17-back-half-debt-review.md): the back half had tripled to
  about 110k production lines in seven weeks and the debt gauges had drifted. Feature work paused from
  v0.639.1 ([ADR 0876](../decisions/0876-back-half-feature-freeze.md)) until Phase 1 finished on
  23 November 2026 ([#4119](https://github.com/bynk-lang/bynk/pull/4119)). The spine lists every slice
  with its issue and pull request. What shipped:

  - **Phase 0, the gauges** (P0.1 to P0.5). The growth probes became ratchets: a fall is free, and a rise
    needs its ceiling raised in the same change. P0.6 was folded into 1B.3.
  - **Phase 1A, tree-native lowering.** The lowering builds `bynk_ts` nodes and the text bridge is
    deleted. A generated module's imports come from its tree. `bynk-emit` has no wildcard enum arm.
  - **Phase 1B, composition and test generation.** One `ComposePlan` serves both build targets, test
    generation lives in `bynk-emit::testgen`, and the test runtime is first-party runtime code.
  - **Phase 1C, one binding model.** `WorkerBindings` is shared by the emitter, the driver and the CLI.
  - **Phase 1D, deploy.** A `ResourceKind` per resource, an apply step that executes its `Plan`, one typed
    Cloudflare client, and account resources over REST (1D.4, after the freeze).
  - **Phase 2, module size.** No back-half file is over 2,000 production lines, held by a ratchet.
  - **Phase 3, tests.** `bynk-check`'s own coverage rose from 24.9% to 60.8% (3.1, and the
    [21 December review](../reviews/2026-12-21-unit-test-coverage-review.md) of 3.2), 24 negative
    fixtures gave way to unit tests (3.3), each product crate has a unit-test floor (3.4), and the
    printer's tests are split by concern (2.6c)
    ([#5571](https://github.com/bynk-lang/bynk/pull/5571),
    [#5580](https://github.com/bynk-lang/bynk/pull/5580)). `bynk-driver` and `bynk` refuse wildcard enum
    arms too ([#5584](https://github.com/bynk-lang/bynk/pull/5584)).

  **Closed with one exit target missed.** `ts_writes`, the count of text-writing calls in the code
  generator, was to fall to 20% of its 1,502 baseline, about 300. It reads 516. On 21 December 2026 the
  maintainer ruled that the track closes there: the ratchet stops the count rising, and the rest is not
  worth the risk to emitted output before 1.0. Every other exit row is met. The one deliberate `any` in
  the lowering, a generic method's unnameable receiver type argument, was reviewed and is kept, for the
  reason its function records (`unnameable_receiver_type_arg`).

  **Named follow-ons.** The remaining `ts_writes`. A project harness inside `bynk-emit`, so that the
  node-level tests in `bynk-tests` can move into the crate they test. The direction the doc recorded for
  later: first-party bindings that carry their own resource kind, a bundling step that Bynk owns,
  Miniflare for `bynk dev`, and script upload over REST.

  This track's doc, `design/tracks/back-half-paydown.md`, is removed. Comments that name its slices
  (`1A.37b`, `1D.3` and so on) refer to the phases above.

- **`release-versioning-and-compatibility.md`** — the release and compatibility machinery behind the
  1.0 promise ([#5564](https://github.com/bynk-lang/bynk/issues/5564)). Settled 12 December 2026, on
  five directions the maintainer gave after the post-1.0 process review: public versions move only at
  releases; release from `main` at least every two weeks; a candidate only for a minor that touches
  promised surface; reserve an `edition` key; at most three tracks in build. What shipped, all before
  1.0.0 was tagged on 24 December 2026:

  - **S3, the `edition` key** in `[project]` and `[package]`
    ([#5567](https://github.com/bynk-lang/bynk/pull/5567),
    [ADR 1266](../decisions/1266-manifest-edition-key.md)). It does nothing in 1.x. It is reserved so
    that a later change to Foundations can be opted into by project.
  - **S2, `surface:` in pending files** ([#5582](https://github.com/bynk-lang/bynk/pull/5582),
    [ADR 1268](../decisions/1268-declared-surface.md)): each change names the part of the promise it
    touches, and `check-pending` refuses a break that 1.x does not allow.
  - **S4, the compatibility corpus** ([#5583](https://github.com/bynk-lang/bynk/pull/5583),
    [ADR 1269](../decisions/1269-frozen-compatibility-corpus.md)): programs and stored state frozen at
    1.0.0, which every pull request must keep working. It was taken again for the 1.0.0 cut
    ([#5609](https://github.com/bynk-lang/bynk/pull/5609)) and only shop's version pin and commit
    differed, so the copy stands.
  - **S1, versions assigned at releases** ([#5586](https://github.com/bynk-lang/bynk/pull/5586),
    [ADR 1271](../decisions/1271-versions-are-assigned-at-releases.md)): the stamp no longer moves the
    version, `main` reads as a development build, and `cargo xtask release-version` picks the number.
  - **S5, the process docs** ([#5587](https://github.com/bynk-lang/bynk/pull/5587)): Parts 1 and 4 of
    the [release discipline](../bynk-release-discipline.md), and the limit of three tracks in build in
    the [tracks README](../tracks/README.md).

  **One decision overtaken.** The 1.0 edition was to be named for the year 1.0.0 shipped, and was
  written as `"2027"` when the candidates were expected to run into February. 1.0.0 shipped in 2026.
  The maintainer kept `"2027"` on 24 December 2026: it is a label, and changing it would break every
  manifest that declares it.

  **Carried on elsewhere.** The one-action release is the [CI/CD redesign](../tracks/ci-cd-redesign.md)'s
  ([#4824](https://github.com/bynk-lang/bynk/issues/4824)). Taking a corpus snapshot of only what
  became stable is needed before the first gated feature is promoted
  ([`bynk-tests/compat/README.md`](../../bynk-tests/compat/README.md)).

  This track's doc, `design/tracks/release-versioning-and-compatibility.md`, is removed. Comments that
  name its decisions (`D2`, `D3`) refer to the ADRs above.

- **`feature-gates-and-stabilisation.md`** — every new language feature and library item starts behind an
  `[unstable] allow` gate, and the 1.x promise attaches by a decision of its own
  ([#5620](https://github.com/bynk-lang/bynk/issues/5620)). It took proposals 4 and 5 of the post-1.0 process review. Settled
  24 December 2026 ([#5615](https://github.com/bynk-lang/bynk/pull/5615)), when the maintainer accepted all ten recommendations, and finished on
  26 December 2026. New features were held until S2 merged. What shipped:

  - **S0** ([#5619](https://github.com/bynk-lang/bynk/pull/5619)): inbound email behind `bynk.email`
    ([ADR 1273](../decisions/1273-inbound-email-is-gated.md)).
  - **S1** ([#5623](https://github.com/bynk-lang/bynk/pull/5623)): a type that only experimental items use shares their gate, and the registry
    remembers closed gates, so promoting a feature breaks no build
    ([ADR 1274](../decisions/1274-experimental-types-share-their-gate.md)).
  - **S2** ([#5627](https://github.com/bynk-lang/bynk/pull/5627)): `design/surface.txt`, and the `ungated:` and `stabilises:` keys that
    `check-pending` holds a change to ([ADR 1275](../decisions/1275-new-surface-is-gated-by-default.md)).
  - **S3** ([#5630](https://github.com/bynk-lang/bynk/pull/5630)): seven stage labels, the issue templates, and the steps of
    [stabilisation](../proposals/README.md#stabilisation).
  - **S4** ([#5633](https://github.com/bynk-lang/bynk/pull/5633)): a package's gates are reported once, at the project's own `[dependencies]`
    entry, and by `bynk add` and `bynk publish`.
  - **S5** ([packages#13](https://github.com/bynk-lang/packages/pull/13), [#5635](https://github.com/bynk-lang/bynk/pull/5635)): a package's page on the registry's site names its gates.

  **What outlives it.** The open gates and their review dates are on
  [#5636](https://github.com/bynk-lang/bynk/issues/5636), which each release checks. No feature has been promoted yet.

  **Named follow-on.** Before the first promotion, `cargo xtask compat snapshot` has to learn to take only
  the programs whose surface is newly stable ([`bynk-tests/compat/README.md`](../../bynk-tests/compat/README.md)).

  This track's doc, `design/tracks/feature-gates-and-stabilisation.md`, is removed.
