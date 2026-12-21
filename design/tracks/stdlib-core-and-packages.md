# The standard library: a bundled core and independent packages

- **Status:** Settled (11 December 2026, §4); re-settling for slice 3a's findings (§4 Q10), in effect when #5350 is accepted. Spine: [#5340](https://github.com/bynk-lang/bynk/issues/5340). Slice proposals: S1 #5349, S3a #5350, S5 #5351.
- **Theme:** Split the standard library into two tiers:
  - **the core:** ships with the toolchain, and is the only library code the compiler may name;
  - **packages:** versioned on their own and distributed through the registry.

  At the same time, move derivable logic the emitter prints today as TypeScript into Bynk source
  in the core, so that developers can read it.
- **Realises:**
  - ADR 0034 ("everything derivable is ordinary Bynk");
  - ADR 0465 D2 ("an item is L0 only if it cannot be written in Bynk over the existing kernel");
  - packaging track D9 and slice 7 (the first-party lift to the registry), which this track
    sharpens into a boundary.
- **Governing records:** ADR 0034, 0048, 0116, 0463, 0465, 0468, 0925 (prelude types);
  [`packaging.md`](packaging.md) D2, D9, D10 and slices 5 and 7;
  the first-party registry track's R6.2 ([`retired-tracks.md`](../archive/retired-tracks.md)).

## 1. The theme

### 1.1 The problem

The rule that "everything derivable is Bynk" has been running backwards.

- ADR 0048 made the `Option`/`Result` combinators compiler code, and named the cost: they "are
  compiler code, not dogfooded Bynk".
- ADR 0116 and ADR 0934 moved the `bynk.list`, `bynk.map`, `bynk.set` and `bynk.string`
  functions into the kernel. Those commons are now deprecated one-line wrappers.
- The Bynk-written library is about 1,700 lines in `lib/core`.
- Most everyday behaviour is Rust that prints TypeScript, plus hand-written helpers in
  `bynk-emit/runtime/src/`.

That has three costs:

1. **Nobody can read it.** A developer who wants to know what `o.getOrElse(d)`, `s.lines()` or
   `a.union(b)` does has no Bynk to read. The parts that *are* Bynk are hidden too: the editor
   cannot open a first-party unit ("A first-party unit has no document to point at",
   `bynk-lsp/src/lib.rs:7445`; first-party `uses` get no document link, `:4336`).
2. **It drifts.** Logic printed from several places diverges. For example, refinement-violation
   messages are built in `bynk-ts/src/predicate.rs` and spliced in at six or more emitter sites.
   `bynk-check/src/json_schema.rs:754` already prints `` must match `re` `` where the codec
   prints `must match /re/`.
3. **It is hard to optimise.** Logic that is an inline TypeScript expression (an IIFE) at every
   call site can't be given a faster implementation without changing the compiler.

### 1.2 The end state

**The core is bundled with the toolchain and released in lockstep.**
- It holds:
  - the L0 declarations;
  - every L1 commons the compiler names, and the shared domain vocabulary such as `Url`;
  - the `bynk` surface (L2).
- It is the only library code the compiler may name.
- Logic that is derivable but compiler-printed today becomes Bynk source in the core. The
  emitter lowers a kernel method to a call to it, as templates already call `bynk.html`'s
  `escapeText` (`bynk-emit/src/emitter/templates.rs:124`).
- Developers can read every core source from the editor and the book.

**Packages are separately versioned units the compiler never names**, distributed through the
registry under the reserved `bynk` org (`bynk.range`, `bynk.crypto`, and `bynk.cloudflare`
per packaging D10).
- A package may back a pure function with a platform binding for speed. A Bynk reference body
  keeps it honest.
- Unit names do not change (packaging D2, standard-library P-3). `uses bynk.crypto` keeps working.

**The runtime and the bindings stay vendored** (packaging D9): `@bynk/runtime` is not a package.

### 1.3 Why a track (the ADR 0076 trigger)

- **It spans many increments.** The boundary ADRs, then the editor work, a slice per family of
  moved logic, the manifest field, binding-backed functions, and the lift itself.
