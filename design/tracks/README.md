# Feature tracks

Persistent design docs for **far-reaching, multi-increment language features** —
the artefact introduced by [ADR 0076](../decisions/0076-feature-track-posture.md),
run GitHub-native per [ADR 0167](../decisions/0167-feature-tracks-run-github-native.md):
the track's *state* lives on the tracker (a spine issue, its sub-issues, PR draft
status); the committed doc here carries the *design*.

A feature track applies when a feature has two or more of: it spans several
increments, its surface is not yet settled, or it is a security/safety boundary.
For everything else, the standard single-increment
[proposal](../proposals/README.md) still applies.

## What a track doc is — and isn't

- **Persistent, not transient.** Unlike a proposal (an issue closed by the PR
  that implements it), a track doc lives for the whole feature: it is the living
  map the per-slice proposals are cut from, updated as each slice lands, retired
  only when the theme completes.
- **A realisation of the design notes, not a replacement.** It sharpens the
  conceptual commitment in `../bynk-design-notes.md` into a concrete surface,
  an internal architecture, a security/threat model, and an ordered slice
  decomposition. The design notes stay the north star.
- **Not a build authorisation.** Merging a track doc settles *direction*. Each
  slice is still an ordinary [increment proposal](../proposals/README.md) —
  an issue citing this doc and the foundational ADRs; *accepting that proposal*
  (label `accepted`) is the approval to build.

