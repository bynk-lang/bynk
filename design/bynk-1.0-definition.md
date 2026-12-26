# Bynk — The 1.0 Definition

*Decision record for [#540](https://github.com/accuser/bynk/issues/540) §7(4),
the "define 1.0" call. Third of the strategy records, after
[`bynk-positioning.md`](bynk-positioning.md) (what Bynk is) and
[`bynk-adoption-sequencing.md`](bynk-adoption-sequencing.md) (what to build next);
this one settles *when Bynk is 1.0*. A strategy record, not a language-defining
call. The §7(4) bundle also carries monthly milestone cadence and README/about
drift guards — now settled in [`bynk-release-discipline.md`](bynk-release-discipline.md);
this record settles the 1.0 bar itself.*

---

## What 1.0 has to mean here

Bynk today ships **daily breaking increments**. Each increment may change the
language, and the migration is a **one-time, in-repo hand rewrite** of the only
Bynk source that exists — this repository's own corpus — because there is no
external code to break and a shipped codemod would parse a retired surface
"forever for no caller" ([ADR 0123](decisions/0123-state-block-cutover-and-codemod.md)).
That posture is correct *precisely while Bynk has no outside users.*

**1.0 is the version where that stops.** It is the first release that makes a
**compatibility promise to code the maintainer did not write** — the moment
"migrate the corpus by hand" stops being available because the corpus is no longer
the only source in the world. So 1.0 is not a feature count and not a maturity
adjective; it is a **stability commitment**, and the definition has to say exactly
what is committed and what is not.

## The definition

> **Bynk 1.0 = Foundations-layer stability + `deploy` + state migrations.**

Three gates. They are not a wish-list of "things that would be nice by 1.0" — each
is load-bearing for one specific promise, and together they are exactly *"you can
run Bynk in production and safely upgrade it."* The unifying frame:

| Gate | Guarantees | Without it |
|---|---|---|
| **`deploy`** | you can get to production at all | there is nothing to keep stable |
| **Foundations-layer stability** | your **source** keeps compiling across an upgrade | every release is a rewrite |
| **State migrations** | your deployed agent's **persisted state** stays valid across an upgrade | a stable-source upgrade still corrupts live data |

Deploy gets you to production; Foundations stability keeps your *code* valid across
the next release; migrations keep your *data* valid across it. A production service
survives an upgrade only if all three hold — which is why 1.0 is precisely their
conjunction, and no smaller set.

### Gate 1 — Foundations-layer stability

The **Foundations layer** — "core Bynk" — is defined in the design notes §2
(*Layered surface*): bounded contexts, the service/agent split, the whole actor
surface (actor declarations; their authentication schemes; the admission and
authorisation refinements, whose `where` predicates read only what verification produced
(the identity and its claims)), value types with opaque/transparent visibility, handlers
returning `Result[T, E]`, atomic-handler semantics, the core storage surface
(`store` fields and their write forms), and cross-agent calls — constructing an
agent with its key and calling a handler, `Counter(id).bump()`, from a service or
from another agent (the shipped form; the `Ref[A]` type earlier drafts named was
never built, #1669). It is the smallest set that reaches a working HTTP-fronted
service with a persistent agent, and most code lives there.

*Amended 2 December 2026 (#918).* The Foundations list used to say "actor
declarations for authentication", which left it unclear whether the admission and
authorisation refinements were in the layer. The maintainer ruled, in
[`tracks/envelope-refinement.md`](tracks/envelope-refinement.md) §12 (Q12), that the
whole actor surface, admission included, is Foundations at 1.0, so a breaking
change to it after 1.0 is a 2.0 event. The same ruling settles the track before 1.0,
including its breaking removal of the claim-predicate catalogue (`hasClaim`,
`claimEquals`) (#918).

*Amended 21 December 2026 (#918).* The list also used to name the envelope
discriminators, which select a handler from what the request carried and never admit.
They are settled but not built: the envelope clause and discrimination at the route are
slices S5 and S6 of the same track. The maintainer ruled that they are not in 1.0.0.
They are additive (§11 of the track doc), so they arrive in a later 1.x release and
join the Foundations layer in the release that ships them. Until then a handler reads
the header itself.

*Amended 24 December 2026 (maintainer, #5620).* New language features start behind a gate,
so S5 and S6 join the Foundations layer in the release that **stabilises** them, not the one
that first ships them.

**Stability commits to:** a 1.0 Foundations-layer program keeps **compiling** and
keeps its **documented static and runtime semantics** across every 1.x release. A
breaking change to that layer is a **2.0 event**, not a minor — and even then is
expected to be rare and codemod-backed, not the daily hand-rewrite of today.

**The soundness exception** (*maintainer, 21 December 2026*). A 1.x release may
reject a program that an earlier 1.x release accepted only when the program breaks a
guarantee the documentation already makes and the checker failed to enforce, such as a
value of a refined type that does not meet its refinement. Three conditions apply:

- the release notes and the Upgrading page name the guarantee, what is now rejected, the
  diagnostic and the fix;
- where possible, the program draws a warning for one minor release before it is
  rejected, and where it is not possible the note says why;
- code that is only unintended, unidiomatic or awkward to support keeps compiling.

This is the one way a 1.x release may stop a Foundations program compiling for a reason
other than a security fix or the platform carve-out below.

**Stability does *not* freeze:**

- **The coordination and advanced layers** (§2) — capabilities, events, sagas, the
  query algebra, rich storage kinds, agent invariants, held connections. These
  evolve **additively** through 1.x (below).
- **The emitted TypeScript.** The compile target is an implementation detail, not
  part of the frozen contract; the codegen may improve within a 1.x release as
  long as documented behaviour holds. (The README's "readable output" is a
  property, not a byte-for-byte promise.) The exception is the published
  **cross-context wire format** (`reference/wire-format.md`, #1969), which
  follows its own version rather than the compiler's or the language's, and
  the **stored-state encoding** — what an agent's state is written as — which
  Gate 3 freezes: a 1.x release may change it only by shipping the
  compiler-generated step that re-encodes stored data, otherwise it is a 2.0
  event (the state-migrations track's §3.7, in
  [`archive/retired-tracks.md`](archive/retired-tracks.md); [ADR 0538](decisions/0538-stored-state-version-marker-and-frozen-encoding.md)).
- **The tooling surface** (LSP, formatter, driver flags) — versioned with the
  toolchain, not the language-stability promise.

The point of naming the layer is that 1.0 does **not** wait for the whole language
to stop moving. It freezes the part real services stand on, and lets the rest keep
growing.

**The standard library** (amended by the standard-library track, #1936, D2;
recorded in the stability-tiers ADR that slice S3, #1963, lands). Every
first-party stdlib item is marked *stable* or *experimental* in the `bynk-std`
registry, and the promise depends on its layer:

- **Stable kernel and commons items** (L0 built-in types and kernel methods, L1
  `bynk.*` commons) are **Foundations-level**: a breaking change to one is a 2.0
  event. Nearly every Foundations program calls them, so leaving them out of the
  frozen layer would make the promise hollow.
- **Stable capabilities** (L2 the `bynk` surface, L3 platform adapters such as
  `bynk.cloudflare`) are **additive-only** through 1.x, which is what "evolve
  additively" above means for them. They may gain items and operations. An enum
  may gain a variant only if it is marked *extensible*, because a `match` covering
  an extensible enum must already carry a wildcard. The built-in `HttpResult` is
  extensible too (#4536), so its RFC 9110 status vocabulary grows additively
  through 1.x. An existing stable item may be
  deprecated in a minor release (a non-failing warning, ADR 0117) but removed or
  reshaped only in a major one.
- **Experimental items** carry **no promise**. They may change in any release, or be
  removed after a warning ([Deprecation](#deprecation)), and a project uses one only by listing it under `[unstable] allow` in
  `bynk.toml`, so the edge of the promise is visible in the manifest.
- **The platform carve-out.** A stable L3 item may break in a *minor* release only
  when the platform withdraws or incompatibly changes the feature underneath it,
  and that release's cumulative migration note names it. A Bynk-side redesign is
  never covered by the carve-out.

### Gate 2 — `deploy` (satisfied)

`bynk deploy` — provisioning + remote deploy — must exist. This is the first
[adoption blocker](bynk-adoption-sequencing.md) and the capstone of the
`doctor → new → dev → deploy` driver arc. The rationale is definitional: a
**stability** promise is meaningless for software that cannot reach
production in the first place. There is nothing to keep stable until there
is something deployed. The `deploy` feature track shipped all six slices
(v0.154–v0.220.2) and retired — see its closing summary in
[`archive/retired-tracks.md`](archive/retired-tracks.md).

### Gate 3 — state migrations

A **state-schema evolution** story — the second [adoption blocker](bynk-adoption-sequencing.md)
(the state-migrations track, spine
[#2188](https://github.com/bynk-lang/bynk/issues/2188)) — must exist. This is the runtime-data counterpart to Gate 1:
Foundations stability keeps *source* compiling, but a deployed agent owns
**persisted state**, and the first breaking change to that state's shape is
unshippable without a migration path. Note this is **distinct** from the platform
DO-migration application `deploy` already wires up
([ADR 0194](decisions/0194-deploy-queues-and-delegated-do-migrations.md)),
which drives Cloudflare's own mechanism; Gate 3 is evolving the *Bynk* state
schema a stable-source upgrade reads. Source-compatible and data-compatible
are two promises, and a real upgrade needs both.

**Met.** The state-migrations track shipped all six slices (v0.372.0 onward),
recorded its live checks on Cloudflare on its spine, and retired. See its closing
summary in [`archive/retired-tracks.md`](archive/retired-tracks.md).

### Deprecation

*Added 26 December 2026 (maintainer).* Releases are frequent, so a deprecation window is measured in
time and major versions, not in releases. This replaces the two-release window used before 1.0
([ADR 1243](decisions/1243-remove-deprecated-wrapper-commons.md)).

- **Anything stable, Foundations included**, may be deprecated in a minor release, with a warning and,
  where the change is mechanical, a `bynk check --fix` rewrite. It stays for the rest of the major
  version, and is removed only at the next one.
- **An experimental item** is removed no sooner than 30 days after the first release that warned. A
  change to one needs no warning, only its Upgrading entry.
- The security and platform exceptions above may shorten either, and the Upgrading entry says why.

The policy users read is the Book's
[Deprecation](../site/src/content/docs/reference/deprecation.md) page, and the steps for a pull request
are in [`proposals/README.md`](proposals/README.md#deprecating-something).

## The route to 1.0: a release-candidate series

*Added 11 December 2026 (#5338), from the maintainer's ruling on
[#3055](https://github.com/bynk-lang/bynk/issues/3055).*

The three gates say what 1.0 *is*. The external bar (two production deployments,
maintained by someone other than the Bynk maintainer, each carried through one
breaking increment and one state migration) says how we would know the promise holds.
Stable releases cannot meet that bar before 1.0, since a deployment that has to survive
a breaking increment needs one to exist. So the bar is met on a **release-candidate
series** rather than on stable releases.

*Amended 21 December 2026 (maintainer):* `agilearn-ltd/app` counts as one of the two
external deployments, and 1.0.0 does not wait for a second. The app uses only the
published `bynk` toolchain and its documentation, as any adopter would. The Bynk
maintainer also works on it, so counting it is a deliberate exception to the "someone
other than the Bynk maintainer" wording above. It shows that the published route works,
and not that someone new to Bynk can follow it. The evidence 1.0.0 now needs is:

- `agilearn-ltd/app`, `bynk-lang/github-hooks` and `bynk-lang/shop` are each upgraded
  across a breaking change between candidates, using only the published notes and
  codemods;
- `agilearn-ltd/app` runs one state migration against its stored production data.

1. **Cut `1.0.0-rc.1`** once the pre-1.0 programme
   ([#4093](https://github.com/bynk-lang/bynk/issues/4093)) and the three gates above
   are done. The candidate is the 1.0 definition as built; it is not a feature
   milestone.
2. **External adopters deploy on the RC series.** An rc-to-rc breaking change,
   upgraded through the published migration notes, plus one state migration against
   stored data, is the increment the bar asks for. The series is expected to contain
   both, so a breaking increment and a state migration between candidates are the
   evidence being collected and not something to avoid.
3. **The limit is 8 weeks from `rc.1`.** At the 8-week limit the maintainer rules. If the evidence named above is complete and accepted, 1.0.0 is cut. If not, the candidate series continues, and the maintainer records what is still required and sets the next review date. The phase ends only when 1.0.0 is tagged. The decision and its record are on #3055.
4. **First-party runs start now, before `rc.1`.** A lane upgrades
   `bynk-lang/github-hooks` and `bynk-lang/shop` across a breaking increment and a
   state migration using **only** the published notes and codemods, and records what
   they missed. These do not count as external deployments, but they find gaps in the
   notes before outsiders rely on them. The maintainer's own TypeScript service on
   Cloudflare, which they plan to rewrite in Bynk, is real production evidence
   including a migration from TypeScript; it is maintained by the Bynk maintainer, so
   it counts with this first-party evidence and not as one of the two external
   deployments.

   `agilearn-ltd/app` was first named here as first-party evidence (16 December 2026)
   and now counts as external, as amended above. It is a Bynk API and a SvelteKit front
   end that calls it through the client `bynk client` generates, on Cloudflare Workers
   with Durable Object agents (EU jurisdiction) and D1 migrations, in production since
   15 December 2026.
5. **Each deployment is recorded on #3055**: the Bynk versions it ran, what broke, and
   what the notes or codemods missed. Each gap found becomes its own issue.

A change after the last candidate to any surface that freezes at 1.0 means another
candidate, so 1.0.0 is cut from a tree that has already been a candidate.

How an RC is versioned, published and noted, what may change between RCs, and what
freezes at 1.0 is in [`bynk-release-discipline.md`](bynk-release-discipline.md), Part 4.

## What is explicitly post-1.0 (additive)

**1.0 is a stability milestone, not a feature-completeness milestone** — the single
most important thing this definition decouples. The design notes describe an
aspirational v1 language far larger than 1.0's bar; conflating "1.0" with "the
whole v1 vision" would push 1.0 out indefinitely and defeat the point of making a
stability promise early.

So the v1 **coordination layer and beyond — events, sagas/compensation, the query
algebra and rich storage kinds, agent invariants, held connections** — is
**explicitly post-1.0 and additive.** These land as **minor** 1.x releases *after*
1.0, adding capability without breaking the Foundations layer. They are the
reason 1.x keeps moving; they are not a reason to delay 1.0.

## What 1.0 is *not*

- **Not feature-complete** against the design notes' v1 language (that is the 1.x
  additive line above).
- **Not the ecosystem/registry.** Ecosystem posture is the *third* adoption
  blocker and is adoption-critical, but **1.0-optional** — a language can be stable
  and deployable before its package registry exists
  ([`bynk-adoption-sequencing.md`](bynk-adoption-sequencing.md)). It lands around
  and past 1.0, not as a gate on it.
- **Not a maturity claim beyond the compatibility promise.** 1.0 says "Foundations
  is stable, you can deploy, and your state can evolve" — nothing more is being
  asserted.

## Interlocks

- **With the adoption sequence (§7(2)).** Two of the three gates — `deploy` and
  state migrations — *are* the first two adoption blockers, in order. So the
  [sequencing decision](bynk-adoption-sequencing.md) **is the road to 1.0**: ship
  deploy, ship migrations, hold the Foundations layer stable, and Bynk is at the
  1.0 line. The third blocker (ecosystem) carries past it.
- **With the semver/cadence story (§7(4)).** A stability promise needs a release
  discipline that can *keep* it: regular releases with cumulative migration notes
  ([ADR 0123](decisions/0123-state-block-cutover-and-codemod.md) is the
  codemod/cutover template), and drift guards so the docs never over-promise what
  compiles. Those are the *mechanism* that makes 1.0's promise sustainable, now
  settled in [`bynk-release-discipline.md`](bynk-release-discipline.md).
- **With the two-deployment bar (§7(5)).** The review separately proposes an
  **empirical** 1.0 bar — two external production deployments carried through one
  breaking increment and one state migration — as *evidence the promise actually
  holds*. That is a **validation** bar layered on top of this **definition** bar:
  this record says what 1.0 *is*; §7(5) says how you'd know it's real. §7(5)
  is tracked on [#3055](https://github.com/bynk-lang/bynk/issues/3055), and is met on
  the release-candidate series described above, with the evidence as amended there.

## Out of scope here

This record settles the 1.0 definition; the other §7(4) bullets (release
cadence, README/about drift guards) are settled in
[`bynk-release-discipline.md`](bynk-release-discipline.md). The rest of §7 — the
honest comparison page (§7(3)), since written, and the two-production-deployment
validation bar (§7(5)), now tracked on [#3055](https://github.com/bynk-lang/bynk/issues/3055).