- **The surface was not settled.** It was open where the core boundary falls, whether the core
  may declare methods on built-in types, how built-ins are declared, and how a package states the
  toolchain it needs. §4 records the rulings. The exact shape of a binding-backed pure function
  (§3.4) is left to slice 6's own proposal.
- **It touches a trust boundary.** Package bindings are TypeScript running in a user's Worker,
  and the first-party packages would be signed by the registry's root.

## 2. What's already true

- **The sources are data.** `bynk-std` (ADR 0463) embeds every first-party `.bynk` source and
  binding. `UNITS` (`bynk-std/src/lib.rs`, ADR 0465 D4) lists 16 units, each with its kind,
  binding, permanent `id_block` and stability.
- **Units are injected, not resolved as packages.** `bynk-check` injects a unit when a project
  `uses` or `consumes` it, and follows the unit's own edges (ADR 0465 D5). Prelude types
  (`PRELUDE_TYPES`, `bynk-std/src/lib.rs:354`; `bynk-check/src/implicit_uses.rs`) inject
  `bynk.ordering`, `bynk.validation` and `bynk.decode` when a spelling such as `.compare` or
  `.rule` needs them.
- **The compiler already names library code.**
  - Templates and `html"…"` fragments call `escapeText`/`escapeAttr` (`templates.rs:124`,
    `lower/html_literal.rs:73`).
  - Message rendering calls `bynk.locale`'s `renderArg`.
  - Kernel methods return prelude types.
  - ADR 0465 D7 keeps named special cases: the `bynk` unit, Secrets, Locale bundles and KV.
- **A commons can't declare methods on built-in types.** The error is
  `bynk.resolve.method_unknown_type`, "methods can only be declared on types defined in the same
  commons" (`bynk-check/src/resolver.rs:944`).
- **The package machinery exists.** Manifest dependencies, path and git sources, `bynk.lock`, the
  registry protocol, `bynk publish` and adapter npm approval are all done (packaging slices 1–5).
- **The hosted registry is not live.** `FIRST_PARTY` is `None` (`bynk-project/src/lock.rs:28`)
  until R6.2. Tests can set `BYNK_TEST_FIRST_PARTY`.
- **The first-party lift is gated.** Packaging D9 says "ambient and stdlib publish after the ABI
  freeze"; slice 7 is "gated on the ABI freeze (≈1.0)".
- **No manifest field states a minimum toolchain.** `bynk-project/src/manifest.rs` has none.
  The registry-side half exists, unused: every index line has a signed `toolchain` field
  (`bynk-registry-core/src/protocol.rs:266-267`), and selection already skips a version that needs
  a newer `bynk` (`bynk/src/registry/select.rs:57-62`). Nothing fills the field in: the reference
  registry writes `toolchain: None` (`bynk/src/registry/commands.rs:189`).
- **Rough coupling today.** The count of `bynk-check`/`bynk-emit` source files that name each unit
  or its constant:
  - none for `bynk.url`, `bynk.range` and `bynk.validation` (the last is reached through the
    prelude table);
  - a few for `bynk.locale`, `bynk.crypto`, `bynk.testing`, `bynk.decode`, `bynk.ordering`,
    `bynk.html`, and the deprecated `list`, `map`, `set` and `string`.

## 3. The proposed shape

### 3.1 The tiers

| Tier | Units (proposed) | Versioned | The compiler may name it | Bindings |
|---|---|---|---|---|
| **Core** | `bynk` (L2 surface); `bynk.ordering`, `bynk.validation`, `bynk.decode`, `bynk.url`, `bynk.html`, `bynk.locale`, `bynk.locale.types`, `bynk.testing`; new core units holding the moved kernel bodies (§3.2) | With the toolchain | Yes | `bynk`'s per-platform bindings (vendored) |
| **Packages** | `bynk.range`, `bynk.crypto`, `bynk.cloudflare` (D10); future growth | Semver, on its own | No, only through markers the package declares in its own source (Q9); enforced by a structural test | Allowed, subject to approval (packaging slice 5) and §3.4 |
| **Retired** | `bynk.list`, `bynk.map`, `bynk.set`, `bynk.string` (deprecated wrappers) | Removed before 1.0 (Q6) | Until slice 4 removes them; the structural test allows this tier until then | None |

