# Increment proposals

A proposal is a **transient input** to an increment, not a durable artefact: the
durable record of a landed increment is the code and its fixtures, the
[normative spec](../../site/src/content/docs/reference/spec/index.md) updated in place, the
[decision records](../decisions/README.md), and the **reader-facing book**
(`site/src/content/docs/book/` — guides, reference, tutorials, changelog, roadmap) left current
and reliable. The spec is normative; the book is what a newcomer or evaluator
actually reads, and it is part of the increment, not a follow-up.

Because a proposal is transient and discussion-shaped, its home is a **GitHub
issue**, not a committed-then-deleted file. Open one with the
[increment-proposal template](../../.github/ISSUE_TEMPLATE/increment-proposal.md)
and label it `proposal`. This directory is only for **long-form drafts under
active refinement** that benefit from line-by-line diffs before promotion (see
[Drafting](#drafting-long-form-proposals)); such a draft is named `draft-<slug>.md`,
is **not** committed, and is deleted once promoted to an issue.

## Stages

An issue carries exactly **one** stage label, so the tracker shows how far a feature has got:

| Label | Meaning | What moves it on |
|---|---|---|
| `proposal` | open for discussion | the maintainer accepts, declines or postpones it |
| `accepted` | approved to build, behind its gate | the pull request that ships it |
| `implemented` | merged and experimental | a [stabilisation report](#stabilisation) |
| `stabilising` | promotion proposed, comment period running | the maintainer decides |
| `stable` | the 1.x promise applies; closed | |
| `declined` | will not be built; closed, with the reason | |
| `postponed` | a good idea waiting for a condition that a comment names; open | the maintainer, when the condition is met |

**Fixes, tooling and internal work never see `implemented`, `stabilising` or `stable`.** Their issue
closes when the pull request merges, still labelled `accepted`. The longer route is for a feature
behind a gate: a language form, or a standard-library item or operation, that a project opts in to
with `[unstable] allow`. Every new one starts there
([`../pending/README.md`](../pending/README.md#the-public-names)). Issues closed before
25 December 2026 keep the labels they had.

A track's feature is staged on its spine ([`../tracks/README.md`](../tracks/README.md)).

### The comment period

A promise can't be taken back, so seven days pass between proposing one and making it:

- before `stable`, for a gated feature;
- before `accepted`, for a change that adds to `foundations`, `stable-core` or `stable-platform`
  without a gate, or that touches `state`.

A comment on the issue starts it, with the intended outcome and the end date. Accepting a gated
feature needs none, because nothing is promised yet. A security or soundness fix may skip it, and
says so. A proposal accepted before 25 December 2026 needs none if it ships behind a gate; if it
ships without one, the seven days run first.

## Lifecycle

1. **Propose.** Open an issue from the
   [increment-proposal template](../../.github/ISSUE_TEMPLATE/increment-proposal.md)
   (label `proposal`). A proposal that slices a [feature track](../tracks/README.md)
   is opened as a **sub-issue of the track's spine issue**, citing the track doc
   and its foundational ADRs — the spine's sub-issue checklist is the track's
   live slice status (ADR 0167). It is the sign-off artefact: the design forks marked
   `[DECISION]` with recommendations, the risks, a sketch of the spec delta, and
   a **docs delta** — which book pages the increment adds or changes (see
   [Documentation is part of done](#documentation-is-part-of-done)). A proposal
   with no docs delta must say *why* the book is untouched; silence is treated as
   an oversight, not a no-op. Do **not** pre-allocate the increment's version or
   ADR number — both are assigned at implementation (cite only *shipped*
   versions/ADRs as provenance). **Accepting the issue (label `accepted`) is the
   approval to build.**
2. **Implement.** The increment consumes the proposal: the grammar/compiler
   change with fixtures, the spec chapters updated in place, a decision record
   per language-defining call, the **book and changelog deltas** that keep
   `site/src/content/docs/book/` current and reliable, **the tooling deltas —
   explicitly naming hover, completion, semantic tokens, and signature help**
   (a construct a language slice adds or changes must say what each of the
   four does now, even if the answer is "unchanged, because …"; silence is
   treated as an oversight, the same rule the docs delta above holds itself
   to — see [ADR 0156](../decisions/0156-editor-surface-tracks-language.md)),
   and — for a language/tooling increment — the version bump
   (`scripts/bump-version.sh` — see
   [Versioning & release](../README.md#versioning--release)). The book delta
   is a completion criterion, not optional polish. A docs-only increment carries
   **no version bump**: there is no language or tooling artefact to version, and
   the book's own currency banner is advanced to whatever version it now
   describes, not to a new one of its own.
3. **Close, or wait behind the gate.** A gated feature's PR says `Part of #<n>`: the
   issue stays open, its label becomes `implemented`, and the PR that
   [stabilises](#stabilisation) the feature closes it. Any other implementing PR
   closes the proposal issue with `Closes #<n>` —
   no manual delete step, and the issue↔PR↔commit links are automatic. The
   issue's full history stays on the tracker (closed, not deleted), so an ADR can
   cite `proposed in #<n>` as **durable plain-text provenance** — an issue number
   resolves forever, unlike a proposal file path. On merge, a language/tooling
   increment is tagged `vX.Y.Z`; a docs-only increment is **not tagged** — it
   ships with its PR and bumps nothing.

## Stabilisation

Leaving the gate is when the promise attaches, so it is a decision and a pull request of its own. A
feature being finished, or its track being done, never implies it. All six of these must hold:

1. **Time.** At least 30 days and two releases since the feature last broke, candidates included.
2. **Use.** A real program uses it: an adopter's, or one of ours that is deployed. A fixture or an
   example does not count.
3. **What changed** since it was accepted is written down, with what was learned.
4. **Docs and tooling are complete**: spec, reference, guide, hover, completion, semantic tokens and
   signature help.
5. **Corpus coverage.** A program in the [compatibility corpus](../../bynk-tests/compat/README.md)
   uses it with no opt-in.
6. **No open bug** that could need a breaking fix.

### The proof

Those six are the same for every feature. Each feature also has a proof of its own, in four parts:

1. **Claim.** One sentence that could turn out to be false.
2. **Real use.** The deployed program that relies on it, by name.
3. **Live check.** What must be seen on Cloudflare itself, because a local test can't show it. Use in
   production counts. A feature that exists only at compile time needs none, and says so.
4. **Way out.** The result that would make us change or remove it.

It is written on the feature's issue before the evidence is gathered: for a new gated feature, by the time
its pull request merges. The issue is then where the evidence is recorded. A feature may leave its gate
only when its claim has held, in the use and the live check it names.

### The report

To propose it, post this on the feature's issue and change the label to `stabilising`:

```markdown
## Stabilisation report: `bynk.<gate>`

- **Promise:** the tier it joins (`foundations`, `stable-core` or `stable-platform`), and exactly
  which forms and names it covers.
- **Time:** gated since 1.N. Last breaking change: 1.N, on <date>, or none.
- **Claim:** <the claim, and how the evidence shows that it held>
- **Use:** <the deployed program, and how it uses the feature>
- **Live check:** <what was seen on Cloudflare, with the date and a link, or why none is needed>
- **Changed since it was accepted:** <what, and what was learned>
- **Docs and tooling:** <links>
- **Corpus:** <the program that will hold the promise>
- **Open bugs:** <links, or none>

Comment period: seven days, to <date>. Intended outcome: `stable` in 1.N.
```

If nothing changes the outcome, the maintainer labels the issue `stable` and the pull request may
merge. It moves the gate to `CLOSED_GATES`, declares `stabilises:` in its pending file, adds the
corpus program, and records in an ADR what is now promised. A minor with a promotion ships a release
candidate first.

**The way out.** A feature that does not earn its promotion is changed or removed. A removal follows
the [deprecation policy](#deprecating-something): a release warns first, at least 30 days before. One that has sat
behind its gate for six months is reviewed: promote, change or remove. The open gates and their review
dates are listed on [#5636](https://github.com/bynk-lang/bynk/issues/5636), and each release checks
the list for a date that has passed.

## Deprecating something

The policy users read is the Book's
[Deprecation](../../site/src/content/docs/reference/deprecation.md) page. A deprecation is an ordinary
increment, with a proposal of its own unless the proposal for the replacement already covers it. Its
pull request:

1. **Adds a warning** ([ADR 0117](../decisions/0117-non-failing-warning-channel.md)) with a code of its
   own, which names the replacement or says why there is none.
2. **Ships the fix** for `bynk check --fix` where the change is mechanical.
3. **Leaves the old form working** as documented, with its tests. The replacement of a stable item must
   itself be stable.
4. **Starts its `changelog:` row with `**Deprecated:**`**, which is how the release page lists it, and
   has no `breaking:`, because nothing breaks. It is `level: minor`, and its `surface:` is the tier of
   what it deprecates. For a promised tier the check also asks for `ungated:`: say that it is a
   deprecation and adds nothing.
5. **Adds a row** to "Deprecated today" on the Deprecation page, and marks the item where the Reference
   describes it.

Removing it is a second increment, with `breaking:`, which also takes the row off that page:

- **something stable** waits for the next major version;
- **something experimental** waits until at least 30 days after the first release that warned. Its gate
  closes as `removed`. A security fix or a platform change may go sooner, and its `breaking:` note says
  why.

## The showcase example

[`bynk-lang/showcase`](https://github.com/bynk-lang/showcase) is where people see a feature used the
way it is meant to be used, so each new one gets an example there. It checks its projects against a
released Bynk, so the example comes after the release that ships the feature, not with the pull
request that builds it:

1. **The proposal names it.** The docs delta says which project will show the feature, or
   "none, because …".
2. **An issue holds it.** When the feature merges, its author opens an issue on the showcase that
   links the proposal.
3. **It follows the release.** Once the showcase has moved to that release, the example arrives in a
   pull request of its own.

The example never holds up a release, or the showcase's move to one. The showcase lists every
experimental feature in `.github/coverage.toml`, with the project that shows it or the reason it has
none, and opens an issue when a release brings a feature that isn't there.

A showcase project is an example, so it is not the "real use" that [stabilisation](#stabilisation)
asks for.

## Drafting long-form proposals

A short proposal is written issue-native from the start. A large,
`[DECISION]`-heavy one benefits from line-anchored review and revision diffs that
an issue body does not give — draft it here as `draft-<slug>.md` (untracked),
iterate, then **promote the reviewed result to an issue** and delete the draft.
Drafting and the transient-tracking role need not use the same medium.

## Writing one

Write a proposal knowing it will be consumed, not maintained. State **deltas
and decisions** — what changes, the forks and their recommendations, what the
spec sections will say. Do **not** duplicate normative content (full grammar
productions, worked emission output): the normative prose is written once, in
the spec, during implementation. Duplicated content is how the retired
instalment documents drifted.

## Documentation is part of done

The spec proves the language is *defined*; the book is what makes it *usable and
trusted*. An increment that ships a feature but leaves the book stale has not
landed cleanly — to a newcomer or evaluator a self-contradicting book reads as
"not seriously maintained", which is the most expensive impression a pre-1.0
language can give. So every increment leaves `site/src/content/docs/book/` **current and reliable**.
Concretely, the implementing PR must, *where the increment touches them*:

- **Document new or changed surface in the book, not only the spec.** A new
  language/tooling feature gets its reference page **and** its guide entry — and,
  for a genuinely new *concept*, the "Understand" on-ramp, not just a "Do"
  recipe. The spec is for lookup; the guides are the learning path.
- **Keep currency claims true.** The "written against vX.Y" banners are advanced by
  the release tooling (`scripts/bump-version.sh`); the stamp adds the changelog row to
  `reference/releases/unreleased.md` from your pending file. The
  version the book *claims* to describe and the version it *does* describe must
  match.
- **Keep the roadmap honest in both directions.** Shipped behaviour must never be
  listed as "next/planned", and aspirational design must never be written in the
  present tense the book reserves for "what compiles today". Prefer naming
  *intent* over version-pinned milestones that rot on the next release.
- **Leave no dead links or stale framing.** Moving/renaming pages updates every
  inbound link (including the repo `README.md`) and any prose describing the docs'
  shape. The link-check / doc-example / spelling gates catch broken *references*;
  they do **not** catch a sample corrupted inside a code fence or a claim that
  silently went out of date — those are the author's responsibility.
- **Ship an explanation with each new error code.** A new *error* diagnostic
  code gets a curated `bynk explain` entry (`EXPLANATIONS` in
  `bynk-syntax/src/diagnostics.rs`): why the rule exists and a before-and-after
  example. The example is backed by a compiled pair under
  `bynk-tests/tests/fixtures/explain/<code>/`: `bad.bynk` and `good.bynk`, or,
  when the rule needs a second unit or a `bynk.toml`, project trees `bad/` and
  `good/` (never a mixture). The bad one must fail with that code alone,
  reported, in the file the compiler names, on a line the example marks `✗`;
  the good one must compile; and each line of the example must appear in the
  bad or the good program (`explain_examples.rs`). A multi-file example labels
  each snippet with a comment-only path line such as `// shop.bynk` (the file's
  path under `src/`, or `// bynk.toml`), and the lines under a label must be in
  that file. The example's layout is checked as it prints: a line inside a
  `{ … }` block must be indented past the line that opens it, so write leading
  spaces after a `\` line continuation as `\x20`, and a blank line as `\n\`
  (a line holding only `\` prints nothing). A blurb may name other codes in backticks, and each must be real. Warnings and
  internal codes may be left to the one-line registry summary. The `explained_codes` probe ratchets coverage
  upwards, and `explain_coverage.rs` fails a new error code that is neither explained nor
  named, with a reason, on its exception list; the backlog is tracked in #3163.
- **Keep examples consistent and compiling.** Snippets demonstrating the same
  thing use the same form; prefer `{{#include}}` from a compiled worked example
  over hand-written fences so CI keeps them honest and they cannot rot.

If the increment genuinely touches none of these (e.g. a pure internal refactor),
say so in the proposal's docs delta — an explicit "no book impact, because …"
rather than an absent section.
