# Feature gates and stabilisation: every new feature starts behind a gate, and the promise attaches by a decision of its own

- **Status:** Settled (24 December 2026). The maintainer decided Q1 to Q10 as recommended (§9).
  Spine: [#5620](https://github.com/bynk-lang/bynk/issues/5620).
- **Theme:** how a feature gets from an idea to a 1.x promise. It covers proposals 4 (feature gates
  and a stabilisation step) and 5 (clearer proposal stages) of the post-1.0 process review, which
  the maintainer agreed to take together and first.
- **Realises:** the *experimental* tier of [`../bynk-1.0-definition.md`](../bynk-1.0-definition.md)
  (Gate 1) for the language as well as the standard library. It extends
  [ADR 0468](../decisions/0468-stdlib-stability-tiers.md) and the
  [versioning and compatibility track](release-versioning-and-compatibility.md).
- **Posture:** feature track per [ADR 0076](../decisions/0076-feature-track-posture.md). It spans
  several increments (§8), its surface was unsettled when it was drafted (§9), and it guards the compatibility promise.
- **Not a build authorisation.** Each slice in §8 is an ordinary proposal.

Facts about the repository are from `main` at `86fd911a`. Those marked *checked* were run against a
`bynk` built from it.

---

## 1. The problem

The process review said language features have no gate. That is out of date. Typed HTML, capability
parameters, `sql"…"` literals, rest segments, `on ANY` routes, API keys and Tail Workers all shipped
in 1.0.0 behind `[unstable] allow`, through a list the review missed (`BUILTIN_EXPERIMENTAL` in
`bynk-std/src/lib.rs`). So the mechanism exists, and four things around it do not:

1. **Nothing makes a gate the default.** Each track chose one, and a feature that forgets gets the
   1.x promise the day it ships. Inbound email did forget (§2.2).
2. **Nothing can leave a gate safely.** Promoting any of the eight built-in language gates would
   break the build of every project that lists it (§2.4).
3. **No decision attaches the promise.** `D1` graduated by its own ADR (0673), against conditions
   it had set for itself. No general rule says what "ready" means or who decides it.
4. **The tracker cannot show it.** `proposal` then `accepted` is the whole lifecycle, so "approved
   to build", "built and being tried" and "promised" look the same.

## 2. What 1.0.0 shipped

### 2.1 Gated, so no promise

49 items need an `[unstable] allow` entry, not counting the toolchain's own `bynk.testing`: 41 in
the standard library and 8 that belong to the language or its built-in types. The
[Stability list](../../site/src/content/docs/reference/bynk-capabilities.md) names them, and
`stability_page.rs` holds that list to the code.

### 2.2 Called experimental, but not gated

| Feature | What the docs say | What the compiler does | Promise in 1.x |
|---|---|---|---|
| Inbound email: `from email`, `InboundEmail`, `EmailVerdict`, `EmailReply` | "Inbound email is **experimental**" (reference and guide) | Accepts it with no opt-in (*checked*) | Unclear. The stability page gives experimental items no promise, and also says "you can't use one by accident". Being gated as `bynk.email` in #5619 (Q4) |
| Types that only an experimental item uses: `R2Object`, `KvPut`, `WorkerVersion` and others | "An entry covers … the types that only that item uses" | Accepts them with no opt-in (*checked*). `stability.rs`'s tests and ADR 0813 call such records stable | Contradictory. S1 gates them (Q5) |
| `bynk client`, `bynk test --mutate-fast` | "Experimental" | Runs | None. They are tooling, which 1.0 never froze, and need no gate |

### 2.3 Described as experimental in the review, but promised

**Length refinements on collections** (`List[Line] where MaxLength(100)`). The process review
listed them as experimental. Their gate was temporary, was lifted on purpose (#4950) before 1.0.0,
and the docs describe them as ordinary language. They carry the full promise.

### 2.4 Promotion breaks builds

An `allow` entry for something now stable should warn (`bynk.project.unstable_not_experimental`), so
that "stabilising an item breaks no build" (ADR 0468, D3). That works for `bynk.cloudflare.D1`,
because the unit still exports the name (*checked*). It fails for all eight entries of
`BUILTIN_EXPERIMENTAL` (*checked*, by asking the registry about each without the list): the list is
the only place that knows the name, so once an entry leaves it, `allow = ["bynk.html.typed"]` is
`bynk.project.unstable_unknown_item`, an **error**. D1.3 fixes this, and it must land before the
first promotion.

---

## 3. D1. What a gate is

### D1.1 One gate per feature, on by default

A **gate** is a name a project lists under `[unstable] allow`. From this track on, every new language
form and every new standard-library item or operation lands behind one. A proposal may argue for
shipping ungated, and D3.1 makes it say why.

One feature has one gate, however many forms and types it has, as `bynk.html.typed` already covers
the literal, the `template` declaration, `Html` and `Href`. A feature is promoted whole or split
into two gates first.

Names keep today's form: dotted, under `bynk.` (Q1).

A type that only experimental items use shares their gate (Q5). Some types serve several items:
`KvPut` is used by `Kv.putWith`, `Kv.putBytes` and `Kv.putValue`. Such a type is accepted when any
one of those items is allowed, so nobody who already uses the feature has to add an entry for its types.

### D1.2 What a gate must guarantee

- **A project that does not list it sees no change.** Its programs keep compiling with the same
  meaning. In particular a gated feature may not reserve a word: a new keyword is contextual, as
  `template` and `tail` are. The compatibility corpus checks this without extra work, since its
  programs list no gates and run on a compiler that contains them all.
- **The use is refused where it is written**, as `bynk.stability.experimental`. The syntax always
  parses, so the formatter, the grammar and the editor need no knowledge of the manifest.
- **Test suites stay exempt**, as ADR 0468 decided, except where the gated feature is itself test
  syntax.

A gate is not for unfinished work. While a feature does not work yet, it is refused for everyone
with its own diagnostic, as `bynk.sql.literal_unavailable` did. The gate opens when the feature works.

### D1.3 A registry that remembers

`BUILTIN_EXPERIMENTAL` and the per-unit `experimental` lists hold only what is experimental *now*.
They gain a companion list of gates that have closed, with how and when:

| State | `[unstable] allow` entry | A use without an entry |
|---|---|---|
| experimental | accepted | `bynk.stability.experimental` |
| stable since 1.N | warning: remove it | accepted |
| removed in 1.N | warning: remove it, with the note from the Upgrading page | the ordinary error for something that does not exist |

An unknown name stays an error, since it is a typo or needs a newer toolchain.

---

## 4. D2. Packages that use a gated feature

**Today** (*checked*): only the root project's `[unstable]` counts. If a dependency uses a gated
feature, the build is refused until the project lists the gate too. The error points into the
dependency's source, once per use, and its note says to edit "`bynk.toml`" without saying whose.

**Keep the rule.** An experimental feature can change in any release, and a package that uses one
can then stop compiling. The person who upgrades `bynk` is the one who needs to know. Kotlin gives
library authors the same advice: pass the opt-in on to your callers, because a local one lets them
use an experimental API unknowingly
([Kotlin docs](https://kotlinlang.org/docs/opt-in-requirements.html)).

**Improve how it reads.** A package already has to list its gates to pass its own `bynk check`, so
its manifest says what it needs:

1. **One diagnostic per package and gate**, on the project's `[dependencies]` entry: "`acme/page`
   uses `bynk.html.typed`, which is experimental. Add it to `[unstable] allow` in your `bynk.toml`
   to accept that." The uses in the package's source become related locations.
2. **`bynk add` says so** when it adds the package. It does not edit `[unstable]` itself.
3. **The registry shows it.** The package page lists the gates, read from the manifest it already
   stores. The wire protocol does not change.
4. **`bynk publish` allows it**, and prints the gates the version carries.
5. **For package authors**, the docs say that starting to need a gate breaks your users' builds, so
   it is a major version of the package.

Packages may not hide a gate from their users, and publishing one is not refused. Refusing would
rule out the obvious case, a Markdown renderer over typed HTML (ADR 1123, decision D).

---

## 5. D3. Fit with `surface:` and the frozen corpus

### D3.1 Pending files

The tier `experimental` already means "behind `[unstable] allow`, or a gated language feature". Two
optional keys complete it, in the style of `carve_out:` and `soundness:`:

- **`ungated:`** is a one-line reason. It is required on a `level: minor` change whose `surface:`
  includes `foundations`, `stable-core` or `stable-platform` and that does not carry `stabilises:`.
  This is what makes the gate the default: adding to the promise directly takes a stated reason.
- **`stabilises:`** names the gates the change promotes.

`cargo xtask check-pending --base` then compares the registry before and after:

| The change | Must declare |
|---|---|
| adds a gate | `surface: experimental` |
| promotes a gate | `stabilises:` naming it, and the tier it joins, never `experimental` alone |
| removes a gated feature | `surface: experimental` and `breaking:` |

### D3.2 Release candidates follow

A gated feature is `experimental`, so a minor that only adds gated features ships directly. A
promotion declares a promised tier, so `cargo xtask release-version` already gives it a candidate
first. No new rule is needed.

### D3.3 The corpus

A project with an `[unstable]` table is already refused from the corpus, so nothing gated can be
frozen by accident. A promotion adds a program that uses the feature, without `[unstable]`, to
`bynk-tests/compat/sources.toml`. The release that ships it freezes that program in its own
`<version>/` directory, which is what the corpus README reserves such directories for. `check-pending`
refuses a `stabilises:` change that adds nothing there.

### D3.4 Stored state and the wire have no experimental exemption

An experimental feature may change. Data already written with it cannot. `bynk.actor.ApiKey`
stores key digests in agents today, so this is not hypothetical. A gated feature that changes how it
writes agent state is `state` as well as `experimental`, and ships its re-encoding step like
anything else. `wire` works the same way. A gate gives up the promise about source, not about data (Q8).

---

## 6. D4. Stabilisation

Promotion is the moment a promise attaches, so it is its own decision and its own pull request. It is
never implied by a feature being finished, or by a track retiring.

**The bar.** All of these, stated in a short stabilisation report on the feature's issue:

1. **Time.** At least 30 days and two releases since the feature last broke (Q6).
2. **Use.** A real program uses it: an adopter's, or one of ours that is deployed. A fixture or an
   example does not count.
3. **What changed** since it was accepted, and what was learned.
4. **Docs and tooling are complete**: spec, reference, guide, and the four editor surfaces.
5. **Corpus coverage** (D3.3).
6. **No open bug** that could need a breaking fix.

**The decision.** The report opens a final comment period of seven days (D5.3). If nothing changes
it, the maintainer labels the issue `stable`, and the pull request that closes the gate may merge.
Its ADR records what is now promised.

This is Rust's route on a smaller scale: a stabilisation report, a final comment period, then a
change that moves the feature from the unstable list to the accepted one
([rustc guide](https://rustc-dev-guide.rust-lang.org/stabilization-guide.html)).

**The way out.** A gated feature that does not earn promotion is changed or removed. A feature that
has sat behind a gate for six months is reviewed: promote, change or remove. How much warning a
removal gives belongs to the deprecation policy (proposal 6).

**The 49 already there.** They are not promoted in bulk. The spine lists them by feature, and each
goes through this bar when someone makes the case. Their time counts from their last breaking
change, candidates included.

---

## 7. D5. Proposal stages

### D5.1 The labels

| Label | Meaning | Who moves it on |
|---|---|---|
| `proposal` | open for discussion | the maintainer |
| `accepted` | approved to build, behind its gate | the pull request that ships it |
| `implemented` | merged and experimental | whoever posts the stabilisation report |
| `stabilising` | promotion proposed, comment period running | the maintainer |
| `stable` | the promise applies; the issue is closed | |
| `declined` | will not be built; closed, with the reason | |
| `postponed` | a good idea with a condition to wait for; stays open, naming the condition | the maintainer |

An issue carries exactly one of these. Today's convention keeps `proposal` beside `accepted`, so the
seven open proposals lose the first label when this lands.

### D5.2 Which issue carries the stage

The stage belongs to the **feature**, so one issue carries it from start to finish:

- **A gated single proposal** stays open after its pull request merges. That request says
  "Part of #n" and the label becomes `implemented`. The stabilisation request closes it.
- **A track** uses its spine. Slices close as they do today. The track retires when its feature is
  stabilised or removed, and does not count as in build while it waits.
- **Anything ungated**, such as a fix, tooling or an internal change, keeps today's route and closes
  on merge. It never sees the last three stages.

### D5.3 One final comment period, when the promise attaches

A comment period of seven days runs before a promise is made, and only then:

- before `stable`, for a gated feature;
- before `accepted`, for a change that adds to `foundations`, `stable-core` or `stable-platform`
  ungated, or that touches `state`.

Accepting a **gated** feature needs no comment period, because nothing is promised yet. The process
review asked for one before both decisions; this moves it to the one that cannot be taken back. A
comment on the issue starts it, stating the intended outcome and the end date. A security or
soundness fix may skip it and says so.

A workflow could enforce the dates. Start without one: the issue's own timeline is the record.

---

## 8. Slices, and the rule until they land

| Slice | What | Needs |
|---|---|---|
| S0 | Inbound email gated as `bynk.email` (Q4), in the next release: #5619 | nothing |
| S1 | The registry remembers closed gates (D1.3), and types share their item's gate (Q5) | this doc |
| S2 | `ungated:` and `stabilises:`, the registry comparison and the corpus rule in `check-pending` (D3) | S1 |
| S3 | Labels, the two issue templates, and the proposals, tracks and pending READMEs (D4, D5): #5629 | this doc |
| S4 | Package diagnostics, `bynk add` and `bynk publish` (D2): #5632 | S1 |
| S5 | The gates on the registry's package pages (`bynk-lang/packages`): #5634 | S4 |

**The hold is lifted** by S2 (#5626). It read as follows.

**Until S2 lands: hold.** No new language feature and no new stable item merges. Fixes, tooling,
docs, internal work and changes to features already behind a gate carry on. S2 lifts the hold,
because from then on CI asks the question.

**What the hold and the new default affect:**

| Work | Effect |
|---|---|
| Named arguments and defaults (#4194) | Held. Needs a gate, or an `ungated:` reason |
| Refinement messages from `ValidationRule.message` (#5350) | Held, if its proposal adds a public item |
| Calling an agent from a `fn` (#5534) | Its doc says "experimental" but names no gate. S1 of that track names one |
| Agent capability encapsulation (#5543) | The same |
| Envelope refinement S5 to S9 (#918) | Its doc and the 1.0 definition say S5 and S6 are Foundations "from the release that ships them". That becomes the release that *stabilises* them (Q7) |
| Agent alarms (#3934, settling) | Adds its gate while it settles. It writes agent state, so D3.4 applies |
| Flagship flags (#5374), inbound TCP (#5369) | Labelled `accepted`, titled "parked". They become `postponed` |

---

## 9. Questions, all decided

The maintainer accepted every recommendation on 24 December 2026.

- **Q1. What are gates called?** (a) Keep the dotted names, `bynk.html.typed`. (b) Short names,
  `typed-html`, as the process review sketched. **Recommended: (a).** Eight shipped in 1.0.0 and are
  in people's manifests, and one form then serves language features and library items alike. **Decided (24 December 2026): (a).**
- **Q2. What needs a gate by default?** (a) Language features only. (b) New standard-library items
  too. **Recommended: (b).** The promise on a stable capability is as hard to take back, and new
  platform capabilities already arrive this way. **Decided (24 December 2026): (b).**
- **Q3. Who opts in when a package uses a gated feature?** (a) The project that depends on it, as
  today, with a better message. (b) The package alone. (c) Nobody: publishing is refused.
  **Recommended: (a)**, for the reasons in D2. **Decided (24 December 2026): (a).**
- **Q4. What happens to inbound email?** (a) Gate it as `bynk.email` in the next release. A program
  that uses it needs one line in `bynk.toml`. (b) Declare it stable as it is. (c) Leave it ungated
  and documented as experimental. **Recommended: (a), soon.** The docs have always called it
  experimental, so nothing promised is broken, and each week adds programs that would notice. (b) skips
  the bar this track sets, and (c) keeps the stability page untrue. **Decided (24 December 2026): (a).**
- **Q5. Are the types of an experimental item experimental?** (a) Yes: a type that only
  experimental items use shares their gate, and the compiler refuses it without one. (b) No: they
  are stable, as the code's tests say. **Recommended: (a).** The docs already say so, `R2Object` is
  of little use without `R2`, and (b) would freeze the shape of a capability that is meant to be free
  to change. A program that names such a type without the gate needs one line in `bynk.toml`.
  **Decided (24 December 2026): (a),** in S1 and as early a release as it can make.
- **Q6. How long behind the gate?** **Recommended: 30 days and two releases since the last breaking
  change.** With a release at least every two weeks the two usually coincide. The clock restarts
  when the feature breaks, so it measures how settled a feature is and not how old.
  **Decided (24 December 2026): as recommended.**
- **Q7. Do the envelope slices join Foundations when they ship, or when they stabilise?**
  **Recommended: when they stabilise.** It amends the 1.0 definition's note of
  21 December 2026, which was written before gates applied to the language.
  **Decided (24 December 2026): when they stabilise,** and the definition is amended with this doc.
- **Q8. Does a gate excuse a feature from keeping stored data readable?** **Recommended: no**
  (D3.4). Opting in to a changing API is not agreeing to lose data. **Decided (24 December 2026): no.**
- **Q9. Where does the comment period sit?** (a) Once, when the promise attaches. (b) Before both
  `accepted` and `stable`, as the process review had it. **Recommended: (a)** (D5.3). **Decided (24 December 2026): (a).**
- **Q10. Is the hold in §8 right?** It lets work on already-gated features continue, which is a
  little wider than "fixes only". **Recommended: yes**, since such work adds no promise.
  **Decided (24 December 2026): yes.** The hold is in force from that date.

## 10. Risks

| Risk | Mitigation |
|---|---|
| Everything stays experimental for ever, and the promise covers less and less | The six-month review in D4, and the spine's list of what is waiting |
| `allow` lists grow long and nobody reads them | One gate per feature, and stale entries warn |
| A gate leaks: some path uses the feature unrefused | Each gate has a negative fixture for every form it covers, as `3927_*_gate` does. Q5 closes the known leak |
| `ungated:` becomes a habit | It is written in the pending file, so it is reviewed, and it starts a comment period (D5.3) |
| One maintainer's comment period is a formality | It is still seven days in which to change their mind, which is most of its value today |

## 11. Out of scope

The deprecation policy (6), the "How Bynk evolves" page (12), the extension's version line (11) and
two tiers of decision record (9). They follow this track, in that order.

## 12. Docs delta

- `reference/stability.md` and the Stability section of `reference/bynk-capabilities.md`: closed gates,
  types, and what a dependency's gate means (S1, S4).
- `reference/tooling/manifest.md`: `[unstable]` covers language features, not only "standard-library
  items", and what the three states report (S1).
- `reference/inbound-email.md` and its guide (S0), and the package guides (S4).
- `design/proposals/README.md`, `design/tracks/README.md`, `design/pending/README.md`, both issue
  templates and the pull request template (S2, S3).
- **Hover and completion** already mark an experimental item, and gain the types (S1). **Semantic
  tokens and signature help** are unchanged, because a gate changes no syntax.