**What puts a unit in the core.** The test is prescriptive: what the compiler *must* name, not
what it happens to name today. Either of two reasons:
- The compiler must name it: emitted code calls it, or kernel methods return its types.
  Anything else the compiler names today (`bynk.crypto`, `bynk.cloudflare`) is debt that slices
  7a and 7b remove (Q9), not a reason to be core.
- Its types routinely cross package boundaries in ordinary services (Q2). `Url` is in the core
  on this ground alone: no compiler source file names `bynk.url` today, but URLs are fundamental to the HTTP
  services Bynk builds, and a pinned package version would split that vocabulary between
  programs.

**Rule: the core never depends on a package.** The split meets it as it stands: `bynk.html`
`uses bynk.url` for `Href.fromUrl`, and both are core.

### 3.2 Moving printed logic into the core

The order follows the earlier survey: exact derivations that stay O(n) come first. A family moves
only if its Bynk body is exact (the same results, faults and evaluation order) and benchmarks
show no regression on the paths it is called from. The one allowance is human-readable message
text (Q10): a slice may normalise it if its proposal lists every change and the release note
carries them.

| Family | Today | In the core |
|---|---|---|
| Refinement-violation messages | Rust strings, pre-escaped, at about ten emitter sites (`predicate.rs:77–450`); 831 literals across 411 golden files | `ValidationRule.message(subject)` in `bynk.validation`, called only on the failure path; `rule` is already emitted as data (`predicate_rule.rs:61`). See Q10 |
| `Set` algebra | `runtime/keys.ts:323–359` | Over `toList`, `Set.of` and `contains`. `kernel_op.rs:155` already says these "are the `bynk.set` commons" |
| `Map` `getOrElse`/`filter`/`mapValues`/`fold` | `kernel_collections.rs:61–102`, `keys.ts:296–321` | Over `entries`, `Map.of` and `get` |
| `List` `sequenceAll`/`sequenceTry`, `filterMap`, `count`, `zipWith`, `join(other, on, into)` | Inline blocks and IIFEs in `lower_list*.rs` | `filterMap`, `flatMap` and `match` |
| `Option`/`Result` combinators; `Effect[Result]` `mapOk` and the rest | About 400 lines in `kernel_container.rs:99–410` and `kernel.rs:440–541` | Two-arm `match`es, written as methods (Q3) |
| `Duration.toString`/`toIso`, `String.lines`/`padStart`/`padEnd`, `__bynkJsonForHtml` | `runtime/time.ts`, `text.ts`, `html.ts` | Integer arithmetic and string kernels |

**Out of scope as irreducible:**
- native array and string methods;
- regex;
- UTF-8 and `Bytes`;
- `Decimal`;
- the keyed-collection machinery (`groupBy`, `distinctBy`, `joinOn`): Bynk would be
  asymptotically slower, and key equality differs for NaN and `-0`;
- `sortWith`, and `sort`, `min` and `max` over it: an `Ordering` per comparison would cost the
  fast `<` path;
- concurrency.

### 3.3 Readable sources

- **Go to definition** and document links open a first-party unit's source as a read-only
  document. The source is either a virtual document or a copy written to the toolchain cache.
  Hover links to it.
- **Built-in declarations.** Every irreducible kernel method gets an `@builtin` declaration in a
  core source: a signature and a doc comment, with no body (Q4). The whole surface then reads in
  one place.
- **The book** renders each core unit's source next to its reference page, as worked examples of
  idiomatic Bynk.

### 3.4 Binding-backed pure functions in packages

A package function may carry a binding that the emitter calls instead of its Bynk body:

- It must meet ADR 0465 D2's purity rule: synchronous on every platform, with no third-party
  code.
- The Bynk body stays the **reference**. A conformance property test runs both on generated
  inputs, and any disagreement fails the package's tests.
- A first-party binding is reviewed like any other adapter binding. A third-party one goes
  through `bynk approve` (packaging slice 5).
- The core gets no such bindings at first. Its speed is the emitter's concern, so the emitter
  may keep an inline fast path where benchmarks justify it.

