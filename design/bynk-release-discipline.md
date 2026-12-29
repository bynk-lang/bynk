# Bynk — Release Discipline: Release Cadence, Doc-Truth Guards & the Compatibility Date

*Decision record for [#540](https://github.com/accuser/bynk/issues/540) §7(4), the
two bullets left after the [1.0 definition](bynk-1.0-definition.md): the **release
cadence** (Part 1; its monthly milestones were replaced on 12 December 2026) and
**README/about drift guards**. Fourth of the strategy
records. A strategy record, not a language-defining call. With this, §7(4) is
closed. Part 3, the Workers compatibility-date policy, was added later for
[#1677](https://github.com/accuser/bynk/issues/1677), because it rides on the
same releases. Part 4, the release-candidate phase, was added for
[#5338](https://github.com/bynk-lang/bynk/issues/5338).*

---

## Why these two go together

The [1.0 definition](bynk-1.0-definition.md) makes a **stability promise**. A
promise is only worth what the discipline behind it can *keep* and *prove*:

- **Keep it** — batch the merged increments into releases an outside
  upgrader can actually follow, with the migration written down (the *cadence*).
- **Prove it** — never let the docs claim something the compiler does not do,
  because *for a spec-first project, doc truth is the brand* (the *drift guards*).

Both are the release-discipline layer under the 1.0 definition: the machinery that
turns "Foundations is stable" from an intention into something a user can rely on
and verify.

## Part 1 — Release cadence

*Rewritten for the maintainer's directions of 12 December 2026
([retired track](archive/retired-tracks.md)). It was a monthly
milestone that rolled up a version for each increment.*

### The bind

Increments merge many times a day. That is the right grain for building the
language, and useless as an upgrade path: no one outside can read every merge
and thread every migration to move up. A long wait between releases is no better,
because a fix then sits on `main` where no adopter has it.

### The decision

**From 1.0, release from `main` whenever it is green and holds something worth
shipping, and at least every two weeks.** There is no release branch.

- **Only a release has a version** (ADR `versions-are-assigned-at-releases`).
  An increment is known by its pull request until a release carries it.
- **The increments decide the number.** Any `level: minor` makes the release a
  minor, and none makes it a patch. `cargo xtask release-version` reads it from
  the ledger.
- **A minor that touches a promised surface ships a candidate first.** That is one
  with an increment whose `surface:` is `foundations`, `stable-core`,
  `stable-platform` or `state`, and `cargo xtask release-version` then names
  `1.N.0-rc.1`. Every other release ships directly.
- **Each release carries what an upgrader needs:**
  1. *A cumulative migration note*, the net change from the previous release. An
     increment's `breaking:` note is stamped onto the Book's
     [Upgrading](../site/src/content/docs/reference/upgrading.md) page, the cut
     names its section for the release, and `cargo xtask release-notes` builds the
     release body's "Upgrading from vX" section from it (#3178).
  2. *A codemod, for the mechanical part of a breaking change.* Before 1.0, with
     the corpus the only Bynk source in existence, a codemod would "parse a retired
     surface forever for no caller"
     ([ADR 0123](decisions/0123-state-block-cutover-and-codemod.md)). With code
     outside the repository that flips: a change that breaks Foundations (rare, by
     the 1.0 definition) is expected to ship one.

How to cut one is in Part 4, "Versioning and publication". The steps are the same
for a release and for a candidate.

### Why at least every two weeks

Two weeks of changes are few enough to describe honestly, and a fix reaches
adopters without a special release. How increments are built and reviewed does not
change: an ADR for each call, and the spec updated in place. The release is what
keeps the 1.0 promise legible, because an adopter reads one note for each step and
runs one codemod for anything mechanical.

### Before 1.0: a release at each track retirement (#1673)

The monthly cadence was written down, but nothing said when a milestone was
due, and in practice none was cut after `v0.290.0` (2026-09-04), while `main`
moved on by more than a dozen versions.
[#1673](https://github.com/accuser/bynk/issues/1673) asked for the cadence to
be reaffirmed or replaced in writing.

**A calendar cadence is for 1.0 and after.** Before 1.0 it
doesn't fit. It serves an *outside* upgrader, and before
1.0 the only Bynk source is this repo's own corpus (the reasoning ADR 0123
applied to codemods). Work also lands in tracks, not months, and a release cut
partway through a track ships half of a change. **So before 1.0, a release is
cut when the work it ships is whole:**

1. **When a track retires.** The retirement PR is the point at which a track's
   slices are all merged and its spine closes, so the version on `main` after it
   merges is a coherent unit. The maintainer cuts its page in the Book first:
   `cargo xtask release-page --apply` turns the Book's Unreleased page into the
   page for the current version (#3868), adds its entry to the generated
   Reference sidebar and its route to the published-routes list (#4805), the
   other two things the site build needs for a new page. The cut's PR carries no
   `design/pending/` file, and nothing else merges between it and the tag. Then tag the merge
   commit (`git tag vX.Y.Z` on a commit whose CI is green and whose
   `Cargo.toml` version is the cut version). `release.yml` refuses a tag whose
   page, sidebar entry or route is missing (`site/scripts/check-release-cut.mjs`).
2. **When a user-facing fix needs to reach users** before the track it sits in
   retires: a broken download, a crash in a released `bynkc`, a security fix.
   That release is cut and tagged the same way as soon as the fix merges.
3. **What the tag does.** `release.yml` does the rest from the tag: it builds
   the binaries, cuts the GitHub Release, publishes the crates and the grammar,
   moves the VS Code extension's server pin to the new release, and tells the
   bynk-lang org canary, which re-runs the org's example and action
   repositories against it.
   **Binaries and runners (#4263, #5628).** GitHub's macOS runners are the
   scarcest it has (arm64 ones went unallocated for two attempts at v0.661.1,
   which left that GitHub Release unpublished), so a release uses one only for
   what has to run on a Mac. The `binaries` matrix builds both Apple targets on
   Linux, with zig as the C compiler and linker (`scripts/ci/apple-build.sh`;
   the versions are pinned in `tools.toml`). Apple's SDK is neither used nor
   downloaded: `scripts/ci/apple-link-stubs/` names the few system functions
   the binaries call. The build fails unless each binary is for its own
   processor, asks for the same oldest macOS as before (11.0 on arm64, 10.12 on
   Intel) and loads only libraries that every Mac has. `check-apple-intel` then
   runs the Intel binaries on a Mac, HTTPS and the Mac's own trust store
   included, and nothing is published until it passes. `check-apple-arm64` does
   the same for arm64, but no job waits for it, because no publishing step may
   depend on an arm64 macOS runner: if it fails, treat the arm64 binaries as
   broken and ship a fix. Two limits: the oldest macOS versions are declared,
   not tested, and a system function the binaries start to call has to be added
   to the stubs, or the link fails and names it.
   When the release has to repeat the macOS tests, `apple-tests` compiles them
   on Linux and the macOS leg only runs them. That leg keeps its name, `Test
   suite (macos-latest)`, which is how its result is matched with ci.yml's, but
   runs on the Intel runner (`macos-15-intel`). ci.yml's macOS leg, on `main` and
   in the nightly, does the same.
4. **What a release carries.** The cumulative migration note (above), covering
   the increments since the previous release, and the Workers
   compatibility-date review (Part 3).

At 1.0 this section gives way to the cadence above.

**What still depends on the cadence.** The extension's server pin used to: it
was rewritten to the workspace version on every increment, so between releases
it named a release that didn't exist. It now names the last shipped release, so
a long gap between releases leaves the extension *behind* rather than broken.
What a gap still costs is currency: the GitHub Release binaries, the crates on
crates.io, and the server the extension downloads all stay at the last release,
while the README's `cargo install --path` builds whatever is on `main`.

## Part 2 — Doc-truth drift guards

### The principle

For a spec-first project the documentation **is** the contract: the normative spec
defines the language, and the README and about pages are the first promise a
prospective user reads. A doc that lies — a front-page example that no longer
compiles, a feature blurb for a surface that was retired — is not a cosmetic bug,
it is a **broken promise on the most visible surface there is**. So doc truth is
guarded by CI like any other invariant.

### What is already guarded

The drift-guard pattern is well established, and the specific README/about failures
the review named are **already closed in code**:

- **`doc_examples`** compiles every `` ```bynk `` block in the Book, the Developer
  Documentation, the landing page, **and the root `README.md`** — the last added
  after the front-page showcase "had drifted through three syntax revisions before
  this gate covered it" (`bynk-tests/tests/doc_examples.rs`). The about pages live under
  `book/` and are covered by the same gate.
- **`doc_diagnostics`** checks that quoted diagnostic output matches the compiler;
  **`doc_version`** that version references do not drift; **`grammar_reference`**
  that the EBNF matches the tree-sitter grammar; **`decisions_index`** that the ADR
  index is complete by construction; **`legend_drift`** that the LSP legend and the
  VS Code extension agree; plus the sidebar drift guard in CI.

So the review's concrete complaints — a front-page example that did not compile,
and a README advertising a retired testing surface — have both been addressed. The
open work is the **policy**, not a missing example gate.

### The standing rule (the decision)

1. **Every high-visibility surface's compilable claims are CI-gated.** README,
   landing page, and about pages are in the `doc_examples` gate and stay in; any
   new front-facing surface that ships a `` ```bynk `` example joins the gate as it
   appears. A code fence on a front-door page is a promise, and promises are
   compiled.
2. **The per-increment doc-delta discipline extends to README + about prose.** An
   increment that retires, renames, or changes a user-facing surface updates the
   README and about pages **in the same PR**, the way it already updates the spec
   and the tooling — the drift-guard proposal-template line grows a
   "front-door prose" entry. This is what would have caught the "retired testing
   surface" blurb at the point it went stale.
3. **Prose that cannot be compiled is held by discipline, and converted to
   checkable references where feasible.** A natural-language "does the README lie"
   checker is not worth building. Instead: any prose claim that maps to a
   *checkable fact* — a diagnostic code, a CLI flag, an ADR status, a spec section
   — is preferred as a **guarded reference** (a link or an included snippet the
   existing guards already police) over free-floating prose. Un-mechanizable
   claims fall to the doc-delta review discipline of rule 2.

The line this draws: we **compile every example**, make the **doc-delta a required
part of every increment** for the front-door surfaces, and **prefer checkable
references over unguarded claims** — that is the extension of the drift-guard
pattern the review asked for, without pretending to mechanize prose.

## Part 3 — The Workers compatibility date

### The bind

Every generated `wrangler.toml` pins `compatibility_date` to one compile-time
constant (`COMPATIBILITY_DATE` in `bynk-emit/src/emitter/wrangler.rs`).
Cloudflare uses the date to fix the Workers runtime behaviour a Worker sees, so
moving it can change how deployed Bynk code behaves without any change to the
compiler's output. Until #1677 the only guidance was "bump cautiously", with no
trigger for a bump. The date stayed at `2024-11-01` for 23 months, falling
further behind the runtime that Cloudflare and the local `workerd` actually
test. The first review under this policy, at the `v0.303.4` release, moved it
to `2026-07-01`; the review at the Hyperdrive H0 work ([#3317](https://github.com/bynk-lang/bynk/issues/3317)) moved it to `2026-08-04`; the review at the toolchain-dependency sweep of 14 November 2026 moved it to `2026-08-11`, the newest date a wrangler released at least three months earlier (4.123.0, workerd 1.20260811.1) supports.

### The decision

**Review the date at each release (Part 1), and move it only once the workerd smokes pass on
the new date.** The recommended option of #1677's Decision A.

1. **Trigger.** Each release reviews the date. A review may keep the date when
   nothing is worth taking, and the release says so. The candidate is a date no
   later than any of:
   - the release itself;
   - the newest date the `workerd` behind the smokes' wrangler
     (`bynk-tests/tests/wrangler/mod.rs`'s `SPEC`) supports;
   - **the newest date supported by a wrangler released at least three months
     before the review** (the lag rule, added at the first review, #1731).

   The lag rule exists because **an older `workerd` refuses a newer date
   outright.** It doesn't fall back: `wrangler dev` exits with "This Worker
   requires compatibility date …, but the newest date supported by this server
   binary is …". A developer's wrangler is often older than the newest release,
   whether it's installed on `PATH`, pinned in the project, or extracted in the
   `npx` cache, which is keyed on the spec `wrangler@4` rather than the version
   it resolves to. A date only the newest wrangler supports would break
   `bynk dev` for all of them. Three months back keeps any wrangler from the
   last quarter working. Look the date up with `npm view wrangler time` and
   `npm view wrangler@<v> dependencies.workerd`: the `workerd` version
   `1.YYYYMMDD.n` names the newest date it supports.

   **The review also sets the wrangler minimum** (#1732): `WRANGLER_MIN`, beside
   `COMPATIBILITY_DATE`, is the oldest wrangler Bynk supports, and it is never
   older than the one whose `workerd` serves the date. It's currently `4.162.0`
   for `2026-08-11` (see *Dependencies until v1.0.0*, below, for why it
   is the newest wrangler and not the oldest that serves the date).
   `bynk doctor` warns about an installed wrangler below it, and `bynk dev`
   prints the same warning before serving. `bynk-emit/tests/compat_date_policy.rs` fails until this section,
   the doctor guide and the emission reference all name the current pair.
2. **Gate.** The bump lands as its own PR. Before it merges, the full suite runs
   with `BYNK_REQUIRE_WORKERD=1` on the new date, so the workerd smokes exercise
   the generated Workers under the new runtime behaviour. The PR lists the
   compatibility flags Cloudflare switched on between the two dates and says
   which of them, if any, the runtime or the emitted code depends on.

   **The default flag set is part of the review** (#1890).
   `DEFAULT_COMPATIBILITY_FLAGS`, beside `COMPATIBILITY_DATE`, lists the flags
   every emitted `wrangler.toml` carries ahead of a project's own
   (`bynk.toml`'s `[workers] compatibility_flags`). It's currently
   `global_fetch_strictly_public`, which makes a Bynk `Fetch` to a URL go over
   the public internet. The review checks each default against the new date:
   a flag the date now turns on is redundant and can be dropped, and a flag a
   new default would contradict needs an explicit decision.
3. **Record.** A bump changes what every deployed Worker runs under, so it
   carries a changelog entry. It needs an ADR only when a flag changes
   behaviour a Bynk program can observe.

### Dependencies until v1.0.0

**Until v1.0.0, Bynk tracks current versions of its toolchain dependencies, and
each release reviews them. Its first-party runtime dependencies are tracked too,
but only to versions that have had time to settle.** The review, beside the
compatibility date, is:

- **`WRANGLER_MIN`** moves to the newest wrangler (`npm view wrangler version`).
  No feature has a floor of its own: a feature that needs a particular wrangler
  (the `durable_object` container policy needs 4.136.0) is covered by the general
  one, and a test keeps it so. A raised floor is a `breaking:` line in the
  increment's pending file, because `bynk doctor`, `bynk dev` and `bynk deploy`
  start refusing or warning about an older wrangler.
- **The other toolchain dependencies** (the TypeScript floor, the Node floor, the
  miniflare and workerd pins, and the dev dependencies of the `@bynk/runtime`
  package, which are its test and type-check tools) move to their newest
  compatible release where that is safe. A major version, or a Node floor that
  would drop a Node still in support, is its own decision and is not part of the
  sweep. None of these ships into users' Workers, so none has a cooling-off
  period. Bynk's own packages are versioned with each release and are not part of
  this review.
- **Rust crates** are left to the normal dependency updates.
- **First-party runtime dependencies** are the third-party npm packages that ship
  into users' Workers or into their `bynk.lock` (`FIRST_PARTY_NPM` in
  `bynk-std/src/lib.rs`: `postal-mime`, `postgres`, `mysql2` and
  `@electric-sql/pglite`), as against the tools that build and run a project. The
  review moves each to the newest version of its major that has been **published
  for at least 14 days**. The age matters most for a package that parses or
  handles untrusted input (`postal-mime` reads inbound mail), but the rule does
  not depend on that: a package that does not is moved the same way. A major
  version is its own decision, as above.
  - **Exception: a security fix** may be adopted before the 14 days. The PR says
    so, and names the advisory and why waiting is the greater risk.
  - **Provenance.** A bump PR records the version's publish date, the package's
    changelog since the previous pin, and the limits or behaviour Bynk relies on
    that were checked against the new version (for `postal-mime`, the parser
    limits its module sets).
  - **Both places move.** A pin is held to the version in
    `bynk-emit/runtime/package.json` by `first_party_pins_match_the_runtime`, so
    a bump changes `FIRST_PARTY_NPM` and that file (and its lockfile) together.
    It also moves users' `bynk.lock` and installed package, so it carries a
    `breaking:` line for `--locked` builds.

This is a pre-1.0 policy: nothing outside this repository's corpus depends on an
older toolchain, so a floor that moves with the ecosystem costs less than
supporting a window of old versions. The toolchain tracks the latest because it
does not ship into users' Workers; the first-party runtime dependencies do, so
they get a cooling-off period and the toolchain does not. From v1.0.0 a floor
change follows the 1.0 stability promise instead, and this section gives
way to it.

The compatibility date does not follow the same rule: it still moves only by the
lag rule above, since a date only the newest wrangler supports would break the
developers whose wrangler lags, whatever the minimum says. The lag rule is the
reason the date can sit behind the minimum.

### Why at releases

A release is the point at which an upgrader already reads one cumulative note, so a runtime change belongs there, and not in a daily increment that
nobody outside reads. The smokes are the gate because they are the only tests
that run the generated Workers on the real runtime. A golden can't see a
runtime behaviour change, since the emitted `wrangler.toml` differs only in the
date.

## Part 4 — The release-candidate phase

*Added 11 December 2026 (#5338), from the maintainer's ruling on
[#3055](https://github.com/bynk-lang/bynk/issues/3055). The route itself, and why the
external bar is met on a series of candidates, is in
[`bynk-1.0-definition.md`](bynk-1.0-definition.md).*

The phase starts at `1.0.0-rc.1`, which is cut once the pre-1.0 programme
([#4093](https://github.com/bynk-lang/bynk/issues/4093)) and the three gates are done,
and ends only when 1.0.0 is tagged. At the 8-week limit the maintainer rules. If the evidence the 1.0 definition names is complete and accepted, 1.0.0 is cut. If not, the candidate series continues, and the maintainer records what is still required and sets the next review date. It sits
between Part 1's pre-1.0 releases and its cadence from 1.0.

### Versioning and publication

**These are requirements on the release tooling, and the tooling now meets them**
([#5346](https://github.com/bynk-lang/bynk/issues/5346)). The release workflow and scripts
were written for stable `X.Y.Z` releases; they now carry a candidate as a pre-release in
every channel:

- `scripts/bump-version.sh` takes `X.Y.Z-rc.N`, and `scripts/ci/release-version.sh` holds the
  version rules (parse, whole-tag check, page stem, npm dist-tag, pre-release flag) that
  both it and `release.yml` use.
- Merging an increment does not move the version (ADR `versions-are-assigned-at-releases`).
  Between candidates `main` reads the last one with a `.dev` suffix, `1.0.0-rc.27.dev`.
- **To release**, dispatch `release-cut.yml` ("Cut a release") on `main`. It is one action:
  - With `publish` off, the default, it is a dry run: it stamps, sets the version, cuts the page
    and runs the checks on the runner, and keeps the diff. Read that first.
  - With `publish` on, it waits for `main`'s own CI run to pass, does the same, and pushes the
    release commit's tag and `main`, already at the next development version, in one atomic push.
    `release.yml` then publishes from the tag. Only a maintainer or an admin can publish.
  - `version` is for a release that is a decision, such as the one that ends a candidate series.
    Left empty, it is what `cargo xtask release-version` gives. It can't be earlier than that, or skip
    past the next minor, the next major and the next candidate.
  - If `main` moves while it runs, or a stamp pull request is open, it refuses and nothing has
    changed: dispatch it again. If publishing fails after the tag, use "Re-run failed jobs" on the
    tag's release run; a tagged version is never cut twice.
  - The push needs the stamp App in the bypass list of both rulesets, "main protection" and
    "release tag protection".

  Before the cut, look at the open gates on
  [#5636](https://github.com/bynk-lang/bynk/issues/5636) for a review date that has passed, and
  bring each to the maintainer: promote, change or remove. A late review does not hold the release.
- **To release by hand**, if that run can't be used: cut the release in a PR of its own once the
  stamp has consumed every `design/pending/` file (CI and the merge queue refuse the cut while one
  remains, because everything merged ships):
  1. `cargo xtask release-version` names the next candidate. The release that ends the series
     (`1.0.0`) is a decision, so it is named by hand.
  2. `scripts/bump-version.sh <ver>` sets it in the manifests, the Book's banners and the crate
     READMEs.
  3. `cargo xtask release-page --apply` cuts the page, and renames the Upgrading page's
     **Unreleased** heading to the release.

  Nothing else merges between that PR and the tag, which goes on its merge commit.
- **After a tag made by hand**, a second PR runs `scripts/bump-version.sh` with what
  `cargo xtask release-version --dev` prints: `1.0.0-rc.27.dev`, or `1.1.0-dev` after `1.0.0`.
  Merge it once the tagged commit's own CI run on `main` has started. A run still waiting is
  cancelled by the next merge, and the release then repeats the Windows and macOS suites itself.
  Until it merges the stamp refuses to run, so that nothing is recorded against a release that
  does not hold it.
- A development version can't be released: `release.yml` refuses one as a tag and as a manifest
  version.
- Before the PR that cuts `1.0.0`, the compatibility corpus is taken again with
  `cargo xtask compat snapshot 1.0.0` (`bynk-tests/compat/README.md`), so what is frozen is what
  ships. The tag freezes it.
- Each candidate has its own release page, `v1-0-0-rc-1.md`; the release keeps `v1-0-0.md`.
- The Book's banners keep `MAJOR.MINOR` and, while the version is a candidate, read
  "v1.0, release candidate".

A candidate is `1.0.0-rc.N`, N counting from 1. That is an ordinary semver pre-release,
and each channel must carry it as that channel's own prerelease, with none of them
presenting it as the current stable release:

- **The version.** The workspace version in `Cargo.toml`, the in-workspace dependency
  requirements and `tree-sitter-bynk/package.json` all read `1.0.0-rc.N`, the same
  string, as they do for a stable release, and the tag check compares that whole string
  with the tag `v1.0.0-rc.N`. A manifest kept at `1.0.0` under an `-rc` tag is not
  acceptable: it would publish the crates and the grammar as stable `1.0.0`. The tag is
  on a commit whose CI is green, cut as in Part 1 (the Book's release page, sidebar entry
  and route first).
- **crates.io.** The crates publish as `1.0.0-rc.N`. Cargo does not select a
  pre-release unless it is asked for, so `cargo install bynk` and a plain
  `bynk = "0.x"` requirement keep resolving to the last stable release; an adopter
  opts in with `--version 1.0.0-rc.N` or a requirement that names the pre-release.
- **npm.** `tree-sitter-bynk` publishes with `--tag next`, so `latest` stays on the
  last stable version. An adopter installs `tree-sitter-bynk@next`.
- **GitHub.** The Release carries the **prerelease** flag and is not marked latest, so
  the installers (`releases/latest/download/install.sh`) keep to the last stable release
  until an adopter names a candidate on purpose.
- **The editor extension's server pin** names the last stable release, not a candidate:
  the release workflow's canary dispatch is sent for pre-release tags too, and the
  extension's pin-bump follows that dispatch, so the pin must be made to skip a
  pre-release.

A candidate is not cut daily. As in Part 1, a release is cut when the work it ships is
whole: a breaking increment, or a batch that an adopter needs together, at the
maintainer's call. The toolchain-dependency review and the compatibility-date review
(Part 3) still apply at each candidate, and "Dependencies until v1.0.0" still holds
until 1.0.0 itself.

### Notes

Each release body carries the cumulative migration note (Part 1) for the **net** change
over a range, and the range depends on the release:

- `rc.1` covers the increments since the **last stable release**.
- Each later candidate covers the increments since the **previous candidate**.
- `1.0.0` covers the net change since the **last stable release**, not since the last
  candidate: an upgrader who skipped the series and moves straight from the last 0.x
  release to 1.0.0 needs that delta.

`cargo xtask release-notes` picks those bases: the last stable release for `rc.1` and
for `1.0.0`, and the previous candidate (the greatest earlier `v1.0.0-rc.M` tag) for each later
candidate, falling back to the last stable release when no earlier candidate was tagged.
Until rc.26, candidates were counted by merged increments, so the tagged numbers skip; a
note covers everything after the previous tag. A breaking change between candidates is recorded as a `breaking:`
line in its increment's pending file, as it is today, and that line is what the note is
built from.

### What may change between candidates

**Breaking changes are allowed**, to the Foundations layer, the stable kernel and
commons, the published wire format and the stored-state encoding alike: the series
exists to find out whether an upgrader can follow one. Each breaking change needs:

1. **A migration note**: what breaks, the diagnostic a user will see, and the fix.
2. **A codemod, where the change is mechanical.** Pre-1.0 a codemod would parse a
   retired surface for no caller (ADR 0123); once an adopter is on the series that
   calculus has flipped, so a mechanical change ships its codemod. `bynk check --fix`
   is the vehicle where the change fits it.
3. **For a change to stored state, the compiler-generated step that re-encodes it**
   (Gate 3). A change that cannot ship one is not made.

A change that is not breaking, such as a bug fix or an additive item, needs only its
changelog row. What the candidates do not do is break an adopter silently: a breaking
change with no note is a defect in the release, and is fixed in the next candidate.

The first-party runs and each adopter's record (the Bynk versions it ran, what broke,
what the notes or codemods missed) are kept on #3055, and each gap in a note or a
codemod is filed as its own issue and fixed before the next candidate where it can be.

### What freezes at 1.0

At 1.0.0 the stability promise of the [1.0 definition](bynk-1.0-definition.md) starts,
and the freedom above ends:

- **The Foundations layer**: source that compiles keeps compiling, with its documented
  static and runtime semantics, across 1.x. A breaking change is a 2.0 event.
  The only exception for a checker bug is the 1.0 definition's soundness exception.
- **The stable kernel and commons items** of the standard library, on the same terms.
  Stable capabilities and platform adapters become additive-only.
- **The stored-state encoding**: changed in a 1.x release only by shipping the
  generated step that re-encodes stored data.
- **The release cadence** (Part 1) replaces release-when-whole: at least every two
  weeks, with a cumulative migration note and, for a mechanical Foundations change, a
  codemod.
- **"Dependencies until v1.0.0"** gives way to the 1.0 stability promise, as
  Part 3 says.

The published cross-context wire format keeps following its own version, and the
emitted TypeScript and the tooling surface are not frozen, as the 1.0 definition says.
A change to any surface frozen above after the last candidate, before 1.0.0 is tagged,
means another candidate: 1.0.0 is cut from a tree that has already been a candidate.

## Interlocks

- **With the 1.0 definition (§7(4)).** The cadence keeps the stability promise
  *legible* (release-to-release upgrades with one migration note); the drift
  guards keep the doc-truth-is-brand promise *honest*. Together they are the
  discipline that makes 1.0 credible.
- **With the sequencing decision (§7(2)).** The tooling freeze there and the
  doc-delta discipline here are the same instinct — spend effort on truth and
  adoption, not on surface the project cannot yet back.
- **With the §7(5) validation bar.** The cumulative migration note per release is
  exactly what the two proposed external deployments would be "carried through" to
  prove the promise holds. §7(5) is tracked on [#3055](https://github.com/bynk-lang/bynk/issues/3055).

## Out of scope here

This closes §7(4) (the 1.0 definition, the release cadence, and the drift
guards). The remaining §7 calls — the honest **comparison page** (§7(3)) and the
**two-production-deployment validation bar** (§7(5)). The comparison page has since
been written; §7(5) is tracked on [#3055](https://github.com/bynk-lang/bynk/issues/3055).