A track whose theme is one phase of a longer programme names its **trajectory
document** ([`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md)
is the first) as its theme, rather than a design-notes section. The trajectory
holds the endpoint and the phase ordering; the track holds the *method* for its
own phases. Both are living documents, but only the track retires when its
slices land.

## Lifecycle

1. **Propose.** Open a **track issue** from the
   [feature-track template](../../.github/ISSUE_TEMPLATE/feature-track.md)
   (label `track`): the theme, the ADR 0076 trigger check, the open design
   questions, and the candidate slice decomposition. This issue is the track's
   **spine** — it stays open for the track's whole life, collects the slice
   proposals as **sub-issues** (GitHub's progress bar is the live slice
   status), and is closed only at retirement.
2. **Settle.** Open a **draft PR** adding `tracks/<slug>.md`, referencing the
   spine (*"Part of #\<n\>"* — never `Closes`, which would kill the spine at
   adoption). The PR's draft status *is* the settling phase: close the open
   design questions (investigation + prior art) under line-anchored review,
   and identify the load-bearing, hard-to-reverse **ADRs to land up front**.
   Marking the PR **ready for review** asserts the questions are closed;
   **merging it settles direction** — it is not a build authorisation. (If a
   settling PR is marked ready and merged without that assertion actually
   being tested under review, the track's real phase stays **Settling** past
   the merge until a follow-up re-settling PR — step 4 — closes the doc's
   open questions for real.)
3. **Slice.** Cut each increment as an ordinary
   [increment proposal](../proposals/README.md), opened as a **sub-issue of
   the spine** and citing the doc and the foundational ADRs; `accepted` on
   that sub-issue is the approval to build, and the implementing PR closes it.
   Marking the slice done in the doc (and on the spine's checklist) rides the
   implementing PR — a routine update needing no ceremony of its own.
4. **Re-settle when direction changes.** A *substantive* change of direction
   after adoption — a surface decision reversed, a slice re-scoped away, a new
   phase — gets its own small reviewed PR against the doc (a mini settling
   pass), not a ride-along on an implementing PR.
5. **Retire.** When the last slice lands, a **retirement PR** removes the doc,
   appends its closing summary to
   [`../archive/retired-tracks.md`](../archive/retired-tracks.md), and closes
   the spine (`Closes #<n>`). The decisions live on in the ADRs and the
   spec-in-place.
6. **Release.** Before 1.0, a track's retirement is the release trigger
   ([`../bynk-release-discipline.md`](../bynk-release-discipline.md), #1673):
   once the retirement PR merges and `main` is green, the maintainer tags the
   version on `main` (`vX.Y.Z`), and `release.yml` ships it.

## Active tracks

Live state — which slices are done, what is settling, what is next — is on
each track's spine issue; this table is deliberately just the map.

| Track doc | Spine issue | Phase | Theme |
|---|---|---|---|
| [`agent-capability-encapsulation.md`](agent-capability-encapsulation.md) | Not yet opened | Draft (settling, 21 December 2026): re-grounded on `main`, narrowed; awaiting rulings on Q1 to Q8 | Agent capability encapsulation: the boundary rule, `fn` reach (unblocks #5534 S1 and S3) and the Workers wire; the original `tsc` bug no longer reproduces |
| [`agent-context-moves.md`](agent-context-moves.md) | [#3565](https://github.com/bynk-lang/bynk/issues/3565) | Settled (27 November 2026): D1 is an explicit `--move-agent` flag, D12 refuses route and custom-domain moves (S9 not run), and the rest is accepted as recommended; slice 0 (the live check) done and folded in; slice 1 is #4603, slice 2 next | Agent-context moves: `bynk deploy` moves a context that hosts agents to another Worker script with its state, in three phases over the `exports` map (`expecting-transfer`, `transferred`, live), resumable from the ledger; revert refuses across a move
| [`agent-onboarding.md`](agent-onboarding.md) | [#4990](https://github.com/bynk-lang/bynk/issues/4990) | Settling (under review); the maintainer's 3 December 2026 rulings are in, and the search tiers, alias table, `AGENTS.md` text and recipe front matter are proposed for review | Agent onboarding: the toolchain teaches an AI agent that knows no Bynk. Task-shaped Book search (recipes in the bundle, tiers, release notes off by default, aliases, titles first), hints that compile, a generated `AGENTS.md` from `bynk new` and `bynk ai setup`, opt-in MCP configuration, and a hand-run benchmark |
| [`api-keys.md`](api-keys.md) | [#3939](https://github.com/bynk-lang/bynk/issues/3939) | Settled (26 November 2026); slice 0 (the ADRs) is next | API keys: an `ApiKey` actor scheme whose minting, verification and revocation the compiler generates; opaque prefixed keys stored only as peppered HMACs in generated agents, found by a random handle, and checked in constant time with one identical `401` |
| [`back-half-paydown.md`](back-half-paydown.md) | [#3676](https://github.com/bynk-lang/bynk/issues/3676) | Settled; Phase 1 complete and the `bynk` feature freeze lifted (23 November 2026); Phase 2 complete (24 November 2026) | Back-half paydown: restore the debt gauges as ratchets, tree-native lowering, one compose model, code generation out of the driver, one binding model, a deploy resource model; then module splitting and test rebalancing. Evidence: [`../reviews/2026-11-17-back-half-debt-review.md`](../reviews/2026-11-17-back-half-debt-review.md) |
| [`capability-parameters.md`](capability-parameters.md) | [#3959](https://github.com/bynk-lang/bynk/issues/3959) | Settled (26 November 2026): every ruling given, and Q2 closed by ADR 0990 E; additive and experimental; slice 0 (the ADRs) is next | Capability parameters: a commons free function declares `given Store: Kv` and every call binds it explicitly, `f(x, given Store = Sessions)`; shared capabilities named bare, doubles in a commons suite, emission through the hidden `deps` |
| [`ci-cd-redesign.md`](ci-cd-redesign.md) | Not yet opened | Settled (2 December 2026): the maintainer's three directions, every §10 answer given; 27 slices in 6 phases, none begun | CI/CD redesign: a one-action release, a Linux-first merge path with a tagged OS tier, and no dependence on GitHub's cron (audit: `../reviews/2026-12-01-ci-cd-audit.md`) |
| [`collection-length-refinements.md`](collection-length-refinements.md) | [#3806](https://github.com/bynk-lang/bynk/issues/3806) | Settled (2 December 2026): the maintainer ruled Q1–Q7 as recommended (`Set` and `Bytes` in, exact `Length` on `Map` and `Set`, no warning, a predicate required on a collection `type`, no list literals, no "Try values"); slice 0 (the ADRs) is next | Collection length refinements: `NonEmpty`, `MinLength`, `MaxLength` and `Length` on `List`, `Map`, `Set` and `Bytes` (octets), checked by `.of`, `Json.decode` and the HTTP boundary as a `400 RefinementViolation`, counted before any element is decoded, and reported in the wire contract, OpenAPI and JSON Schema; no default limit |
| [`durable-event-delivery.md`](durable-event-delivery.md) | [#3898](https://github.com/bynk-lang/bynk/issues/3898) | Settled (26 November 2026): D4 ordering is best effort, and the Free plan's cap is accepted and documented (D13); slice 0 (the ADRs) is next | Durable event delivery: one compiler-owned queue and dead-letter queue per subscribing service replaces the per-publisher fan-out Durable Object, for at-least-once delivery from a committed emission; signed #3899 messages, an agent outbox, and built-in `eventId` deduplication (#3545 parts 1–2) |
| [`envelope-refinement.md`](envelope-refinement.md) | [#918](https://github.com/bynk-lang/bynk/issues/918) | Settled (2 December 2026): the maintainer ruled #918 is resolved before 1.0, including the breaking removal of `hasClaim` and `claimEquals`, and answered all twelve questions; typed claims come after 1.0; slice 0 (the ADRs) is next | Envelope refinement: admission as one predicate over verified identity and claims and declared request facts, route-level discrimination for webhooks, and retirement of the closed claim catalogue |
| [`first-party-registry.md`](first-party-registry.md) | [#2308](https://github.com/bynk-lang/bynk/issues/2308) | Build slices shipped and the service extracted to `bynk-lang/registry`; R6 (go-live) remains | The first-party registry (packaging slice 4b): a hosted Bynk service written in Bynk, in this repo until go-live; its `bynk-std` prerequisites, accounts and organisations, key custody, conformance, and setting `FIRST_PARTY` |
| [`fn-agent-calls.md`](fn-agent-calls.md) | [#5534](https://github.com/bynk-lang/bynk/issues/5534) | Settled (21 December 2026): the maintainer accepted Q1 to Q8 as recommended; nothing is built | Calling an agent from a `fn`: a `given` entry naming the agent (recommended), a handle passed as a value, or handler-only; sequenced after agent capability encapsulation |
| [`gradual-deployments.md`](gradual-deployments.md) | [#3789](https://github.com/bynk-lang/bynk/issues/3789) | Settled (7 December 2026): Decisions A, B and C ruled as recommended and the work brought before v1; the Scratch probes P1–P10 are folded in; the maintainer ruled D1 option 1 (agent Workers with an unchanged shape and unchanged crons may split) and accepted D2–D10 as recommended; slice 0 (the ADRs) is next; P11 and P12 (class set, routes) stay open as probes | Gradual deployments: `bynk deploy --percentage N`, `--promote` and `bynk revert` during a split, per Worker in dependency order, with a `{ stable, candidate, percentage }` ledger record and `revert`'s unknowns-are-refusals checks; v1 splits HTTP, `on call`, cron and unchanged-agent Workers and refuses queue consumers, changed agent shapes and changed trigger sets |
| [`model-diagrams.md`](model-diagrams.md) | Never opened | All six slices shipped (vscode-bynk #170–#178, bynk #3651, #3654, #3657); retirement pending (§16) | Model diagrams: a first-party UML renderer for the extension's model views. A better sequence diagram, an overhauled architecture map, and a new component diagram; Mermaid leaves `vscode-bynk` |
| [`packaging.md`](packaging.md) | [#843](https://github.com/bynk-lang/bynk/issues/843) | Slices 1–5 shipped (through 4c); 4b is the first-party-registry track; slices 6–7 gated | Packaging & distribution: the package unit, `org/package` identity without renaming units, single-version resolution and `bynk.lock`, and a registry *protocol* run first-party and privately, with only the `bynk` driver touching the network |
| [`pass-through-http.md`](pass-through-http.md) | [#3752](https://github.com/bynk-lang/bynk/issues/3752) | Settling; every maintainer ruling given (26 November 2026) | Pass-through HTTP: rest segments (`*name`), a pass-through route form (`on ANY` returning `PassThrough`) and an `Upstream` capability with a declared origin, with the blog proxy ported to Bynk as acceptance |
| [`release-versioning-and-compatibility.md`](release-versioning-and-compatibility.md) | Not yet opened | Settled (12 December 2026): the maintainer's five directions given and every question decided as recommended; slice 0 (the ADRs) is next | Release versioning and compatibility: versions assigned at releases with `main` on `1.N.0-dev`, a `surface:` key that lets `check-pending` refuse a breaking change to a frozen tier, a compatibility corpus frozen at 1.0.0 that every PR compiles and decodes, and an optional `edition` key reserved in `bynk.toml` before 1.0.0 |
| [`sql-prefix.md`](sql-prefix.md) | [#5492](https://github.com/bynk-lang/bynk/issues/5492) | Settled (19 December 2026): the maintainer accepted every recommendation (Q1, Q2, Q-A to Q-I); additive and experimental; slice 0 (the ADRs and probes) is next | A `sql"…"` / `sql"""…"""` prefix whose holes become bound parameters (an opaque `Sql` lowered per backend), and the spelling of tagged strings: Markdown-style fences weighed against `"""tag`, recommended against |
| [`stdlib-core-and-packages.md`](stdlib-core-and-packages.md) | [#5340](https://github.com/bynk-lang/bynk/issues/5340) | Settled (11 December 2026): every ruling given (Q1–Q9), and re-settling for slice 3a's findings (Q10, in effect when #5350 is accepted); slices 1 (#5349), 3a (#5350) and 5 (#5351) proposed | The standard library as a bundled core (the units the compiler must name, plus shared vocabulary such as `Url`; readable Bynk, with `@builtin` declarations) and independently versioned registry packages; derivable logic the emitter prints as TypeScript moves into the core |
| [`typed-html.md`](typed-html.md) | [#3927](https://github.com/bynk-lang/bynk/issues/3927) | Settled (27 November 2026): the `template` declaration, `Html.unsafe` (allowed in dependencies and listed) and a hash-only CSP ruled; additive and experimental; slice 0 (the ADRs) is next | Typed HTML: an `Html` type in `bynk.html`, `template` declarations and `html"…"` fragments checked at compile time with escaping by context, an opaque `Href` for URL attributes, `Html.unsafe` as the one raw door, and a `Page` response; no run-time parser |

(`documentation.md` (now retired) pre-dates the GitHub-native flow, so its doc was
committed by an ordinary PR rather than a settling draft PR; the spine issue
was opened retroactively. `lsp-foundations.md` (now retired) was the first
track to run the ADR 0167 flow from the start — spine issue first, doc via a
settling draft PR; `testing-the-boundary.md` (now retired) was the second;
`locale-capability.md` (now retired) was the third; `message-bundles.md`
(now retired) was the fourth; `idempotency-capability.md` (now retired) was the fifth;
`compiler-architecture.md` (now retired) was the sixth, and its theme was
internal architecture rather than language surface — as `crate-decomposition.md`
and `increment-allocation.md`, both retired, were before it.
`identity-and-totality.md` (now retired) was the seventh, continuing
`compiler-architecture.md`'s internal-architecture theme as phase 3 of the
same trajectory — all nine of its slices shipped, closing R2.2, R2.4
(expressions), R3.10, R4.1, R4.2, and R4.3 in full, R2.5/R4.9 functionally but
not structurally (see `retired-tracks.md`'s closing summary for the open
question that leaves). Its retirement also closed a documentation gap
`compiler-architecture.md`'s own
retirement PR left open: that PR ([#996](https://github.com/accuser/bynk/issues/996)'s
closing commit, `85bc851e`) removed the doc and appended its closing summary
to `retired-tracks.md` but did not update this table or its "Retired tracks"
list below at the time — both were caught up alongside opening the phase-3
row, which has itself now retired in turn.
`content-ownership.md` (now retired) was the eighth, continuing the
internal-architecture theme rather than language surface, same as
`compiler-architecture.md`/`identity-and-totality.md` before it — realising
R2.3 for `bynk-emit`/`bynk-ide`, open since T0.7.
`project-model.md` (now retired) was the ninth, continuing the same
internal-architecture theme as phase 4 of the same trajectory, entry-gated on
`identity-and-totality.md`'s own retirement note. Its settling PR
([#1108](https://github.com/accuser/bynk/pull/1108)) closed all six of its
design questions under review; one (whether `bynk-ide`'s real dependency on
`bynk-emit` was a relocatable discovery function or something bigger) surfaced
a finding the draft hadn't anticipated — `analyse_project_with` calls the same
checking-and-discovery orchestration function (`run_checks`) the CLI path
does — and settled on a new `bynk-check` analysis entry point rather than a
simple relocation, with the resulting duplication named as phase 5's to
remove. All three named slices shipped (P4.0, P4.1, P4.2), closing R3.7,
R3.8, R3.9 and R10.2 in full (R3.11 separately found already closed by prior
paydown); `ide_emit_edge` reads absent.
`semantics-in-the-checker.md` (now retired) was the tenth, phase 5 of the
same trajectory, entry-gated on `project-model.md`'s own retirement note.
Its settling PR ([#1127](https://github.com/accuser/bynk/pull/1127)) closed
all five of its design questions under review; the real finding was in Q2 —
the emission/checking boundary phase 4's own P4.1 slice drew informally,
without a settling review, turned out to already be a named, fixture-pinned,
CHANGELOG-documented live regression in the editor's own diagnostics
(`bynk-check/src/analysis.rs`'s own seven-category accounting), not merely
an architectural judgment call worth re-examining. Q3 folded into that same
finding. All six named slices shipped (P5.0–P5.5), closing R3.5 in full;
`emit_diagnostics` reads 4/6 (true/naive), true=4 the named floor — see
`retired-tracks.md`'s closing summary for why naive doesn't also reach 4.
`the-ir.md` (now retired) was the eleventh, phase 6 of the same trajectory,
entry-gated on `semantics-in-the-checker.md`'s own retirement note ("Opens
phase 6 (the IR, per the trajectory)"). Spine
[#1137](https://github.com/accuser/bynk/issues/1137); its settling draft PR
argued six design questions, including a real finding of its own — the
reference's own target crate graph (`bynk-greenfield-compiler.md` Part 10)
names `bynk-ir`/`bynk-lower` crates the trajectory's own phase-6 prose never
mentions building, settled as deliberately deferred to phase 7 rather than
built now (R10.3's own "carve at the moment a dependency appears"
discipline). Its own gated probe, `ast_importers`, retired at a re-settled
floor of 5, not the 0 first named — see `retired-tracks.md`'s closing
summary for the per-file argument and the phase-7 entry-condition amendment
this forced.
`the-typescript-tree.md` (now retired) was the twelfth, phase 7 of the same
trajectory, entry-gated on `the-ir.md`'s own retirement note and its P6.58
amendment — `ast_importers` reading its re-settled floor of 5, not 0, since
the five surviving files were this track's own future surface. Spine
[#1293](https://github.com/accuser/bynk/issues/1293); its settling PR closed
all five of its design questions under review. Two of the five changed shape
during settling, in the direction of more evidence, not more doubt: Q3
(`TsType::Any` elimination) was framed as a risk of re-opening phase 6's IR,
but a site-by-site classification of every `as any`/bare-`: any` occurrence
found full elimination achievable with zero IR work and only a small, named
residual deferred to R7.7's runtime-typing work. Q4 (R8's scope) was framed
as a closed/open binary, but a rule-by-rule audit against the current tree
found a three-way split. Q1 settled on carving `bynk-ts` as a crate up front
(the reverse of `the-ir.md`'s own `ir.rs`-first precedent). Q2 settled on a
statement-level `Verbatim` escape hatch with a closed `VerbatimOrigin` enum
and a companion textual lint, since golden fixtures alone can't see inside
an opaque hatch node. Run as six arcs (A–F, dozens of slices, far beyond the
37 first estimated at settling), all four of its own gated probes retired at
an argued floor, not the flat zero first proposed, the same honesty
`ast_importers` (floor 5) already modelled: `ts_any` at 26, `verbatim_sites`
at 2, `ts_writes` at 809, `verbatim_origins` at 1 — see `retired-tracks.md`'s
closing summary for the full, file-by-file argument behind each.
`incrementality.md` (now retired) was the thirteenth, phase 8 of the same
trajectory — the last phase — entry-gated on `the-typescript-tree.md`'s own
retirement note, which named phases 3 and 4 *together with* itself as this
phase's real precondition rather than the trajectory's own §4 diagram alone.
Spine [#1507](https://github.com/accuser/bynk/issues/1507); its settling PR
closed all five of its design questions under review. Three (Q1, Q2, Q4)
each turned on a concrete fact the draft hadn't yet checked, in every case
narrowing the option space rather than reversing the draft's own leaning.
Q1 (`UnitSignature`'s shape) found no existing type in the workspace is
close enough to widen — `combined_types_for` only ever computed one of
design notes §15's four required categories, and every closer candidate
(`UnitTable`'s own `FnDecl`/`Handler` types) carries a full body — so
`UnitSignature` is a new type wrapping `combined_types_for`'s output
unchanged plus fresh projections read from `UnitTable`, leaving all 7 of
`combined_types_for`'s existing call sites untouched. Q2 (the file level)
found that sharing completion's own `PROJECT_UNIT_CACHE` with the
diagnostics path was never actually available — `bynk-check` cannot depend
on `bynk-ide`, the crate graph runs the other way — so the settled answer
builds one new, shared `Tokens(FileId)`/`Ast(FileId)` cache in
`bynk-project` instead, which also needs a durable path↔`FileId` interning
table since `FileId` today is reallocated fresh on every parse call, not
interned across them. Q3 settled that this track builds no memo table at
all — R3.15's scheduler decision defers whole, resolved by Q5 settling the
gated probe as an existence-and-proof check rather than a latency number
that would otherwise need one to measure anything. Q4 audited
`UnitSignature`'s field list against the real `FnDecl`/`Handler`/
`StoreField` shapes, field by field, excluding every body or body-adjacent
one (contracts, storage initialisers). All six settled slices shipped
(P8.0–P8.5); its own gated probe, `incremental_query_types`, retired at
**satisfied**, not a floor — the first probe on this trajectory shaped as a
proof rather than a shrinking count. Two implementing slices (P8.3, P8.4)
and one (P8.5) each surfaced a real fork the settling review hadn't
examined, each recorded in its own ADR (0415–0417) rather than silently
absorbed. Retired 30 August 2026 — **this being the trajectory's own last
phase, this retirement also closes
[`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md) itself**,
per that document's own §1 endpoint and this track's own §12. Full closing
summary in `../archive/retired-tracks.md`.
`agent-capability-encapsulation.md` is a committed Draft that appears in
neither this table nor `retired-tracks.md`; it predates this row's addition
and needs a spine issue or a retirement — tracked separately, not by this
table. `idempotency-capability.md`'s settling PR (#922) was marked ready for
review and merged 55 seconds later with no review (`reviews: []`) — the
step-2 carve-out above applied to it for a time, since the "ready for
review" assertion that §3's questions were closed had never actually been
tested. A genuine re-settling pass (#924, #927) closed all four of §3's
questions for real (three settled, one deferred to a future track) before
slice 0 (#929) shipped, so the carve-out no longer applies to this row.)

## Retired tracks

A retired track's closing summary — what shipped, which ADRs carry its
decisions, the named follow-ons — is kept for the record in
[`../archive/retired-tracks.md`](../archive/retired-tracks.md):

- **`events.md`** — spine [#936](https://github.com/bynk-lang/bynk/issues/936): in-system
  pub-sub for cross-context decoupling. `event` declarations with owner-only emission (ADR 0289),
  `given Events` releasing at handler commit, and `from Events(E)` subscriber services as the sixth
  protocol (ADR 0285), over a fan-out Durable Object (ADRs 0284, 0288). Subscriptions filter by
  payload pattern (ADRs 0286, 0291) and by `via schema(...)` version (ADR 0300); the envelope carries
  a once-minted `eventId` for the `Idempotency` idiom (ADRs 0292–0294); additive versioning rests on
  field defaults, `@schema(N)` and the `bynk.schema.lock` registry (ADRs 0297–0299). Per-publisher
  FIFO was measured and scoped narrower than asserted (ADR 0290). Replay is split out (ADR 0287).
  Slices 0–4 shipped v0.238.0–v0.244.0; 4b with patterns slice 5. Retired 2 November 2026.
- **`idempotency-capability.md`** — spine [#921](https://github.com/bynk-lang/bynk/issues/921):
  mechanical dedup for at-least-once delivery. `given Idempotency` is two ordinary generic capability
  methods, `dedup[T]` and `remember[T]` (ADRs 0281, 0282), with one in-memory provider and every key
  prefixed by the calling handler's qualified name (ADR 0283). The event-subscriber idiom is a
  documented convention (ADR 0294). The durable provider was out of scope here and followed under [#2840](https://github.com/bynk-lang/bynk/issues/2840): an atomic `claim` operation, durable on Cloudflare in an implicit D1 database (`dedup`/`remember` take a `Codable` value and are durable in the same database, through typed capability reads, [#3458](https://github.com/bynk-lang/bynk/issues/3458)). Shipped v0.236.0–v0.237.0.
  Retired 2 November 2026.
- **`patterns.md`** — spine [#2616](https://github.com/bynk-lang/bynk/issues/2616):
  destructuring and richer patterns. Records are matched and destructured by field, always open
  with a required `..` (ADRs 0669, 0670), in `match`, `is`, `let` (ADR 0675) and lambda parameters
  (ADR 0692); lists by shape with a rest binding (ADR 0685); and integers by inclusive range, in one
  production shared with events' `via schema(...)` (ADR 0689). One usefulness algorithm decides
  exhaustiveness and reachability for all of them (ADR 0680, superseding ADR 0169 D). Six slices
  shipped (v0.455.0 onward); tuple patterns were dropped. Retired 1 November 2026.
- **`test-explorer-depth.md`** — spine [#2257](https://github.com/bynk-lang/bynk/issues/2257):
  the VS Code Test Explorer using the language's own testing vocabulary. The Testing view tags
  tests by tier and runs the `system` suites against a named target (ADR 0567), reproduces and
  pins a failed property by seed (ADR 0572), runs a selection as one process (ADRs 0576, 0581),
  streams results with durations (ADRs 0578, 0583), reruns on save, and names the invariant or
  transition that refused a case or a history step (ADR 0594). Seven slices shipped (v0.383.1
  onward). Retired 24 October 2026.
- **`post-trajectory-crate-hygiene.md`** — spine [#1533](https://github.com/bynk-lang/bynk/issues/1533):
  READMEs, unit tests, a comment rewrite and module splits after the compiler trajectory. Withdrawn
  before it settled and superseded by `crate-hygiene.md`. Withdrawn 2 November 2026.
- **`state-migrations.md`** — spine [#2188](https://github.com/bynk-lang/bynk/issues/2188): 1.0
  Gate 3, a deployed agent's stored state surviving an upgrade. `bynk.schema.lock` records each
  class's stored shape (ADR 0537), every record carries its schema version (ADRs 0538, 0545),
  `migrate from N` steps carry old records forward (ADR 0552), classes are renamed or removed by
  declaration (ADR 0557), and `bynk migrate` sweeps deployed instances so a class's floor rises and
  old steps retire (ADR 0558, with S4b's settling margin). Six slices shipped (v0.372.0 onward), with
  the live checks recorded on the spine. Retired 22 October 2026.
- **`transition-diagnostics.md`** — spine [#2215](https://github.com/bynk-lang/bynk/issues/2215):
  a `transition` a handler can be seen to violate, reported by `bynkc check` as the
  `bynk.transition.may_violate` warning (ADR 0551) rather than only drawn in the state view. The
  overlay first stopped flagging moves only the genesis commit can make (ADR 0546), and the agent
  state model moved into `bynk-check`, its commit condition pinned to the emitter's by test (ADR
  0547). Three slices shipped (v0.375.1–v0.377.0). Retired 20 October 2026.
- **`agent-state-views.md`** — spine [#2190](https://github.com/bynk-lang/bynk/issues/2190): what an
  agent's `on call` handlers do to its state, drawn in the editor rather than as a sequence of calls.
  State writes became notes in the sequence diagram (ADR 0534); a re-parsed state model per enum or
  sum `Cell` (ADR 0535) feeds a live, agent-scoped state view with a diagram and a total
  handler × state table (ADR 0536), which flags the moves a `transition` would refuse at commit
  (ADR 0539) and lists every handler's effects path by path (ADR 0540). Editor tooling only, no
  language surface. Five slices shipped (v0.371.6–v0.372.2). Retired 20 October 2026.
- **`end-to-end-testing.md`** — spine [#2133](https://github.com/bynk-lang/bynk/issues/2133): a
  project's whole-system scenarios as `system` cases, type-checked against the routes they call. Check
  and emit were first made to agree on what `system` couldn't do; then suite `env` (ADR 0524), a
  `Signature` signer (ADR 0525), `cron` and `queue` at `system` (ADR 0522) and a harness clock
  (ADR 0523) shipped, and the same cases now run against `bynk dev` or a named deployment with
  `bynk test --against`, `--settle` and `run.id` (ADRs 0526–0528, 0530–0533, superseding ADR 0207's
  "e2e is external" line). Six slices shipped (v0.353.4–v0.371.0); porting `bynk-lang/shop`'s
  scenarios is downstream adoption. Retired 19 October 2026.
- **`interop.md`** — spine [#1973](https://github.com/bynk-lang/bynk/issues/1973): adopting Bynk
  beside existing TypeScript Workers. A live forgery defect found while settling was fixed first
  (per-deployment call secret, ADR 0479); then wire format version 1 was published (ADR 0483), every
  internal request signed per edge (ADR 0485), foreign callers admitted with a `Foreign` actor scheme
  (ADR 0486), a typed TypeScript client generated for them, and experimental `bynk.cloudflare`
  `Service` added for calling a non-Bynk Worker (ADR 0480). Six slices shipped (v0.335.0–v0.343.0).
  Retired 17 October 2026.
- **Toolchain pins as gates** (no track doc) — spine
  [#1670](https://github.com/accuser/bynk/issues/1670), opened from the
  [2026-10-01 review](../reviews/2026-10-01-language-implementation-review.md): every external-tool
  version the toolchain states to users is gated or covered by a written policy. Seven slices shipped
  (v0.303.1–v0.303.4; ADR 0434): the Node 22 floor, TypeScript 5/7 verification, the compiler-skew
  gate, one test harness for PR and release, the `wasm-bindgen-cli` pin guard, the compatibility-date
  policy, and the extension's server pin decoupled from the workspace version, with the pre-1.0 release
  cadence (a release at each track retirement). Retired 5 October 2026.
- **`runtime-semantics.md`** — spine [#1648](https://github.com/accuser/bynk/issues/1648), opened
  from the [2026-10-01 review](../reviews/2026-10-01-language-implementation-review.md): emitted
  programs do what the spec says, and the gates check it. Sixteen correctness slices (S0–S15), #291, and four
  gates shipped (v0.290.2–v0.302.0; ADRs 0421–0433). The headline changes were structural `==`, agent
  state in the wire shape, regex admissibility, the safe-integer `Int`, behavioural fixtures that run a
  fixture's suites, and diagnostic recovery. Retired 4 October 2026.
- **`the-ir-cutover.md`** — the follow-on to phase 6 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), spine
  [#1542](https://github.com/accuser/bynk/issues/1542): opened to wire `bynk-lower`'s unconsumed
  expression lowering into `bynk-emit`, and retired on the opposite decision once its own Slice 3.2
  measured the cutover as a second code generator, not a retype. Slices 1 and 3.1 shipped as planned;
  the re-settling (§10, [#1573](https://github.com/accuser/bynk/pull/1573)) chose deletion over
  parity, and D0–D3 executed it: the one production detour into the lowerer repointed, 48
  `bynk-lower` functions and 23 `bynk-ir` items deleted (10,195 → 2,123 and 1,923 → 634 lines), the
  refusal recorded in `bynk-greenfield-compiler.md` Part 15.1 with a trigger, and the gated
  `unconsumed_ir_items` adoption probe added. Retired 2 September 2026.
- **`incrementality.md`** — phase 8 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), spine
  [#1507](https://github.com/accuser/bynk/issues/1507), **the trajectory's last phase**: every
  compiler output decomposed to the granularity at which it is invalidated —
  `Tokens(FileId)`/`Ast(FileId)`, `UnitSignature(UnitId)`, `Body(DefId)`/`TypeOf(DefId)`,
  `ProjectGraph` — with `UnitSignature` proved stable under a body-only edit (the R3.14 firewall).
  Settled across five design questions; three (Q1, Q2, Q4) each turned on a concrete fact the
  draft hadn't checked, narrowing rather than reversing it. All six slices shipped (P8.0–P8.5);
  `incremental_query_types` retires at **satisfied**, the first gated probe on this trajectory
  shaped as a proof rather than a shrinking count; `keystroke_latency` stays trend-only,
  "not measured," per this phase's own settled scope (no scheduler ships here). Six ADRs,
  0412–0417 — three front-loaded at settling, three more recording real forks P8.3–P8.5 each
  found. Retired 30 August 2026. **This retirement also closes
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md) itself** — its own §1 endpoint
  is reached, the last of the trajectory's eight phases. Full closing summary in
  `../archive/retired-tracks.md`.
- **`the-typescript-tree.md`** — phase 7 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), spine
  [#1293](https://github.com/accuser/bynk/issues/1293): a new `bynk-ts` crate (tree, printer,
  source map) becomes the single writer of every generated TypeScript character. Run as six arcs
  (A–F); all four gated probes retire at an argued floor — `ts_any` 26, `verbatim_sites` 2,
  `ts_writes` 809, `verbatim_origins` 1 — the same honesty `ast_importers` (floor 5) already
  modelled for phase 6. Twenty-one ADRs, 0385–0410 (minus five numbers belonging to a concurrent,
  unrelated track). Retired 29 August 2026. Opens phase 8, once its own settling review grounds a
  fresh spine against the current tree. Full closing summary in `../archive/retired-tracks.md`.
- **`the-ir.md`** — phase 6 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), spine
  [#1137](https://github.com/accuser/bynk/issues/1137): `bynk-emit` gains a typed IR
  (`ir.rs`/`ir/lower.rs`), the emitter's own dispatch decisions move off re-derived AST
  name-matching onto resolved `Callee`/`IrItem`/`TyId` reads. Run as three arcs (IR construction,
  completion, retirement), ~59 slices. `ast_importers` retires at a re-settled floor of 5, not 0
  — `bynk-emit/src/emitter{,/**}` exactly, argued file by file. Fifty-one ADRs, 0332–0382. Retired
  19 August 2026. Opens phase 7 (`the-typescript-tree.md`) inheriting this floor as a named,
  argued rendering-subtree boundary. Full closing summary in `../archive/retired-tracks.md`.
- **`semantics-in-the-checker.md`** — phase 5 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), opened directly by
  `project-model.md`'s own retirement note below: every remaining whole-project check still in
  `bynk-emit` relocates to `bynk-check`, so `bynk-check` is the one crate that checks (R3.5). All six
  slices shipped (P5.0–P5.5), closing R3.5 in full (R4.6, R4.11, R10.4 reverified still closed, not
  reopened; R10.1 closed by a crate-doc correction, not a split). Three ADRs:
  [0329](../decisions/0329-semantics-phase5-rule-scope.md)–[0331](../decisions/0331-semantics-phase5-function-boundary-hook.md).
  `emit_diagnostics` reads 4/6 (true/naive) — true=4 is the named floor (four `#[cfg(test)]` assertion
  strings, not live diagnostic construction). Retired 9 August 2026. Opens phase 6 (the IR, per the
  trajectory). Full closing summary in `../archive/retired-tracks.md`.
- **`project-model.md`** — phase 4 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md): the project model (discovery, the
  unit graph, the schema registry) moved below both `bynk-check` and `bynk-emit` into its own crate,
  `bynk-project`; `bynk-ide` repointed at a new `bynk-check` analysis entry point instead of
  `bynk-emit`, closing R10.2. All three slices shipped (P4.0, P4.1, P4.2), closing R3.7, R3.8, R3.9 and
  R10.2 in full (R3.11 separately found already closed by prior paydown). Three ADRs:
  [0326](../decisions/0326-project-model-phase4-scope.md)–[0328](../decisions/0328-project-model-analysis-entry-point.md).
  `ide_emit_edge` reads absent. Retired 8 August 2026. Opens phase 5 (semantics centralisation —
  `validate.rs` dissolves into `bynk-check`).
- **`content-ownership.md`** — `bynk-lsp` becomes the sole reader of `.bynk`
  project source content, realising R2.3 for `bynk-emit`/`bynk-ide`. All six
  slices shipped (0–5); `fs_below_driver` reads 0 for `bynk-ide`, 3 for
  `bynk-emit` (an enumeration walk plus two deliberate, permanent carve-outs
  — adapter `.binding.ts` reads and the plain manifest reader's own
  `bynk.toml` read — filed as [#1104](https://github.com/accuser/bynk/issues/1104),
  a probe-precision follow-on, not reopening either decision). One new ADR,
  [0325](../decisions/0325-content-ownership-seam-simplification.md),
  superseding [0322](../decisions/0322-content-ownership-seam-type.md).
  Retired 6 August 2026.
- **`identity-and-totality.md`** — phase 3 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md), opened directly by
  `compiler-architecture.md`'s retirement below: `ExprId`/`FileId` node identity, `Ty::Error` and
  total `expr_types`, `Ty` interned behind `Copy`-cheap `TyId`, and `certify`/`CheckedProgram` as
  the analysis/emission boundary. Settled 3 August 2026; all nine slices shipped (T3.0, T3.3a,
  T3.3b, T3.4, T3.5, T3.6a, T3.7a, T3.7b, T3.6b), closing R2.2, R2.4 (expressions), R3.10, R4.1,
  R4.2, and R4.3 — R2.5/R4.9 functionally but not structurally (`expr_types` stays a `HashMap`, not
  the `IndexVec` those rules literally name; a named open question, not silent residue, per the full
  closing summary). Decisions in ADRs
  [0316](../decisions/0316-ty-interning-interior-mutability.md)–[0318](../decisions/0318-ty-interning-one-table-per-build.md).
  Retired 4 August 2026. Opens phase 4 (`bynk-project`, per the trajectory).
- **`compiler-architecture.md`** — phases 0–2 of
  [`../bynk-compiler-trajectory.md`](../bynk-compiler-trajectory.md): the compiler testable at crate
  granularity (phase 0, Seams), the named small defects closed with the registries single-sourced
  (phase 1, Paydown), and `lower_expr` returning what it produced instead of appending it to a
  caller-supplied sink (phase 2, Typed lowering) — no language surface change. Settled 1 August 2026
  (settling PR [#997](https://github.com/accuser/bynk/pull/997), v0.246.1); ten Tier A slices plus the
  decision slice and Tier B's three typed-hoist slices all shipped, v0.246.2–v0.247.4. Retired
  3 August 2026 once Tier B's probe (`hoist_sinks`) read zero and both of ADR 0311 D3's phase-3
  triggers had fired. Decisions in ADRs
  [0309](../decisions/0309-refactor-acceptance-gate-per-tier.md),
  [0310](../decisions/0310-the-emit-abi-is-published-the-codegen-is-not.md),
  [0311](../decisions/0311-the-lowering-substrate.md), and
  [0312](../decisions/0312-narrow-bynkc-public-api.md). Opens directly into
  `identity-and-totality.md` above (phase 3, spine
  [#1046](https://github.com/accuser/bynk/issues/1046), now itself retired); three named residue
  items filed as
  [#1047](https://github.com/accuser/bynk/issues/1047)–[#1049](https://github.com/accuser/bynk/issues/1049).
  Full closing summary in `../archive/retired-tracks.md`.
- **`message-bundles.md`** — the `messages` construct, the checked catalogue,
  and the bundle lookup that turned the shipped, bundle-free `render` (ADR
  0256) into a real localiser — the sibling `locale-capability.md` named but
  left unfiled. All three slices shipped: the construct + a single-reference
  bundle, multi-locale completeness + placeholder agreement, and ICU
  MessageFormat (`plural`/`select`/`number`/`date`, host-`Intl` delegation,
  no CLDR data bundled); shipped v0.228.0–v0.230.0 (ADRs 0272–0273, 0276).
- **`locale-capability.md`** — Bynk's first i18n surface: an ambient `Locale`
  capability paired with a pure, total `render(tag, msg) -> String`. All
  three named slices resolved: the capability + `LocaleTag`/`Message`/
  `render` (slice 1), real Cloudflare `Accept-Language` negotiation (slice
  2, shipped with a `uses`-collision limitation later closed by a
  `bynk.locale.types` leaf-commons split), and ICU MessageFormat retired in
  favour of message-bundles' own slice 3; shipped v0.221.0–v0.232.0 (ADRs
  0256, 0277–0278). The track's own stated payoff — automatic boundary-codec
  integration from a refinement failure to a localised message — never
  shipped: it depends on the still-unfiled `predicate`-declaration language
  change; every `render` call across all three slices is manual,
  handler-authored.
- **`deploy.md`** — the `bynk deploy` verb: provisioning + remote deploy, and
  the load-bearing provisioning-state model (`bynk.deploy.lock`); the first
  driver command with irreversible, outward-facing side effects. All six
  slices shipped: state model + KV MVP, DO/queue provisioning, multi-context
  ordering, secrets, environments, and reconciliation maturity + `--prune`;
  shipped v0.154–v0.220.2 (ADRs 0179–0180, 0193–0196, 0254–0255).
- **`increment-allocation.md`** — the version and the ADR number, two serial
  counters that collided across parallel increments, are now assigned by a
  per-merge stamp on `main` (an `xtask` command + a workflow) from a numberless
  `design/pending/` file, not chosen in the feature PR; the surface-shrink also
  made `llms-full.txt` a build artifact. Slices 0–3 shipped (ADR 0206).
- **`lsp-foundations.md`** — the foundation under the shipped LSP surface: one
  project model shared with `bynkc`, a freshness contract, real multi-root
  workspaces, startup analysis + server-registered watchers, one scheduler, and
  the `[lib]` test seam; shipped v0.175–v0.184 (ADRs 0198, 0201, 0202, 0204).
- **`editor-currency.md`** — the editor surface (hover, completion, scaffolds,
  menus/keybindings, codelens) brought back in step with the language and held
  there by a mechanical floor; shipped v0.121–v0.129 (ADRs 0156–0157).
- **`testing.md`** — one predicate surface: examples, properties, contracts,
  invariants, and interaction checks unified over the invariant predicate;
  shipped v0.112–v0.119 (ADRs 0144–0155).
- **`in-browser.md`** — the Browser platform, the JS emit path, the wasm
  toolchain, and the in-browser REPL/playground; shipped v0.108.0–.5
  (ADRs 0136–0140).
- **`websocket.md`** — real-time Bynk: `Stream[T]`, streaming HTTP,
  held-resource linearity, and the `from WebSocket` protocol; shipped
  v0.100–v0.107 (ADRs 0128–0135).
- **`storage.md`** — the agent-local storage-kind catalogue: `store` fields,
  the five kinds, the parity cutover, rehydration validation; shipped
  v0.82–v0.97 (ADRs 0108–0113, 0121–0124).
- **`query-algebra.md`** — the read/transform combinator vocabulary:
  `Query[T]`, `@indexed`, joins & grouping; shipped v0.88–v0.94
  (ADRs 0114–0120).
- **`debugging.md`** — source-mapped step debugging, phase 1 + the phase-2
  on-ramp; shipped v0.67–v0.73 (ADRs 0103–0104).
- **`semantic-debugging.md`** — the debugger speaks Bynk: variables, scopes,
  and the call stack rewritten to Bynk's vocabulary; shipped v0.74–v0.77
  (ADR 0105).
- **`crate-decomposition.md`** — `bynkc` decomposed into the layered library
  set; shipped v0.60–v0.66 (ADRs 0099–0102 + the 0084 amendment).
- **`actors.md`** — actor declarations as boundary contracts; the inaugural
  feature track, Q1–Q7 shipped v0.45–v0.54 (ADRs 0080–0082, 0085, 0088–0092).
- **`lsp.md`** — the editor-experience connective plan; slices 0–7 + 9 shipped
  from v0.24 (ADRs 0093–0095), the feature spec living on in
  [`../bynk-lsp-spec.md`](../bynk-lsp-spec.md).