## 4. Decisions (settled with the maintainer, 11 December 2026)

Q1–Q8 were settled together before the settling PR opened, each on the recommended option. Q9
was raised by review of the settling PR and settled with the maintainer later the same day, also
on the recommended option. Q10 re-settles direction after slice 3a's research (#5350): it records
what that slice found, and its points take effect when #5350 is accepted.

**Q1. The ABI-freeze gate stands for publishing.** Packaging D9 is unchanged: no first-party
package publishes before the ABI freeze and the registry's go-live (R6.2). Everything else in
this track (the core, readability, and packaging readiness) starts now.
- The gate is narrower than its name suggests. The emit ABI (ADR 0310 D1) is the four shapes
  bindings depend on, so a pure-Bynk package is not bound by it. Splitting the gate was rejected
  because it buys little: `bynk.range` is the only pure-Bynk package.

**Q2. The core test.** A unit is core if either holds:
- the compiler *must* name it, because emitted code calls it or kernel methods return its
  types. Today's naming of `bynk.crypto` and `bynk.cloudflare` doesn't count: it is debt for
  slices 7a and 7b (Q9); or
- its types routinely cross package boundaries in ordinary services.

`bynk.url` is core on the second ground (the maintainer's ruling). `bynk.range` stays a package:
it only consumes core types.

**Q3. Core units may declare methods on built-in types; no other unit may.**
- A unit flagged core in `UNITS` may write `fn Option.getOrElse(self, …)`.
- Everywhere else, `bynk.resolve.method_unknown_type` stands unchanged.
- The privilege keys on the embedded `bynk-std` unit, found by its reserved first-party file id,
  never on a `bynk.*` name. Path and git dependencies don't pass through the registry's `bynk`
  org reservation, so a name alone could be spoofed. The precedent is `is_crypto_key_type`
  (`bynk-check/src/context_checks.rs`), which already matches by `firstparty_file_id`.
- Precedent: Elm, where only `elm/*` packages may hold kernel code.
- The Q3 ADR must also settle how these methods reach a program that never `uses` the core unit
  that declares them. `o.getOrElse(d)` has to keep working with no `uses`, so it needs an
  injection rule like the `PRELUDE_TYPES` spelling table (§2). The ADR also says how such a
  method relates to the kernel-table entry the emitter lowers from (§3.2). Slice 3d depends on
  both.
- Slice 3a lands the first compiler-driven injection, of `bynk.validation` (Q10). The Q3 ADR
  generalises that rule rather than inventing a second one.

**Q4. Irreducible built-ins are declared in source with `@builtin`.**
- A bodiless, documented declaration in a core unit, for example
  `@builtin fn String.length(self) -> Int`. It follows two existing patterns: annotations
  (`@indexed`, `@hidden`) and bodiless capability operations in adapters.
- A drift test holds the declarations and the kernel table to each other in both directions.
- The core becomes the single readable statement of the built-in surface. This needs a grammar
  change and its own ADR.

**Q5. A package states a minimum toolchain, and nothing more.**
- `[package]` gains a minimum `bynk` version, checked at resolution with its own diagnostic.
- It catches a toolchain that is too *old*: the package fails with a named diagnostic, not a
  `method_not_found`.
- A toolchain that is too *new* is not covered. Q1 gates only first-party packages; third-party
  packages can publish now, through `bynk publish` or a private registry. Before 1.0, a newer
  toolchain may break such a package's source, as it may break any pre-1.0 source, including
  through slices 3–4 of this track. The package then fails with the ordinary compile error, and
  ADR 0117's deprecation warnings are the notice. That is accepted pre-1.0.
- From 1.0, Foundations stability keeps a package's source compiling, so a minimum is enough. An
  upper bound can still be added later as a new optional key without breaking anything.

**Q6. The deprecated wrapper commons are removed before 1.0.**
- `bynk.list`, `bynk.map`, `bynk.set` and `bynk.string` go after their deprecation window, in a
  slice of their own.
- ADR 0468's tiers are 1.0 promises, and ADR 0117 defines a deprecation as warned and then
  removed. Each wrapper already carries a machine-applicable fix.

**Q7. Stability stays per item.**
- `[unstable] allow` works on individual items, as ADR 0468 D3 has it.
- A package's semver covers only its stable surface. An experimental item may change in any
  release.

**Q8. Each slice proves its behaviour and its cost.**
- Golden output may change in a slice that moves a family.
- Behaviour fixtures prove the runtime behaviour is identical.
- The slice reports emitted-size and benchmark deltas, and a regression blocks it.

**Q9. The compiler treats a package specially only through markers the package declares.**
Raised in review of the settling PR
([#5341, review thread](https://github.com/bynk-lang/bynk/pull/5341#discussion_r4884061037))
and settled with the maintainer the same day. The compiler already has built-in knowledge of two
planned packages: it hard-codes `bynk.crypto`'s key types as never `Codable` (`CRYPTO_KEY_TYPES`,
`bynk-std/src/lib.rs:525`, read through `is_crypto_key_type` in
`bynk-check/src/context_checks.rs`), and it names `bynk.cloudflare` in 23 `bynk-check` and
`bynk-emit` source files.
- Emitted code may call only core Bynk.
- The checker may give a package item special treatment only through a marker declared in the
  package's own source. An example is an annotation making a type not `Codable`. It never names
  an item or unit.
- A package version and the compiler then can't disagree about what a type means, because the
  meaning travels with the package.
- `bynk.crypto` moves onto markers first (slice 7a), then `bynk.cloudflare` (slice 7b).
- Rejected alternatives:
  - moving both into the core, which overturns packaging D10 and puts the units most likely to
    want binding-backed speed back in lockstep with the toolchain;
  - exempting L3 adapters from the rule.
- The vocabulary of markers is for the ADR.

**Q10. Slice 3a's findings (re-settling, 11 December 2026; in effect when #5350 is accepted).** Researching slice 3a's proposal
(#5350) found three things the track had assumed away:
- **The message is part of the wire contract.** `wireRefusal` sends
  `violation: { field, message, rule }` (`bynk-emit/runtime/src/boundary.ts:73-78`), and OpenAPI
  marks `message` required.
- **`ValidationRule` can't reproduce every message on its own.**
  - Float and Duration bounds reach the runtime as values, so their source spelling (`1.50`,
    `60.seconds`) is lost.
  - Length rules don't say whether they count text, elements, entries or octets.
  - `WellFormed` carries nothing.
- **Nothing injects `bynk.validation` where its function is called.** The emitted rule is a plain
  tagged literal precisely so that it needs no import (`bynk-ts/src/predicate_rule.rs:7-9`).
  `implicit_uses.rs` injects the unit only when the source spells `.rule`.

The direction, as proposed in #5350 (acceptance of that issue is the sign-off):
- **The exactness rule (§3.2) allows one exception:** human-readable message text may be
  normalised. Each change must be listed in its slice's proposal and in the release note.
  Results, faults, evaluation order and machine-readable data (`rule`) stay exact.
- **Information the rule lacks comes from an emitter-supplied argument**
  (`ValidationRule.message(subject: Subject)`), never from new fields on a Stable type.
- **A unit whose emission calls a core function gets that unit injected by the compiler.**
  Slice 3a is the first case. The Q3 ADR's injection rule generalises it.
- **Compile-time surfaces keep a single Rust renderer**, pinned to the Bynk method by an agreement
  test, because they cannot run Bynk.

## 5. Candidate slice decomposition

| Slice | Content | Gate |
|---|---|---|
| 0 | Front-loaded ADRs (§6), and the structural test that the compiler names only core units. Its allow-list starts with the retired tier (removed by slice 4) and `bynk.crypto` and `bynk.cloudflare` (removed by slices 7a and 7b), and may only shrink | Track settled |
| 1 | Readable sources ([#5349](https://github.com/bynk-lang/bynk/issues/5349)): first-party go-to-definition, document links and hover links, through read-only files under the toolchain cache; generated Book pages. Amends ADR 0057 and ADR 0095 for definition and links only. The web extension and the playground are a follow-up | None |
| 2 | Core units flagged in `UNITS`; methods on built-in types for core units (Q3); built-in declarations (Q4) | Slice 0 |
| 3a | Refinement messages as `ValidationRule.message(subject)` ([#5350](https://github.com/bynk-lang/bynk/issues/5350)). `ValidationRule` is declared in `bynk.validation`, so the method needs no Q3. It brings the first compiler-driven injection (Q10). The compile-time surfaces (JSON Schema prose, the LSP refined-type panel) keep one Rust renderer, pinned to the Bynk method by an agreement test. The codec's form (`must match /re/`) is canonical, because it is what a caller sees | None |
| 3b | `Set` and `Map` algebra | Slice 2 |
| 3c | `List` helpers (`sequenceAll`, `sequenceTry`, `filterMap`, `count`, `zipWith`, `join`) | Slice 2 |
| 3d | `Option`, `Result` and `Effect[Result]` combinators | Slice 2 (Q3) |
| 3e | `Duration` text, `lines`, padding, `jsonForHtml` | Slice 2 |
| 4 | Remove the deprecated wrapper commons (Q6) | Their deprecation window |
| 5 | Minimum toolchain version in `[package]` (Q5; [#5351](https://github.com/bynk-lang/bynk/issues/5351)): the `toolchain` key, written into the existing index field, and checked in the dependency graph for every source kind | None |
| 6 | Binding-backed pure functions with a reference body and a conformance test (§3.4) | Slice 5 |
| 7a | Declared markers (Q9) for `bynk.crypto`: its key types say in source that they are not `Codable`, and the hard-coded `CRYPTO_KEY_TYPES` goes | Slice 0 |
| 7b | Declared markers for `bynk.cloudflare`: the compiler's knowledge of KV, D1 and the Worker bindings (23 source files today) moves behind markers. Large; may split further when cut | Slice 7a |
| 7c | Package trial: `bynk.range` and `bynk.crypto` resolved as packages from a test registry (`BYNK_TEST_FIRST_PARTY`) | Slices 5 and 7a |
| 8 | The lift (packaging slice 7): publish under the `bynk` org, and stop embedding package-tier units | ABI freeze (Q1), R6.2, slices 7b and 7c |

Slices 1, 3a and 5 have value on their own and can go first.

## 6. Front-loaded ADR candidates

- **The core/packages boundary:** the tiers, the rule that the compiler names only the core, and
  the rule that the core never depends on a package.
- **Methods on built-in types for core units only** (Q3).
- **The minimum toolchain version** in `[package]` (Q5).
- **Declared markers** (Q9): the rule that emitted code calls only the core, and that the checker
  treats a package item specially only through a marker the package declares.
- **`@builtin` declarations in source** (Q4): the grammar, and the drift test against the kernel table.
- **Binding-backed pure functions** (§3.4): the purity rule, the reference body and the
  conformance requirement.

## 7. Threat model

- **The assets:**
  - users' Workers, which run package bindings;
  - the trust users place in the `bynk` org's signatures.
- **The adversaries:**
  - a compromised or malicious package publisher;
  - a substituted archive;
  - a path or git dependency that names its units `bynk.*` to claim the core's privileges (Q3).
    The privilege keys on the embedded unit's file id, never on the name.
- **Where verification happens:**
  - the registry's signed index and the lock's sha256 (packaging D5, D12);
  - adapter-binding approval per `(package, range)` (packaging slice 5);
  - the reference-body conformance test (§3.4), which catches a binding that disagrees with its
    declared meaning, though not a malicious one.
- **The core is unchanged.** It stays inside the toolchain binary, so this track adds no new
  trust boundary there.

## 8. Risks

- **Moved logic gets slower.** For example, an `Ordering` is allocated per comparison, and a fold
  can't stop early.
  - Mitigation: a family moves only if it is exact and benchmarks show no regression.
  - The emitter may keep an inline fast path.
  - `sort`, `min` and `max` are deliberately excluded.
- **Golden churn.** Mitigation: one family per slice, with behaviour fixtures as the proof (Q8).
- **The core boundary erodes.** New compiler code reaches for a package. Mitigation: the
  structural test from slice 0.
- **Generated code gains imports.** It now imports core functions. Mitigation: core units are
  already injected and emitted through the commons barrel. Measure output size per slice.
