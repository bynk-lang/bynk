# Release versioning and compatibility: versions at releases, changes classified by promise, a frozen compatibility corpus, and an edition key

- **Status:** Settled (12 December 2026; the soundness exception added 21 December 2026). The
  maintainer gave the five directions in §2 and decided every question in §9 as recommended. Spine: [#5564](https://github.com/bynk-lang/bynk/issues/5564).
- **Theme:** the release and compatibility machinery that the 1.0 promise needs, built before
  1.0.0 is tagged. It changes how the stamp numbers increments, what a pending file declares, what
  CI holds every change to, and what `bynk.toml` reserves. It realises
  [`../bynk-1.0-definition.md`](../bynk-1.0-definition.md) (Gate 1 and the stored-state carve-out)
  and revises Parts 1 and 4 of [`../bynk-release-discipline.md`](../bynk-release-discipline.md).
- **Posture:** Feature track per [ADR 0076](../decisions/0076-feature-track-posture.md). It
  qualifies on all three axes: it spans several increments (§8); its shape was not settled until §9
  closed; and it is the boundary that keeps the stability promise, so a wrong shape lets a 1.x
  release break adopters' code or data without anything going red.
- **Not a build authorisation.** Merging this doc settles direction. Each slice in §8 is cut as an
  ordinary increment proposal, a sub-issue of the spine.
- **Interlock:** the [CI/CD redesign](ci-cd-redesign.md)'s one-action release (its D1) is the
  release mechanism this track's versioning feeds. This track decides *what* a release is numbered
  and *what* it is checked against; the redesign decides *how* the run that cuts it works. Where
  both touch `cargo xtask stamp`, §7 says who owns which part.

Facts about the repository are taken from `main` at `69785f9a`, with a file reference.

---

## 1. The problem

The workflow was built for a language whose only consumer is its own corpus, and it is very good
at that. Four of its habits stop working once code the maintainer did not write depends on 1.0.

| # | Today | After 1.0.0 |
|---|---|---|
| 1 | The stamp gives every merged increment its own version (`xtask/src/stamp.rs`, `Version::next`): about 940 minors so far, and about 1,260 PRs merged in the 30 days to 12 December 2026 | A minor version per merge turns semver into a counter. An adopter cannot tell a release worth taking from a merge, and the release-discipline note that "the next increment stamps `1.0.1`/`1.1.0`" makes that the plan |
| 2 | A pending file's `level` is `minor` or `patch` (`design/pending/README.md`); `breaking:` is free text | Nothing records *which promise* a change touches, so nothing can refuse a breaking change to Foundations, a stable stdlib item or the stored-state encoding. The guard is a reviewer remembering |
| 3 | The 1.0 promise is prose in the 1.0 definition; the corpus that proves it is edited freely, because pre-1.0 every breaking increment rewrites it by hand (ADR 0123) | A 1.x change that breaks a 1.0 program goes unnoticed until an adopter reports it. The corpus that would catch it is the corpus each PR is allowed to edit |
| 4 | `bynk.toml` refuses an unknown `[project]` or `[package]` key (`bynk-project/src/paths.rs`, `UnknownTableKey`) and has no notion of edition | A future change to Foundations has only one vehicle: 2.0. An edition key added later cannot be read by any 1.x toolchain released before it |

## 2. The maintainer's directions

Given on 12 December 2026, after the post-1.0 process review. The general posture: after 1.0,
development slows down and becomes more conservative, and releases come more often.

1. **Versioning.** Public versions move only at releases. Between releases `main` reads
   `1.N.0-dev`.
2. **Cadence.** Release from `main` whenever it is green and holds something worth shipping, and
   at least every two weeks. No release branch.
3. **Release candidates.** Only for a minor that touches `foundations`, `stable` or `state`
   surface; every other release ships directly.
4. **Editions.** Reserve an optional `edition` key in `bynk.toml` before 1.0.0.
5. **Track cap.** At most three tracks in build at once.

Directions 1 and 4 are this track's core. Direction 3 depends on the classification in D2. Direction
2 is mostly the CI/CD redesign's to build, and this track only rewrites the release-discipline text
that describes it (S5). Direction 5 is a process rule, recorded in `tracks/README.md` by S5 and not
otherwise built.

---

## 3. D1. Versions are assigned at releases, not at merges

### D1.1 What the stamp does after this track

The stamp keeps everything it does today **except** move the workspace version:

- It still runs on every merge, assigns ADR numbers in merge order, writes the ADR files and index
  rows, writes the changelog row to `reference/releases/unreleased.md`, writes `breaking:` notes to
  `reference/upgrading.md`, consumes `probes:` and `raises:`, updates `design/stamped.txt`, and
  deletes the pending file.
- It no longer calls `scripts/bump-version.sh`. A changelog row carries the PR number instead of a
  version. An Upgrading entry sits under an **Unreleased** heading until a release names it.
- The ledger line in `design/stamped.txt` records the increment's `level` and `surface` in place
  of a version (`level=minor surface=stable-core,tooling`), with the PR number. The pending file is
  deleted as today, so the ledger is where the release run reads them back (D1.3, D2.4). Only the
  stamp writes the ledger, so no PR conflicts on it, and the release run rewrites nothing in it.

### D1.2 What `main` reads between releases

`main`'s workspace version is the **next minor with a `-dev` pre-release**: after `1.0.0` is
tagged, the release run sets `main` to `1.1.0-dev`. During the candidate series, from the first
candidate after S1 (§9 Q1) until 1.0.0, `main` reads the last candidate with a `.dev` suffix:
after `1.0.0-rc.3` is cut, `1.0.0-rc.3.dev`, which semver orders after `rc.3` and before both
`rc.4` and `1.0.0`. `bynk --version` prints it with the build id
(`bynk/src/build_id.rs`), so a binary built from `main` is never mistaken for a release.

The choice of the next *minor* rather than patch is deliberate: semver orders `1.1.0-dev` after
every `1.0.x`, so a `main` build compares newer than any patch released from it. If the release
turns out to be a patch (D1.3), the release run cuts `1.0.1` and `main` stays at `1.1.0-dev`.

### D1.3 How a release picks its number

The release run reads the ledger lines (D1.1) stamped since the previous tag:

- any `level=minor` line → the next minor (`1.1.0-dev` → `1.1.0`);
- only `level=patch` lines → the next patch of the previous release (`1.0.0` → `1.0.1`);
- a new `level: major` (D2.3) → the next major, and only on the 2.0 line.

The run then sets `main` to the next `-dev`. A release candidate (direction 3) is `1.1.0-rc.N` cut
from the same commit; the stamp no longer counts candidates per merge as it does in the current RC
phase (`Version::next` from `rc.N`), because candidates, like releases, are cut deliberately.

### D1.4 Where a `-dev` version is read today

Every reader of `CARGO_PKG_VERSION` must accept `1.N.0-dev`. Known readers:

| Reader | What it does with the version | Needs |
|---|---|---|
| `bynk-project/src/packages.rs` (`TOOLCHAIN_VERSION`) | refuses a package whose `[package] toolchain` minimum is newer | semver orders a pre-release below its release, so a `1.1.0-dev` build would refuse a package that requires `1.1.0`; Q2 decided that a `-dev` build compares as its release |
| `bynk/src/book.rs` | names the Book version in output and the MCP tool | prints as is |
| `bynk/src/deploy/move_apply.rs` | records the `bynk` version in the deploy ledger | prints as is |
| `bynk/src/build_id.rs` | hashes it into the build id | none |
| `scripts/ci/release-version.sh`, `xtask/tests/docs_consistency/doc_version.rs` | parse versions; banners keep `MAJOR.MINOR` | accept `-dev`; the banners stay on the last release, because the site deploys from `main` (S1) |
| `bynk/src/registry/select.rs` | skips a registry version whose minimum `toolchain` is newer | as `packages.rs` |
| `bynk/src/upgrade_notes.rs` | prints the Upgrading entries up to the running version | adds the Unreleased entries, which a `-dev` build has |
| `vscode-bynk` `bynkServerMinVersion` and its too-old prompt | compares a server's version | none: it compares `MAJOR.MINOR.PATCH` and ignores a suffix |

Slice S1 searches for any other reader before it changes the stamp.

---

## 4. D2. Every change declares the promise it touches

### D2.1 A `surface:` key in the pending file

A new required key, `surface:`, names the tier of the 1.0 promise the change touches. More than
one may be listed, comma-separated.

| Value | Covers | Promise in 1.x |
|---|---|---|
| `foundations` | the Foundations layer as the 1.0 definition lists it | source keeps compiling, with its documented semantics; breaking is a 2.0 event |
| `stable-core` | stable stdlib kernel and commons (L0 built-in types and kernel methods, L1 `bynk.*` commons) | as Foundations |
| `stable-platform` | stable capabilities and platform adapters (L2 the `bynk` surface, L3 such as `bynk.cloudflare`) | additive-only, with the platform carve-out |
| `state` | a change to how an existing stored class is encoded (ADR 0538). A new class, or a new field written by an additive change that the encoder already handles, is not `state` | changes only with a generated re-encoding step |
| `wire` | the published cross-context wire format | follows its own version |
| `experimental` | anything behind `[unstable] allow`, or a gated language feature | none |
| `tooling` | CLI flags and output, LSP, formatter, editor-facing protocol, `bynk.toml` | versioned with the toolchain; not frozen, but a change is noted |
| `internal` | emitted TypeScript, compiler internals, CI, docs-only | none beyond documented behaviour |

### D2.2 What the check enforces

`cargo xtask check-pending` (which CI already runs on every PR and in the merge queue) gains rules
that combine `surface:` with `breaking:`:

1. `breaking:` with `foundations` or `stable-core` is refused on the 1.x line, unless the file
   carries `soundness:` naming the documented guarantee the checker failed to enforce (the
   soundness exception in the 1.0 definition; amended 21 December 2026). `carve_out:` does not
   change that.
2. `breaking:` with `stable-platform` is refused unless the file carries `carve_out:` naming the
   platform change, which the release note then quotes.
3. `state` always requires a `reencodes:` key naming the classes whose generated re-encoding step
   ships in the same PR. With the step shipped the change is not breaking, so `state` with
   `breaking:` is always refused.
4. `wire` with `breaking:` requires the wire-format version to move in the same PR. An additive
   change does not, as the format's own rules allow it within a version (settled in S2).
5. A `surface:` value that this table does not list is refused, as an unknown key is today.
6. `experimental`, `tooling` and `internal` may carry `breaking:` freely; it is still written to
   the Upgrading page.

These are checks on what the author declares. The compatibility corpus (D3) is the check on what
the code does, so a change that misdeclares its surface still goes red there.

### D2.3 `level: major`

`level` gains `major`, accepted only when the workspace is on a 2.0 development line. Until then
it is refused, with a message pointing at this doc.

### D2.4 Release candidates follow from it

Direction 3 becomes mechanical: a release whose ledger lines include `foundations`,
`stable-core`, `stable-platform` or `state` and whose level is minor is cut as `rc.1` first. The
release run reads the lines and says so.

---

## 5. D3. A compatibility corpus that is never edited

### D3.1 What it holds

A new directory, `bynk-tests/compat/` (§9 Q4), with one subdirectory per release
that added to it, starting with `1.0.0/`:

- **Source.** The examples in `examples/`, the first-party application `bynk-lang/shop` as a
  vendored copy (`bynk-lang/github-hooks` needs `[unstable]`, so rule 5 of D3.2 leaves it out), and a chosen sample of the
  positive fixtures that exercise each Foundations construct the 1.0 definition lists. Each is a
  whole project with its `bynk.toml` and lock, and with any registry package it depends on
  vendored into the same directory by the generation step, so the corpus never needs the network.
- **Stored state.** For each agent class in that source, records written by the 1.0.0 encoder,
  produced once by a generation step and committed.
- **Expectations.** That each project checks clean and its tests pass; that each stored record,
  loaded by the current build, yields the value the 1.0.0 build wrote. Loading runs the chain of
  generated re-encoding steps (D2.2 rule 3) from the record's `__v` version to the current one,
  exactly as a deployed agent does, so a legitimate `state` change keeps the corpus green.

### D3.2 The rules

1. A file under `bynk-tests/compat/<version>/` is never changed or deleted once that version is
   tagged. A check fails any PR whose diff touches one. Only a 2.0 line may retire a directory.
2. Each later release may add a directory of its own, for surface that became stable in it.
3. Every PR runs the corpus with the PR's build: `bynk check`, `bynk test` (unit tier, no network),
   and the stored-state decode. A failure names the corpus project and the release it was frozen at.
4. **Known changes.** A fix that must ship in 1.x and changes a corpus outcome is limited to a
   security fix, a platform change under the carve-out, or a soundness fix under the 1.0
   definition's soundness exception (amended by the maintainer, 21 December 2026). It is listed in
   `bynk-tests/compat/known-changes.toml`, outside every frozen directory: the corpus project, the
   expectation that changed, the PR, the ADR that records the decision, and the release note that
   tells adopters. The check accepts exactly the listed change and nothing else. An entry needs the
   maintainer's approval on the PR, and every other behaviour change to a corpus program waits for
   2.0 or a new edition that the corpus does not use.
5. An `experimental` construct may not appear in the corpus, since it carries no promise. The
   generation step refuses a project that needs `[unstable] allow`.
6. A warning (a deprecation, ADR 0117) is allowed: the corpus checks that a program still
   compiles, not that it compiles silently.

### D3.3 Why vendored copies, not the live repositories

The point is that the source is the source 1.0.0 shipped. A live repository moves with the
language, and would be upgraded the moment it broke, which is exactly the report the corpus exists
to produce in the PR instead.

---

## 6. D4. An optional `edition` key, reserved before 1.0.0

### D4.1 The key

`[project]` and `[package]` both accept `edition`, a string. From 1.0.0 until a second edition is
decided, the toolchain knows one value, `"2027"` (the 1.0 edition, §9 Q5), and treats an absent key as that value. Any other
value is refused, with a message that names the editions this toolchain knows. `bynk new` writes the
key, so new projects declare it from the start.

### D4.2 What it does in 1.x

Nothing, until a future decision uses it. Reserving it now means a 1.x toolchain can later accept a
second edition that changes a Foundations construct for projects that opt in, while every project on
the 1.0 edition (declared or absent) keeps the 1.0 meaning. Without it, the only vehicle for such a
change is 2.0.

### D4.3 Per package

An edition belongs to the package that declares it, not to the build: a dependency is compiled
under its own edition. Reserving the key on `[package]` as well as `[project]` keeps that open; no
code depends on it until there is a second edition.

### D4.4 Why before 1.0.0

`bynk.toml` refuses unknown keys. If `edition` arrived in 1.3, every 1.0 to 1.2 toolchain would
refuse a manifest that declares it, so a package could not declare an edition and still support the
toolchains it supported before. Reserving it in 1.0.0 makes it readable by every 1.x toolchain.

---

## 7. Interlock with the CI/CD redesign

| Concern | Owner |
|---|---|
| The stamp stops bumping the version; rows carry PR numbers; `-dev` versions | this track (S1) |
| The release run picks the number from the stamped rows and sets `main` to the next `-dev` | this track specifies (D1.3); the redesign's D1 implements it in the release run |
| Candidates only for stable-surface minors | this track specifies (D2.4); the redesign's release run reads it |
| The release run itself: page, tag, publish, resume | the redesign |

If the redesign's release slices land first, S1 adds the number-picking step to their run. If S1
lands first, the number-picking step is a small `cargo xtask release-version` command the current
release procedure calls by hand.

---

## 8. Slice plan

| Slice | What | Depends on |
|---|---|---|
| S0 | The ADRs: D1 (versions at releases), D2 (surface classification and its rules), D3 (the frozen corpus), D4 (the edition key) | this doc merged |
| S1 (#5577, done) | Stamp without bumping; `-dev` versions on `main`; every `CARGO_PKG_VERSION` reader accepts them; the number-picking command | S0 |
| S2 (#5568, done) | `surface:` in pending files, the `check-pending` rules, `level: major` refused, the PR template and proposal template updated | S0 |
| S3 (#5565, done) | The edition key in `[project]` and `[package]`, written by `bynk new`, documented in the manifest reference | S0 |
| S4 (#5573, done but for the final snapshot) | The compatibility corpus: the generation step, the 1.0.0 snapshot (taken from the last candidate and re-taken at 1.0.0 if anything moved), the immutability check, the CI job | S0; snapshot at 1.0.0 |
| S5 (done) | Docs: release discipline Parts 1 and 4 rewritten for directions 1 to 3, `design/README.md`'s "Versioning & release", CONTRIBUTING's "pre-1.0" wording, and the three-tracks-in-build rule in `tracks/README.md` | S1, S2 |

S0 does not ship on its own: each ADR lands with the slice that needs it (D1 with S1, D2 with S2,
D3 with S4, D4 with S3), as ADR 0076 allows.

S3 must land before 1.0.0 is tagged (D4.4). S1 and S2 should, so that the candidates after S1
prove the new numbering before 1.0.0 (§9 Q1). S4's snapshot is taken from the 1.0.0 tree, so its job can land in an RC and
its directory is committed with the 1.0.0 cut.

---

## 9. Open questions

All six were decided by the maintainer on 12 December 2026, as recommended.

- **Q1. When does the stamp stop bumping: now, during the candidate series, or at 1.0.0?**
  **Decided (12 December 2026):** at the next candidate after S1 merges. The candidate series is already counted by
  deliberate cuts in practice, and starting now gives the release run a few candidates to prove
  D1.3 before 1.0.0.
- **Q2. How does a package's `toolchain` minimum compare with a `-dev` build?** Options: (a) strict
  semver, so `1.1.0-dev` is below `1.1.0` and refuses a package that requires it; (b) compare a
  `-dev` build as its release. **Decided (12 December 2026): (b).** A contributor building `main` is building the next
  release, and refusing packages written for it would be surprising; a release build is never
  `-dev`, so adopters see no difference.
- **Q3. Should `surface:` be inferred where it can be?** A PR that touches only `.github/`,
  `design/` or `site/` could default to `internal`. **Decided (12 December 2026): no inference;** the key is required
  and one word, and an inferred tier is the kind of silence the templates already treat as an
  oversight.
- **Q4. The corpus's location and name.** `bynk-tests/compat/<version>/`, beside the
  other suites, so its CI job reuses the test harness. **Decided (12 December 2026).**
- **Q5. The 1.0 edition's name.** Options: the year 1.0.0 ships (`"2027"`), or the major (`"1"`).
  **Decided (12 December 2026): the year.** S3 lands before 1.0.0 and writes the literal, so it is
  fixed now as `"2027"`: the eight-week candidate window from `rc.1` (11 December 2026) runs into
  February 2027. *Amended 24 December 2026:* 1.0.0 was tagged and published on that day, before the
  year in its edition's name, and was not renamed first. The maintainer decided to keep `"2027"`: it is
  a label, and changing it now would break every manifest that declares it. Editions are meant to outlive majors (a 2.0 can still accept the `"2027"`
  edition), and naming them by major would suggest otherwise.
- **Q6. How much of the positive fixtures goes into the corpus?** All of them would freeze
  thousands of files and slow every PR. One fixture per Foundations construct the 1.0
  definition lists, chosen in S4 and listed in its proposal, plus the examples and the two
  applications. **Decided (12 December 2026).**

## 10. Risks

| Risk | Mitigation |
|---|---|
| A misdeclared `surface:` lets a breaking Foundations change through the D2 check | The corpus (D3) runs the code, not the declaration |
| The corpus grows slow | Unit tier only, no network; one fixture per construct (Q6); measured in S4 against the redesign's D11 budget |
| A `-dev` version confuses a tool outside this repository | D1.4's table, a search in S1, and `-dev` builds are never published to crates.io or npm |
| A platform change forces a stable L3 break | `carve_out:` in D2.2, quoted in the release note, as the 1.0 definition already allows |
| The corpus freezes a bug | A behaviour fix that changes a corpus program's output is a breaking change under the promise, which is the point. A security fix, a platform carve-out or a soundness fix that must ship goes through `known-changes.toml` (D3.2 rule 4); anything else waits for 2.0 or a new edition |

## 11. Out of scope

- The release run's mechanics (the CI/CD redesign).
- Feature gates for language features, a stabilisation step, proposal stages, a deprecation policy,
  two tiers of ADR, and the extension's own version line. These were agreed in direction as 1.x
  work and are proposed separately.

## 12. Docs delta

- `bynk-release-discipline.md` Parts 1 and 4, `design/README.md` "Versioning & release", and
  `design/pending/README.md` (S1, S2, S5).
- The manifest reference gains `edition` (S3); the Book's Releases and Upgrading pages explain the
  `-dev` version and the Unreleased heading (S1).
- CONTRIBUTING drops "Bynk is pre-1.0" at 1.0.0 (S5).
- No change to hover, completion, semantic tokens or signature help: nothing here is language
  surface. The `edition` key is a manifest key, and the manifest schema (`manifest_schema.rs`)
  carries it for the editor's TOML completion.
