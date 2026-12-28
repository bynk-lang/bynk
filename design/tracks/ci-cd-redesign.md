# CI/CD redesign: one release action, a Linux-first merge path, and no dependence on GitHub's cron

- **Status:** Settled (2 December 2026). The maintainer gave the directions in §2 and, the same
  day, answered every question in §10: they agree with each leaning, and for Q5 the maintainer owns
  all the gates for now. Spine: not yet opened (lanes do not open issues; the coordinator opens it
  when this merges, with one sub-issue per slice from §9's index). Some mechanisms still need a
  live check on GitHub (§10, after the table); the slices that depend on one say so.
- **Evidence:** [`../reviews/2026-12-01-ci-cd-audit.md`](../reviews/2026-12-01-ci-cd-audit.md). A
  reference of the form "audit §4.3" is to that document. Its measurements cover 10 November to 1
  December 2026 and are not repeated here beyond what a decision rests on.
- **Theme:** engineering infrastructure, not language surface. It continues
  the retired [back-half paydown track](../archive/retired-tracks.md)'s 1D.3 and 1D.5 (one module for external-tool
  versions and spawning, and the parallel `npx` race). It replaces the release procedure described
  in `release.yml`'s header and `design/README.md`'s "Versioning & release" (a hand-cut page and a
  hand-pushed tag).
- **Posture:** Feature track per [ADR 0076](../decisions/0076-feature-track-posture.md). It
  qualifies on two axes: it spans many increments (§9), and its shape was not settled until §10 closed.
  It is also a security boundary in one place: the release run gains the right to push a commit
  and a tag to `main` (§3.1).
- **Not a build authorisation.** Merging this doc settles direction. Each slice in §9 is cut as an
  ordinary increment proposal, a sub-issue of the spine.
- **Constraints given:** none, beyond the three directions. The maintainer wants as much
  automation as possible and is particularly keen on the efficiency of the workflows, in runner
  time and in wall-clock. Where this doc trades one against the other it says so.

Facts about the repository are taken from `main` at `d2ca484823` and carry a file reference. Figures
marked **(audit)** are measured in the audit; figures marked **(est.)** are my estimates from the
audit's data, with the assumption stated; figures marked **(to measure)** are not known and the
slice that first needs them measures them.

---

## 1. The problem, in nine numbers

The audit's findings, reduced to what the design has to move.

| # | Fact (audit) | What it costs |
|---|---|---|
| 1 | 81 of 1,340 queue runs failed (6.0 %; 9.6 % in the week of 23 Nov); in a sample, 27 of 35 failures were `positive_fixtures`; 13 of those 27 are before #4235 (24 Nov 21:12 UTC) and 14 after (see row 2) | An ejection, a re-queue and a re-run of every entry behind it, and the author's attention |
| 2 | Until 24 Nov 2026 each fixture's golden held full copies of the std modules and the test runtime; #4235 replaced them with one-line markers (`<<bynk-shared: …>>`) and a shared snapshot tree, so 2,458 of the 7,091 positive-fixture `expected/` files are now such stubs (the count audit §4.1 first took for duplication) | Before #4235 one std change staled hundreds of goldens: 13 of the sample's 27 queue failures, all before 24 Nov 21:12 UTC. Since then the failures are a fixture's own output colliding with a concurrent emitter change (the other 14: `bynk-contracts.json` hashes, test and handler files); the std duplication is no longer a cause |
| 3 | A merge is checked by the pull request run (median 22 min), the queue run (9.7) and the push run (24.8), and a release re-tests the suite unless the plan finds a green run | Windows 735 and macOS 244 of the pull request runs' 2,577 estimated runner-hours |
| 4 | 29 % of `CI` runs end cancelled (1,682); about 650 runner-hours (est.) of pull request runs were superseded | Wasted compute and, on `main`, commits that never get their own run |
| 5 | 3 of 11 release runs failed and needed a person; v0.884.5 became v0.884.8 because stamp and pending-file merges moved the version between cutting the page and tagging | A tag redone, a macOS leg that timed out cold at 40 minutes, a release held for hours |
| 6 | Release path, successful runs: tests 12 to 15 min, binaries 5 to 19 min (macOS Intel 19 median, 30 max), crates 5.7 | The re-test is about 15 minutes of the 37-minute critical path and about 3.5 runner-hours |
| 7 | The `*/30` sweep ran 69 times against about 1,056 expected; daily crons run 7 to 18 h late | The safety nets (sweep, nightly, stamp batch) do not net |
| 8 | A stale stamp pull request blocked the next batch for 76 hours; 8 consecutive red runs; 3 of 12 stamp pull requests closed unmerged | Stamping stalled and pending files piled up on `main` |
| 9 | One Wrangler version lives in 14 files, held by a guard | Every bump is a hand-run bless; every Dependabot pull request starts red |

The audit also records what is **not** a problem today and the design leaves alone: runner queueing
(p90 63 s on Linux, 32 s on macOS), infrastructure errors in failed tests (one `ETARGET` in 78
failed test jobs), and `CI green` as the one required check.

---

## 2. The maintainer's directions

Settled before this doc was written; the decisions in §3 to §8 realise them.

**A. The release is one action.** A dispatched release run stamps whatever is pending, cuts the
release page (including the sidebar and published route, absorbing #4805), commits, tags and
publishes. No hand-tagging. The release builds once and promotes: it reuses the CI artefacts and
results for that commit and re-tests nothing. It is resumable: each publish checks whether its
output already exists. Each shared fact has one source, with the copies generated rather than
guarded.

**B. Merging.** Pull requests run Linux in full. Windows and macOS run only the tests whose
behaviour differs by OS (file and folder actions, process actions: spawn, signals, paths, line
endings). The maintainer suggests tagged tests; this doc designs how, with a guard so new code that
touches fs or process APIs is tagged or caught. The full three-OS suite runs after merge or
nightly, not on the scheduler. Shared goldens are no longer duplicated (#4235), tables and ledgers are derived,
and a stale fixture golden is fixed by a one-click patch, with the change visible, rather than regenerated in the queue. One required check. Every other gate reports to one
place with a named owner.

**C. Safety nets.** Nothing that matters depends on GitHub's cron. Stamping moves into the release;
the nightly and the sweep run on merges or another trigger. Anything left on a schedule raises an
alert when it goes quiet. Measure continuously: time to merge, queue ejections, retried (`FLAKY`)
tests. CodeQL and Scorecard run daily or weekly, not per commit.

### 2.1 How the decisions answer the audit's §6 questions

| Audit §6 question | Answered by |
|---|---|
| 1. Build once, promote, or re-test at release? | D1, D2 |
| 2. Should a release be resumable? | D3 |
| 3. Who owns each gate, and which are required? | D8 |
| 4. Do macOS and Windows need the full suite on every pull request? | D5, D6 |
| 5. Fewer entries stacked, or shared generated files not shared? | D7 (the second is done by D7.1; D7.3, the one-click patch, is the main path for what remains) |
| 6. What happens when a schedule goes silent? | D9, D10 |
| 7. How are shared facts kept in step without a copy in each file? | D4 |
| 8. What is measured continuously? | D11 |
| 9. Policy for non-required scans? | D12 |

---

## 3. The release (direction A)

### D1. One dispatched run stamps, cuts the page, commits, tags and publishes

**Target.** `release.yml` gains a `workflow_dispatch` entry (the maintainer, one input: the
version level or `auto`) that does, in one run on one commit:

1. **Pin the base: the newest commit that already has a record, not the tip.** Find `R`, the
   newest commit on `main` with a green full-suite record (D2). Pinning the tip would race: the
   tip usually has no record yet (its post-merge run is in flight, about 25 minutes), and at about
   60 merges a day `main` moves within that time most of the time. `R` is stable. If no recent
   commit has a record, the run waits for the newest one's post-merge run, bounded, then fails;
   it never starts a suite of its own on a moving tip. Pending files merged after `R` simply wait
   for the next release.
2. **Stamp and cut, in memory.** On a checkout of `R`: `cargo xtask stamp --apply` (versions, ADR
   numbers, changelog rows, ledgers) and `cargo xtask release-page --apply`, which after #4805
   also writes `reference-sidebar.json` and `published-routes.txt`. One command, `cargo xtask
   release --apply`, runs both so the page and the stamp cannot disagree. The release commit `S`
   is `R` plus that diff.
3. **Check the diff, and test what is generated.** An allowlist of paths (the stamp's own:
   manifests, `Cargo.lock`, `design/pending/*` deletions, ledgers, the release page, the
   changelog, the generated sidebar and route files, and the generated docs pages and editor
   contract snapshot that D7.2 moves to release time) must cover the whole diff. Anything else
   aborts before anything leaves the runner. The parent's record covers code; it does not cover
   the generated content, so on `S` the run runs the generator-currency tests (the table,
   generated-page and editor-contract checks D7.2 takes out of the pull request and post-merge
   gates; Linux, minutes) before it goes on. This is the same rule `ci.yml` applies today to a
   `chore(stamp):` commit, made a property of the diff rather than of the commit message and
   author.
4. **Land on `main` and tag in one atomic push.** `main` has usually moved past `R`. The run
   merges `S` into the current tip `T` (`git merge --no-ff S` on `T`, so `T` is the **first parent**
   of the merge commit `M` and first-parent history stays the line of `main`; `S` is the second
   parent), then runs `git push --atomic origin M:main refs/tags/vN` with the tag on `S`. `M`
   descends from the tip read seconds earlier, so the push is a fast-forward and fails if `main`
   moved in that window; the run then retries from the merge (cheap: nothing has been published).
   The tag is on `S`, which is on `main` (an ancestor of `M`), so `verify`'s on-`main` check holds,
   and its ancestry checks use `merge-base --is-ancestor`, which sees `S`. One atomic push means a
   failure leaves neither `main` nor the tag changed, never a stamp on `main` with no tag.
   The version is read from the tree being tagged, so it cannot move between the cut and the tag.

   *Conflicts in the merge, by class.* The stamp-class files are not usually changed by other pull
   requests between `R` and `T`, but some are:

   | Class | Resolution |
   |---|---|
   | `Cargo.lock` and manifest version lines (Dependabot and dependency pull requests touch them) | Take `T`'s file, re-apply the version bump (the stamp's own command) and run `cargo update --workspace` so only the workspace members' entries move; no external dependency changes |
   | Generated files (docs pages, editor contract, sidebar, routes, tables, ledgers) | Take `T`'s file and regenerate it on `M` with the same generator the stamp ran, taking code-derived inputs from `M` but using only the increments stamped in `S` (a pending file that arrived after `R` is left untouched, so it is not folded into a table or ledger without being stamped) |
   | A `design/pending/*` file that a pull request changed after `R` (modify/delete) | Abort: that increment is not in `R`'s record. It stays pending, and the abort is expected and rare |

   After resolving, the run re-runs step 3's allowlist check on the diff between `T` and `M`: `M`
   may differ from the tip only by stamp-class changes, which is the guarantee that the parent's
   record still stands for `M`. An abort names the conflicting paths. The maintainer's next step is
   to re-dispatch after the next record lands (about 25 minutes): step 1 then pins a newer `R`
   that already contains the conflicting change, so the same conflict does not recur.
5. **Build and publish** from the tagged commit as today (D2, D3).

This removes the v0.884.5 to v0.884.8 failure by construction (audit row 5): the version is decided
inside the same run that tags it, and a pending file merged a minute later is simply in the next
release.

**As built (S5.2, 28 December 2026): `release-cut.yml`, on the tip.** Steps 1 and 4 differ from the
plan above, because the numbers behind them have changed: `main` now moves about 10 times a day, not
60, and versions move only at releases (#5586).

- **The base is the tip of `main`**, once its own post-merge run has passed (a bounded wait of 90
  minutes). Everything merged ships, which is what the cut already requires, and there is nothing to
  merge back, so the table of conflicts is not needed. If `main` moves meanwhile the run refuses
  before it pushes, or the push itself does, and it is dispatched again.
- **Two commits go on it**: `S`, the release, which takes the tag, and `D`, which moves `main` on to
  its development version and was a pull request of its own. One atomic push lands both.
- **Two jobs.** `cut` runs the build and the tests with a read-only token and no secret. `land` checks
  the two commits again with the allowlist built from the base, and mints the App token only after the
  last step that runs any of the repository's code.
- **It is a workflow of its own**, not a `release.yml` dispatch, whose `workflow_dispatch` is the
  retry of the registry publishes.
- **`S` has no run of its own, and takes its parent's results** (D2): `release-test-plan.sh` looks up
  to two stamp commits back. A Windows or macOS leg is dropped only when the latest nightly passed
  there too, as before.
- **A second dispatch of a tagged version is refused** and points at the release run to re-run.

**Answers audit §6 Q1, Q2.**

**Why a direct push and not a release pull request.** The audit's stamp pull requests landed in 33
to 98 minutes (audit §4.6, appendix A) because they go through the queue. A release that waits on
that is not "one action". A direct push is safe here for the reason the emergency `stamp.yml`
already relies on: the commit changes only stamp-class files on top of a commit whose results are
green, and step 3 enforces that. It does use the ruleset bypass the stamp App already holds
(`stamp.yml`), and it moves `main` under any queue entry in flight, which costs those groups a
rebuild (the effect that led to batching stamps on 24 to 25 November: 28 of 56 pull requests
queued more than once). A release is rare (11 runs in 22 days) and the batch stamp that caused the
rebuilds is going away (D9; since
dropped, but it lands through the queue), so the net is fewer rebuilds, not more. §10 asks the maintainer to
confirm.

**Alternatives rejected.**

| Alternative | Why not |
|---|---|
| A release pull request through the queue | 33 to 98 minutes of latency, and the version can still move while it waits (it moved twice on 1 to 2 December with exactly this shape) |
| Pin `main`'s tip and run its suite first | The suite takes about 25 minutes and `main` moves about 2.5 times an hour, so the fast-forward guard would usually abort and the next dispatch would race the same way |
| Tag first, stamp after | A tag on a commit with the wrong version is the failure being removed |
| Keep hand-tagging and fix `verify` | Does not remove the window between cutting the page and tagging, which is the cause |

**Open questions.** Who may dispatch (a maintainer only; §10 Q6 on an Environment gate and the
crates.io and npm trusted publishers, which are registered "with no environment"); whether the
tag ruleset deferred in `release.yml` should land with this (§10 Q7).

### D2. Promote results and artefacts; re-test nothing

**Target.** Two things are promoted, and they are different.

*Results.* The post-merge push run (D6) records, per commit, a **suite record**: the commit SHA,
the profile (`full`), the OS legs and their conclusions. It is a check run named `Suite record
(full)` created at the end of the full-suite jobs, so the release asks one question of the API
("is there a success check run of this name on `X`, or on `X`'s parent when `X` differs only by
stamp-class files") instead of the multi-run, multi-job lookup in `scripts/ci/release-test-plan.sh`.
The release run's `test` job and its `plan` job are removed. The stamp-class rule above is what
makes the parent's record stand for the release commit, for code; D1 step 3 tests the generated
content on the release commit itself.

*The record is trusted by where it came from, not by its name.* Any workflow with `checks: write`
could create a check run called `Suite record (full)`. The release reads the record only if it was
by the `github-actions` app (a weak check: every workflow using `GITHUB_TOKEN` is that app) and
belongs to the post-merge `ci.yml` run for that SHA, which is what makes it trustworthy. The run is
looked up with `actions/runs?head_sha=…&event=push&branch=main` for `ci.yml` (a push run of the same
SHA on another branch may have used a narrower profile), the **latest attempt's** jobs and
conclusions count when the run was re-run, and "green" is re-derived from those jobs rather than
read from the check run's text.
*The record states each leg's profile.* On a push the Linux legs run `ci` and Windows and macOS run
`ci-os` (the `ci` profile minus the corpus-wide tsc/node passes, which run on Linux); only the
nightly runs full `ci` off Linux. So until the OS tier (D5, D6) puts those passes on every OS in
the post-merge run, the release must keep `release-test-plan.sh`'s condition that the latest
nightly's leg on that OS passed (S5.3). A stamp commit whose parent already passed macOS runs
Linux only and its record is `neutral` (`parent`), never `success`: the consumer reads the
parent's record (the stamp-class rule above).

The `v*` tag ruleset (§10 Q7) and the allowlist of workflows that may dispatch a release complete
the picture.

*Artefacts.* What can be promoted depends on whether its bytes depend on the version being
released. The binaries embed the version, so they cannot be built before the release commit
exists; the web assets, the editor contract and the registry module are named for the tag and
(for the editor contract) embed it. So "build once" means:

| Artefact | Built | Promoted to |
|---|---|---|
| Test results | Once, post-merge, on the parent commit | The release (as the record), not re-run |
| Binaries (5 targets) | Once, on the release commit, in the release run | The GitHub Release, the installer smoke, the Dev Container feature test and the canary, all using those bytes, not rebuilt |
| Web assets, registry module, editor contract | Once, on the release commit | The GitHub Release |
| Crates, grammar | Source, published from the tag | crates.io, npm |

The real saving is the re-test (about 15 min of the 37-minute critical path, audit row 6), not a
build avoided; CI does not build release-profile binaries today and building them per merge to
avoid building them per release would cost more than it saves (5 targets at 5 to 19 min each, on
every merge).

**Answers audit §6 Q1.** Build once and promote: yes for results and for the bytes shipped;
re-test at release: no.

**Alternatives rejected.**

| Alternative | Why not |
|---|---|
| Build release-profile binaries on every merge and promote them | 20 to 60 runner-minutes per merge to save the same per release; and the bytes would carry the previous version string |
| Content-address results by tree hash | The stamp-class rule already gives the equivalence we need, and a tree hash that ignores stamp-class paths needs a custom hasher that must agree with the allowlist; one rule is better than two |
| Keep the plan script and fix it further | #4807 fixed the two real bugs; what remains (several runs, several jobs, a wait loop) is accidental complexity a single record removes |

**Open questions.** None of substance; §10 Q8 asks only whether `Suite record (full)` should be
required before a release can even be dispatched or only checked by the run.

### D3. Resumable by construction

**Target.** Each step of the release run is safe to run twice, and the run says which steps it
skipped.

| Step | Idempotent today? | Change |
|---|---|---|
| Stamp, cut, commit | No (a second run would stamp the next version) | Skip when the tag's commit already carries the version being released (`git tag --points-at`, or the tag exists and is an ancestor of `main`). If the tip is a stamp commit for `vN` and the tag is missing (an older, non-atomic path), create the tag on that commit |
| Tag and `main` | No | One atomic push of both (D1 step 4); create the tag only if absent and fail if it is present on a different commit |
| crates.io | Yes (`release.yml` skips a version already on the registry) | Keep; report which crates were skipped |
| npm | Yes (the same guard) | Keep |
| GitHub Release | Mostly (`softprops/action-gh-release` updates an existing release and re-uploads) | Make explicit: `gh release view` first, upload with overwrite, record in the job summary |
| Attestations | Duplicates are harmless | Keep |
| Canary dispatch | Duplicates are harmless | Keep |

A failed leg is re-run with "Re-run failed jobs", which already keeps the artefacts of jobs that
passed (v0.884.5's second attempt did exactly this for the macOS leg). A dispatch of the same
version after a failure is the second route; both end in the same state.

**Answers audit §6 Q2.**

### D4. One source for each shared fact; generate the copies

**Target.** `cargo xtask sync` generates every copy of a shared fact from one source, and `cargo
xtask sync --check` replaces today's hand-run guards. Dependabot keeps the sources current where
it can.

| Fact | Source | Copies today | Generated copies |
|---|---|---|---|
| Wrangler version | `bynk-tests/tests/wrangler/package.json` (Dependabot) | `pins.rs`, 4 workflow lines, 3 goldens, the editor contract, 3 docs pages, the Dev Container script and JSON | `pins.rs` from the manifest; workflow steps read the manifest through a small action instead of repeating the version; goldens hold a placeholder that the test expands; docs pages included by the generator; the feature script rewritten by `sync`, with its version bumped |
| Other tool pins (nextest, wasm-bindgen, binaryen, the Node floor, the docs deploy's Wrangler) | A single `tools.toml` | `install-tool.sh`, `install-binaryen.sh`, workflow `with:` blocks, the docs deploy | Read by the installer scripts and a `read-pins` action |
| Release version | `Cargo.toml` workspace | Every manifest and docs page that carries it | Stamped by the release run only (D1) |
| Generated tables and ledgers | The code and `design/pending` | Committed tables compared by tests | Derived at release (D7) |
| The release page and its sidebar and route files | `xtask release` | Three files that had to be run separately (#4805) | One command (D1) |


*Done in S4.2 (#4910).* `tools.toml` holds nextest, binaryen with its digest, and the docs deploy's Wrangler; `scripts/ci/read-pin.sh` reads it, and `install-tool.sh`, `install-binaryen.sh` and the docs deploy call it, so no workflow, action or script holds a version for them. Two of the table's pins are not in the file, on purpose: `wasm-bindgen-cli` must equal the `wasm-bindgen` crate's version in `Cargo.lock`, so `read-pin.sh` reads the lockfile (a second source could disagree with what Dependabot moves), and the Node floor is `NODE_MAJOR_FLOOR` / `NODE_MINOR_FLOOR` in `bynk-emit`, which the product reads too and `ci.yml` already follows. `cargo xtask sync --check` fails on a version written for a tool the file owns, on a missing, unknown or misshapen key, and on a script that has gone back to holding its own copy.

*Done in S4.3 (#4945).* The Dev Container feature's version moves with what ships, not only with a pin. `features/bynk.lock` (beside `features/src/bynk`, so it is not published) records the feature's `version` and the sha256 of the install script and the manifest with its own `version` left out. Against it `sync` settles one of six states: in step; changed with no bump (it raises the patch once and records the pair); bumped with no change, or changed and bumped with a stale lock (it records the pair); a version below the lock's, which a rebase can leave and GHCR may already have (it continues from the lock's version: the lock's own if nothing changed, its next patch if the feature did); no lock (it records the current pair as published, so a missing or conflicted lock is restored from main, not deleted). Versions compare as numbers, and only a missing lock file is "no lock". `sync --check` fails in every state but the first. The script's second pin, `TYPESCRIPT_SPEC`, follows the exact `typescript` in `bynk-emit/runtime/package.json` (which Dependabot reads), inside the major `bynk-emit` has tested: a manifest on another major makes `sync` refuse and `--check` fail with a message to raise `TYPESCRIPT_MAJOR_TESTED` deliberately. `tools.toml` holds no key the feature uses. Publishing the feature stays with the maintainer.

Where Dependabot cannot see a custom source (`tools.toml`), the source stays an npm or Cargo
manifest that it can (as #4798 did), and the toml is generated from those.

**Answers audit §6 Q7.** The guard of #4798 and #4802 is the prototype: `sync` is the same idea
with the copies made rather than checked.

**Alternatives rejected.** A lint that forbids a literal version outside the source (catches the
copy but still needs a person to make it); `include_str!` of a manifest into product crates
(couples a published crate's build to a path outside it, which `cargo publish` packaging
forbids).

---

## 4. Merging (direction B)

### D5. Linux in full; Windows and macOS run only the OS-sensitive tests

**What the OS tier must contain.** The tests whose result can differ by operating system. For this
code base that is the behaviour that goes through the OS: reading, writing, moving and watching
files and folders (path separators, case sensitivity, symlinks, permissions, the temp directory,
atomic renames, sharing violations), and processes (spawning with `cmd /C` or `sh`, signals and
their absence on Windows, exit codes, line endings, environment and working directory).

**How big is the surface, from the code.** Non-test product code that uses fs or process APIs
(counted on `main`): `bynk` 70 files, `bynk-driver` 27, `bynk-project` 16, `bynk-lsp` 10,
`bynk-check` 5, `bynk-emit` 3, `bynk-testkit` 1; about 940 lines of fs calls and 260 of process
calls across 132 files. In tests the use is everywhere (187 files in `bynk-tests` use fs),
because almost every test makes a temp directory, so "the test touches fs" is not the right
selector. The right selector is "the product code under test is OS-dependent".

**Target: a binary or module convention, selected by a nextest profile, backed by a probe.**

*Convention.* OS-sensitive tests live in test binaries named `os_*` (for example
`bynk-driver/tests/os_paths.rs`, `bynk/tests/os_process.rs`, `bynk-tests/tests/os_*.rs`) or, for
unit tests that must sit next to the code, in a `mod os { ... }` whose test paths contain `::os::`.
A new nextest profile, `ci-os-tier`, selects them: `binary(~os_) | test(~::os::)`. The existing
tier machinery (`.config/nextest.toml`, `cargo xtask tier-probe`) already defines a profile per
tier and checks that every test falls in exactly one; the OS tier is a cross-cutting selection, so
`tier-probe` gains one assertion: every test the OS filterset selects also falls in its normal tier
(the OS tier is a subset to run on more machines, not a fourth partition).

*Why separate binaries.* The audit's post-26-November samples (all cache hits) show a Windows
`ci-os` leg of 14 to 26 minutes: compile 5.9 to 9.9 min, then 8.6 to 16.2 min of tests (6,962 to
7,508 tests). Linux's unit tier compiles in 14 to 19 s on a cache hit and runs 4.3 to 8 min. The
Windows compile is long even with a cache hit, so selecting by name inside the single `it` binary
saves test time but not compile time. A set of small `os_*` binaries in the product crates can
be built alone (`cargo nextest run -p bynk-driver -p bynk-project -p bynk --test 'os_*'`), which
is where the compile saving would come from. S2.1 measured it (§8.1): the compile of the three candidate crates is about 38 to 53 % of today's Windows compile, not a tenth of it, because the compiler crates are in their dependency closure.

*The guard: `cargo xtask os-probe`.* A registry, `.config/os-surface.toml`, lists every non-test
source file that uses an OS-dependent API, with one of:

```toml
[files."bynk-driver/src/tools/wrangler.rs"]
covers = ["bynk-driver::os_wrangler spawn_uses_cmd_on_windows"]   # a test in the OS tier

[files."bynk-project/src/lock.rs"]
exempt = "reads only paths it is given; no OS-dependent behaviour (checked 2026-12)"
```

The probe scans non-test product sources for the API patterns (the same patterns as the survey
above: `std::fs`, `File::`, `Command::new`, `std::process`, `std::env::{temp_dir, current_dir,
set_var}`, `canonicalize`, `cfg(windows)`, `cfg(unix)`, `std::os::`, signals, `libc`), and fails
when:

1. a file matches and has no registry entry (new code touching the OS gets caught on the Linux
   pull request job, in seconds);
2. an entry's `covers` names a test that `cargo nextest list` does not list, or that is outside the
   OS tier;
3. an `exempt` entry has no reason.

It starts from a **baseline** of the current 132 files, all marked `triage` (an allowed third
state), under a ratchet: the count of `triage` entries may only fall, as the repository's other
ratchets work (`greenfield-status --check-growth`, `fn_length_ratchet`). New files cannot be added
as `triage`. That makes the guard bite from day one without requiring 132 files to be classified
before the first slice lands.

*Done (S2.2, #4887).* The convention, the `ci-os-tier` profile (`binary(/^os_/) | test(/(^|::)os::/)`,
in `.config/nextest.toml`) and the `tier-probe` assertion are in. The assertion (`check_os_subset`) fails
when the tier selects nothing, or a test that is in no normal tier or in two; it runs in the
`test-system` job with the rest of the probe. The seed is deliberately small: the modules and
binaries that are wholly OS-sensitive, `bynk::job` (Windows job object; Windows-only, so absent from a
Linux list), `bynk::stop` (signals: five tests, now `stop::tests::os::*`; the module is nested in `tests` rather than replacing it because the greenfield probes recognise `mod tests` as test code) and
`bynk-driver`'s `os_tsx_fallback_timeout`; on Linux the tier selects 5 tests, all of which also run in
their normal tier. Moving them changed their names and nothing else: the 6 listed tests before and
after are the same set, and the only other change to the suite is the two tests of the assertion. The
larger strict set of §8.1 (about 550 tests) moves in as S2.3's side-by-side run shows tagging gaps, and
`os-probe` (S2.4) decides the 132-file surface.

*Done (S2.4, #4909).* `cargo xtask os-probe` and the registry `.config/os-surface.toml` are in, as described above: the scan covers product `src/**` outside `#[cfg(test)]` modules, test files and comments, so it finds **113 files** (62 in `bynk`, 27 in `bynk-driver`, 16 in `bynk-project`, 6 in `bynk-lsp`, one each in `bynk-check` and `bynk-testkit`), not the 132 of the survey, which also counted uses inside test modules and prose (`bynk-emit` has none in production code, `bynk-check` one rather than five). All 113 start as `triage` under a ceiling of 113 that may only fall. The static rules run in `cargo xtask ci`; `os-probe --covers` (which needs `cargo nextest list`, and fails if it errors or returns nothing) and `--check-growth` run in the `test-system` job.

*Side by side (S2.3, #4899).* On the Windows leg of a ready pull request, a step runs `ci-os-tier` after the
full (`ci-os`) run, on the same build (so it costs seconds), with `continue-on-error` and `!cancelled()`: it
gates nothing and runs when the suite failed. Its JUnit goes up beside the leg's, and `ci-metrics.sh` adds
`junit.os_tier` to the run's row: the tier's tests and failures, the full run's failures, the full failures
**outside the tier** (a test the tier would have missed), the ones in the tier that passed there, and `gap`
(the full suite failed on a test outside the tier while the tier itself passed). The tier's JUnit is kept out of the
row's totals so its tests are not counted twice. The CI-health digest (D11) does not exist yet, so the
comparison is read from the rows (`ci-metrics.sh replay`) and counted in the two-week review; the slice's
own acceptance, a fix or a new OS-tier test for every `gap`, is that review. No leg runs only the tier yet
(S2.5).

*Reviewed (16 December 2026).* The first window ran from 2 to 16 December and recorded nothing. Of the 1,724 runs on the
`ci-metrics` branch, 379 rows carry `junit.os_tier` (the Windows leg of a pull request), every one green against green,
and 22 Windows pull request legs failed with the tier step **skipped**: its `if:` had no status check, so GitHub's
implicit `success()` skipped it after a failed full run, the one case the step is for (the paragraph above says it
runs "when the suite failed"; it did not). There are therefore no `gap` rows, and the acceptance is not met. The step
now begins `!cancelled() &&`, still guarded on the full step having run, and **the window restarts from the merge of
that fix (#5477)**; #4899 closes after a second two-week window. The failed legs can still be read back, as far as
the logs show (14 of the 22 also failed on Linux, so they were the pull request's own defect):

| Pull request (run) | Failed on Windows only | In the tier? | What happened |
|---|---|---|---|
| #4918 (46882469404) | `tool_pins` x6, `wasm_bindgen_pin` x1 | no | Fixed in the pull request: the bash-driven tests run on unix only, and `read-pin.sh` reads CRLF files |
| #4931 (47026647588) | `system::collection_refinements_http` | no | Fixed in the pull request: the TypeScript tools launch through `cmd` on Windows |
| deploy build identity (47628687212) | `build_id::tests::os::` x2 | yes | The tier would have caught them |
| #5238 (48123240039, 48140235445) | `system::case_logs` x4 | no | Fixed in the pull request: skipped on Windows |
| #5277 (48316959283) | `coverage::tests::only_an_absolute_map_source_is_a_project_file` | no | Fixed in the pull request; the test now lives in `coverage::tests::os`, so the tier holds it |
| #5382 (48756228802) | `first_party_source::tests::os::concurrent_requests_all_get_the_file` | yes | Fixed in the pull request |
| Four dependabot bumps (47845929098, 47849592565, 48858311973, 49221460068) | `wrangler_prewarm::the_harness_runs_the_version_the_manifest_pins` | no | Not an OS difference: the pin-drift gate ("run `cargo xtask sync`") |

The artifact host is blocked from coordinator and lane sessions, so this review used the rows and the steps' conclusions
from the jobs API, not the JUnit files.

*Reviewed again, and S2.3 closed (28 December 2026).* The second window ran from 16 to 28 December, two days short of
two weeks: 125 comparisons over 112 pull requests, with the step now running after a failed suite.

- **Nine rows are a `gap`, and none is an operating system difference.** In all nine, both Linux test jobs failed too. Seven are
  Dependabot bumps stopped by the pin-drift gates (#5527 twice, #5528, #5533, #5687, #5688, #5692); #5582 and #5628 were
  fixed before they merged. None needs an OS-tier test, so the acceptance is met.
- **One failure was on Windows alone, with no row:** #5584 (50949891774) did not compile there. A leg running only the
  tier compiles the same code, so it would have caught it.
- **The window did not test the tier.** In the runs that finished, no test failed on Windows alone, so nothing shows the tier catching what the
  full suite catches. The first window does say something: in four pull requests (#4918, #4931, #5238, #5277) the full
  suite found a Windows fault that the tier would have missed. The tier is 31 tests of 9,040.

**S2.5 is therefore not taken for now:** ready pull requests keep the full Windows suite. Switching would shorten a ready
pull request by about 9 minutes at the median (the Windows leg takes 33 minutes and the Linux system tests, the next slowest, 22;
about 11.5 of the 33 are the tests and 2.5 were the comparison) and would let faults like those four reach `main`.
Revisit it when the tier holds more of the surface that `.config/os-surface.toml` lists. The comparison step and its
`junit.os_tier` field are removed; the rows already written keep the field. The `ci-os-tier` profile stays, because
`os-probe` checks `covers` against it.

**Answers audit §6 Q4.** Neither macOS nor Windows needs the full suite on every pull request:
they run the OS tier and a build check (D13), and the full suite runs after merge (D6). The
guard answers "how does new OS-touching code not silently miss coverage".

**Alternatives rejected.**

| Alternative | Why not |
|---|---|
| A proc-macro attribute `#[os_tier(fs, process)]` that tags and renames tests | A new dependency and a macro to maintain; nextest cannot read attributes, so it must rename tests anyway; a binary or module name does the selection with no tooling. The capability taxonomy it would carry (fs, process, eol) can live in the registry's `covers` entries if wanted |
| A registry of test names alone | Rots: nothing ties it to the code under test, and nothing fails when a file changes |
| A clippy `disallowed-methods` lint forcing product code through a `bynk-os` wrapper crate | The strongest guard (a compile-time catch), but it needs about 132 files and 1,200 lines migrated before it can be turned on, and the wrapper becomes a place every I/O call routes through. Worth reconsidering after the probe has classified the surface; not a prerequisite |
| Select by "test uses fs or process" | Almost every test does |
| Run the full suite on Windows only on a label or when paths match | A path filter for "OS-sensitive code" is the probe's registry; once it exists the label is not needed, and a label is a manual step |

**Open questions.** The seed set of OS-tier tests (S2.2 proposes moving the tests that have
failed on Windows or macOS in the audit's window and the existing `cfg(windows)` tests); whether
the macOS leg runs on pull requests at all or only post-merge (§10 Q3), given that the audit
found 46 failing macOS runs, which it did not split into real and environmental.

### D6. The full three-OS suite runs after merge, and on dispatch, not on cron

**Target.** The post-merge push run on `main` runs the full suite on all three OSes and records the
`Suite record (full)` of D2. Because only the newest commit on `main` needs a record (the audit
found 41 % of push runs are cancelled, and `ci.yml` accepts that "the newest commit is still
validated, and it contains the ones cancelled"), the concurrency rule stays: one run at a time, a
pending run replaced by a newer one. A release pins the newest commit that has a record (D1 step 1) and
waits, bounded, for the newest in-flight one if none is recent; it does not start a suite of its own.

The nightly is retired as a separate run. What it adds today is covered elsewhere:

| What the nightly runs | Where it goes |
|---|---|
| Full `ci` profile on 3 OSes | The post-merge run (and on release dispatch) |
| Dependency and advisory drift (`cargo audit`, `cargo-deny`, the npm audit gate) | Its own `audit` job on the lazy trigger of D9; and always on release dispatch |
| Dev Container test, installer smokes, Apple cross-build, coverage | The post-merge run, path-filtered as for pull requests, plus the weekly digest of D9 |

**Answers audit §6 Q4, Q6.**

**Alternatives rejected.** Running the full suite in the queue (the November history in `ci.yml`
shows what that cost: 34 of 100 queue runs failed over 7 to 9 November, 22 of 50 pull requests
needed more than one attempt); running it on every pull request push (the 26 November samples put
Windows at 14 to 26 minutes of the pull request critical path).

**Open questions.** What the policy is when the post-merge full suite fails on an OS the OS tier
missed (§10 Q2): the choices are block the queue until fixed, revert automatically, or fix forward
with the failure raised to the gate's owner (D8). The audit's data cannot say how often this
would happen; slice S2.3 measures it by running both for a period.

### D7. Shared goldens, ratchets and ledgers: sharing already removed, derive the tables, patch the rest (regeneration in the queue was ruled out, D7.3)

The original direction was to regenerate in the queue with the change visible, rather than fail; the S1.3 experiment ruled the queue form out (D7.3, §10 Q4). The audit
first read the root cause as duplicated support files in the goldens. That cause was real but had
been removed on 24 November by #4235 (D7.1); what still ejects pull requests is a fixture's own
output colliding with a concurrent change (D7.3). In order:

**D7.1 Shared support files in the goldens: done (#4235, 24 November 2026).** A fixture's
`expected/` file for a std module, an adapter, a commons or the test runtime holds a one-line marker
naming the shared region (for example
`<<bynk-shared: std/bynk-cloudflare.ts#http+locale+result+traceparent>>`), and the content lives
once under `bynk-tests/tests/fixtures/shared/` (`support/shared_snapshots.rs`). The marker file is
the manifest: an emitted file with no `expected/` entry is an "unexpected output" error and a
listed file that is no longer emitted is a "missing output" error, so the check is already strict
both ways, and the harness still compares every byte of each shared region. A change to a shared
source rewrites one snapshot, not hundreds of goldens. The track originally proposed this
(a `.shared` manifest and a `_shared` tree); no slice is needed. The 2,458 marker stubs cost
nothing and are not worth another layout change.

**D7.2 Derive tables and ledgers; compare only what the pull request changed.** The checks that
fail because a committed table must equal its regenerated form (`greenfield_status_table_is_current`
and the docs' generated pages and the editor contract snapshot) are removed from the pull request,
the queue and the post-merge suite, so a stale table on `main` does not fail `Suite record (full)`,
and they run in the release run instead: it regenerates the files (D1 step 2, allowlisted) and runs
exactly those checks on the release commit (D1 step 3). Generated output is therefore tested before
it ships, once per release, and the parent's record is not asked to vouch for it. The pull
request keeps the checks that are about its own change: the growth probes and ratchets compare
against the base revision (`--check-growth --base`) and the lint, doc and unit tests. A ratchet
ceiling that a pull request lowers is still recorded in that pull request; one that a concurrent
pull request raised is not a conflict because the ceiling file is regenerated at release, not
compared.

*Done in part (S1.2, #4946).* The greenfield-status table, the editor contract snapshot and the decisions index are checked by a release-only test binary (`xtask/tests/release_checks.rs`, `#[ignore]`d tests that the release dry run and the release run with `-- --ignored`; the release has a read-only `release-checks` job that `tests-passed` waits on), the release cut (`release-page --apply`, so the cut pull request carries them, and the dry run takes the same path) derives the editor contract snapshot (on the allowlist) and refreshes the table, and the stamp derives the table too: it absorbs a gated probe's unacknowledged move and reports it on the CI health issue (gate `greenfield-unacknowledged`, failing while the latest stamp absorbed one, passing once a stamp has none) instead of refusing. The growth probes stay on pull requests. **Not moved, and why:** the generated files the docs site reads (`site/src/generated/diagnostics`, `grammar.json`, `grammar-semantics.json`, `keywords.md`, `grammar-appendix.md`) stay checked on pull requests, because the site deploys from `main` on every merge and would otherwise show a stale page between releases. **Follow-up (named):** regenerate them in `deploy-site.yml` before `astro build` (they have only a `BYNK_BLESS` test path today, so it needs an `xtask` command), then move their checks. The manual recovery stamp (`stamp.yml`) lists absorbed moves in its summary only.

**D7.3 The main remaining class: a one-click patch, not regeneration in the queue.** What remains
after D7.1 (done) and D7.2 is genuine semantic conflict: two pull requests whose combined emitted
output differs from each alone. After #4235 it is a fixture's own golden (a new or changed
fixture's `bynk-contracts.json` hashes, `*.test.ts` or handler output) going stale against an
emitter change that merged ahead of it. It should be seen and reviewed, not hidden. The direction
asked for regeneration with the change visible, in the queue. **The experiment (S1.3, 2 December
2026, §10 Q4) ruled that out:** a workflow in a queue run can create refs in the queue namespace
but cannot update the queue branch (`GH006 ... Branches that are queued for merging cannot be
updated. To modify this branch, dequeue the associated pull request`), and the queue's own entry
stayed on its original head. So the design is the second form: the queue run fails with a
ready-to-apply patch artefact and a comment on the pull request; a bot applies the patch, restricted
to golden paths, to the pull request branch on one click or `/regen`, and re-enqueues. It is still
an ejection, but a one-step one, and a diff touching anything else fails as today. (A push made with
`GITHUB_TOKEN` starts no workflows either, so even an accepted push would have needed an App token
to get the new head tested.)

*Measured (S1.3).* Counting by incident (a failing entry makes every group behind it fail too, then
GitHub rebuilds without it), the 81 failed queue runs of the window are 30 incidents; since #4235
that is 15 incidents (44 runs), of which 6 are the fixture-output class, all on 25 and 27 November
(28 November had no queue runs). The fixtures involved are `4046_sql_column_types` (contract
hashes), `3959_commons_suite_doubles` and `3959_context_suite_bound_instance` (`*.test.ts`),
`3879_queue_typed_send`, `3937_bearer_claims`, `4181_commons_prelude_types_workers`,
`4305_queue_dead_letter_structural` and `4619_system_consumed_prelude_types` (handler and emitted
output). Each incident stalled the queue for about 25 minutes. The class is 6 of the 15 incidents
since #4235; the other 9 were not broken down (D7.2's table and ratchet checks are the other known
source), so it is a main remaining cause, not the whole, and it clusters around emitter changes. The culprit pull requests were not tabulated.

**Answers audit §6 Q5.** The second option, shared generated files stop being shared, is done for
the std and runtime sources (D7.1) and was the larger cause before 24 November; the remainder is
the semantic-conflict class, answered by D7.3. Stacking fewer entries would lengthen time to merge
for every pull request.

**Alternatives rejected.** Cap the queue's group size (§6.2 option 5 of the audit): trades time to
merge for fewer collisions without removing the cause. Auto-merge golden conflicts in git with a
custom merge driver: a driver cannot know that a generated file is generated; the harness can.

**Open questions.** Whether a fixture-own conflict is better avoided at the source (for example by
making contract hashes insensitive to an unrelated emitter change) than patched: the measurement
shows the class is bursty (six incidents on two days), so the patch is enough to start with, and
this is revisited if the rate grows.

### D8. One required check; every other gate reports to one place with an owner

**Target.** `CI green` stays the only required status check (as `ci.yml` records). Every other
gate is declared in one file, `.github/gates.toml`:

```toml
[gate."codeql"]
owner = "maintainer"                    # a person or team that acts on it
cadence = "daily"                      # per-merge | daily | weekly | on-dispatch
blocking = false                       # only `ci-green` is required
alerts = "ci-health"                   # the one tracking issue
workflow = ".github/workflows/codeql.yml"
```

`cargo xtask gates --check` fails when a workflow job is not mapped to a gate, a gate names a
workflow that does not exist, or a gate has no owner. All non-required gates write to **one**
tracking issue ("CI health"), edited in place by a bot (one comment per gate, updated on each
run, closed items struck through), assigned to the gate's owner; the issue is where a failure is
noticed. The required check's own failure is the pull request's red status, as now.

**Answers audit §6 Q3.** Required: `CI green`. Owners: declared in `gates.toml` and reviewed with
the file. At settling the maintainer owns every gate (§10 Q5); S0.2 writes the real handle, and
handing a gate to someone else is an edit to that file. Every red non-required gate has an owner and
one place to be seen.

**Alternatives rejected.** Making more checks required (more things that can wedge the queue; the
ruleset can only name a check that always reports, which is why `CI green` aggregates); a
dashboard outside GitHub (another system to run); per-workflow issues (the audit's note that
alerts today report in four different ways).

---

## 5. Safety nets and measurement (direction C)

### D9. Nothing that matters depends on cron

**Target.** Every job the repository needs for correctness gets a trigger that does not depend on
GitHub's scheduler, and anything left on a cron is a convenience that alerts when it goes quiet
(D10).

| Today (cron) | Becomes | Mechanism |
|---|---|---|
| Stamp batch every 3 h (8 slots, ran at about 28 % of expected) | The release run (D1). *Dropped: the batch stays; see the end of this section* | No batch stamp; pending files accumulate until a release, which numbers them by merge order as now |
| Nightly `ci.yml` | Post-merge full suite (D6) plus an `audit` job on the lazy trigger | See below |
| `ci-sweep` every 30 min (69 of about 1,056 runs) | Sweep on any event | A job in the pull request and merge workflows that, when it runs, also scans for pull requests and queue groups older than N minutes with no `ci.yml` run; plus a `/ci` command comment to re-trigger by hand |
| Registry canary, fuzz, `codeql-emitted` daily | Lazy trigger (below) | |
| Greenfield trend rows weekly | Lazy trigger | |
| CodeQL, Scorecard | Daily or weekly (D12) | Cron with an alert on silence (D10) |

**The lazy trigger.** A small workflow of its own, `due.yml`, runs on every `push` to `main` and on
`pull_request` events. A `pull_request` run from a fork gets a read-only token and cannot dispatch or comment, so the
pull request path helps same-repository pull requests only; `pull_request_target` with no checkout
would reach forks, and a push to `main` is the dependable trigger either way. It needs
`actions: write` and `issues: write`. It does not depend on the suite (so it runs when the suite is red) and has a
non-cancelling concurrency group of its own (one pending run is enough: it is idempotent and the
newest run sees the latest state), so a cancelled or failed post-merge run does not skip it. It
reads
the time of the last completed run of each periodic workflow (`gh api .../workflows/<f>/runs`),
and for each one that is older than its period starts it with `workflow_dispatch`. Merges happen
about 60 times a day in the audit window, so the periods are met to within the gap between merges.
When no merges happen, no periodic check is overdue in any way that matters: nothing is being
released or merged against it, and the release dispatch always runs the `audit` job fresh (D6).

*Built (S3.2, #4902).* On a push to `main` (and only there: a pull request's run never reaches it), `due.yml`'s
`dispatch` job starts each workflow listed in `.github/due.toml` (`audit.yml`, the registry canary, fuzz and the
trend rows) whose last run, of any trigger and in any state, is older than its gate's cadence window, with
`via=due`; so each runs at most once per window, and a cron that already ran it counts. `audit.yml` is new: the
nightly's `cargo audit`, `cargo-deny` and npm audit gate as a workflow of their own, with no cron (the nightly
keeps running them too). Each started workflow echoes `via` into its run name (`... (due.yml)`), so
`due-check.py --compare` (also in the job summary) tells the cron's runs from `due.yml`'s and a person's.
`actions: write` is held by that one job; the canary keeps its secrets scope and does not deploy. The crons
stay side by side with it.

*Reviewed (16 December 2026).* The comparison, `due-check.py --compare --markdown` against live data on 16 December
2026 (12:12 UTC), covers the two weeks from the lazy trigger going live (2 December 11:26 UTC; `ci-flaky.yml` from
12:43), the runs of each workflow on `main` by what started them:

| Workflow | From | Window | cron (failed) | due.yml (failed) | manual | Late by (due starts, h) | Violations | Duplicates | Gaps |
|---|---|---|---|---|---|---|---|---|---|
| `audit.yml` | 2026-12-02 11:26 | 24 h | 0 (0) | 13 (0) | 0 | 0.1 to 13.0 | 0 | 0 | 0 |
| `registry-canary.yml` | 2026-12-02 11:26 | 24 h | 13 (3) | 5 (1) | 2 | 0.1 to 0.6 | 0 | 5 | 0 |
| `fuzz.yml` | 2026-12-02 11:26 | 24 h | 13 (0) | 7 (0) | 0 | 0.0 to 4.9 | 0 | 7 | 0 |
| `greenfield-trends.yml` | 2026-12-02 11:26 | 168 h | 2 (0) | 1 (0) | 0 | 0.0 to 0.0 | 0 | 1 | 0 |
| `ci-flaky.yml` | 2026-12-02 12:43 | 168 h | 0 (0) | 2 (0) | 0 | 0.3 to 0.6 | 0 | 0 | 0 |

`due.yml` started 28 runs in the window (13 `audit.yml`, 5 canary, 7 fuzz, 1 trends, 2 `ci-flaky.yml`) and the crons 28
(13 canary, 13 fuzz, 2 trends); `audit.yml` has no cron by design. A `due.yml` start was late by a median of 0.55 h
and at most 13.0 h (`audit.yml`, the longest the repository went without a merge once the audit was due; the
next-longest was 4.9 h, fuzz). Violations, a `due.yml` start inside a window of the previous run: 0. Gaps, more than
two windows with no run: 0. Duplicates, a cron run inside a window of a `due.yml` start: 13 (5 canary, 7 fuzz, 1
trends), the expected cost of leaving the crons in place, and what S3.5 would have saved. The canary's failures (3 cron, 1
`due.yml`) are the canary's own result and the gate reported and cleared them; the `ci-flaky` gate's open report of
9 December is the flakiness it measures, and both `due.yml` starts of it succeeded. `release-cache.yml` joined the
list on 16 December (#5472), so it is no evidence for this review (#5628 removed it on 25 December). The dead-man's switch was quiet: the CI health
issue (#4875) holds no "Quiet scheduler (due.yml)" report, and its one scan failure, on 2 December at 08:20, was
cleared before the window began. **The acceptance holds:** audit, canary, fuzz and trends ran from `due.yml` on
merges for two weeks with the crons still in place, with no violation and no gap. S3.5's S3.2 dependency is now met;
its others (S3.3, S3.4 and S5.3) are not touched here.

*Dropped (the maintainer, 28 December 2026): the crons and the stamp batch stay.* S3.5 and S5.5, the
two slices that would remove them, are not taken.

- **The nightly (S3.5).** It is the only run of the complete `ci` profile on Windows and macOS: pull
  requests and `main` run `ci-os` there, without the corpus-wide `tsc` and `node` passes. The release
  leaves out its own Windows and macOS legs only when the latest nightly passed them, so without it
  every release would run them itself.
- **The stamp batch (S5.5).** Versions now move only at a release (#5586), so the batch no longer moves
  one under a release. It keeps the Book's Unreleased page and the ledgers current between releases.
- **What direction C asked for holds without them.** Nothing that matters depends on a cron: `due.yml`
  starts the periodic checks on merges, the sweep runs on every push to `main`, a quiet schedule raises
  an alert, and the release stamps whatever is still pending. The crons are a second trigger.

**Answers audit §6 Q6.** A cron that fires late is a delay; a cron that never fires is detected by
D10; and nothing correctness-bearing depends on it.

**Alternatives rejected, ranked.**

| Option | Why not (or why later) |
|---|---|
| Rely on cron and add retries | The audit's data: the platform delays daily crons 7 to 18 h and runs sub-hourly ones at 7 % of the expected rate |
| An external trigger (a Cloudflare Worker cron that dispatches workflows, or a GitHub App heartbeat) | Reliable, and this project runs on Cloudflare, but it is a second system with credentials that can start workflows; it needs the maintainer's decision on posture and a place for the secret (§10 Q9). Offered as the upgrade if D9's lazy trigger proves too coarse |
| Run the periodic checks on every merge | The cost the audit counted for `CodeQL` per commit (about 308 runner-hours in 22 days) |

### D10. Anything left on a schedule alerts when it goes quiet

**Target.** The `due.yml` workflow of D9 doubles as a **dead-man's switch**: for every gate in
`gates.toml` with a cadence, it checks that the gate's last completed run is no older than twice
its cadence, and if not, comments on the "CI health" issue (D8) and sets a repository status that
the release dispatch reads. It runs on every push to `main` and on pull request events (as `due.yml`, D9), and the release dispatch runs it too. Where a
cron remains (CodeQL, Scorecard), the same check is the alert. The check is itself event-driven, so
a silent scheduler cannot silence it; a repository with no events has nothing to protect.

*A failing run is reported too (#4919).* The check above alerts when a scheduled workflow goes missing; a workflow that runs every day and fails every day (the typed-HTML fuzz target, #4914) is the other half. `ci-health-runs.yml`
is triggered by the completion of each periodic workflow (the daily and weekly gates that are the only gate of their
workflow, so not `ci.yml`), maps the run to its gate and reports `failure`, `timed_out` and `startup_failure` to the
CI-health issue; a later success clears it, but only a failure this reporter raised. As a `workflow_run` workflow it
holds no permissions of its own, checks out only the default branch, takes every event value through `env:` as data
and acts only on this repository's `main`; a test pins each.

The reporter reports its own failure too (`report-self-failure`, a hidden tag in its note), and a later clean run clears only that tag.

A failing post-merge suite is reported too (#4938). `ci.yml`'s `suite-alert` job reads the push run's `Suite record (full)` conclusion and reports it under `ci-suite-record`: a record that is not green (a failed, cancelled or abandoned leg all count) on a commit that is still the head of `main` alerts, naming the legs; a green record on the head clears an alert of its own tag; a superseded run (a newer push landed, which may be what cancelled its legs) says nothing, because the newer run reports for itself.

**Answers audit §6 Q6.**

### D11. Measure continuously: time to merge, ejections, retried tests

**Target.** A `ci-metrics` workflow runs on `workflow_run` completion of `CI` and writes one small JSON file
per event (`runs/<run-id>.json`) to an orphan `ci-metrics` branch (so the history is not in `main`),
with a fetch, rebase and push retry because several `CI` runs finish within seconds of each other and
a concurrency group would drop all but one pending writer, and a weekly
digest is posted to the "CI health" issue by the lazy trigger.

| Metric | Source | Why |
|---|---|---|
| Time to merge (pull request opened or ready, to merged) | `pull_request` and `merge_group` events, `pulls/{n}` | The number `ci.yml` quotes once (median 36 min) and nobody recomputes |
| Queue ejections and their cause | `merge_group` runs, failing test names from the JUnit | The audit's 6.0 %, tracked as D7 lands |
| Retried tests (`FLAKY`) per test per week | The nextest JUnit (`<flakyFailure>`), already uploaded by every test job | The audit's missing number; `retries = { count = 1 }` hides them |
| Runner-hours by workflow and OS | Job durations | The savings in §8, checked |
| Silent gates | D10 | |

A test with more than N retries in 7 days is added to the tracking issue with its owner, so a
flake is found at its first recurrence rather than at the first red run.

**Answers audit §6 Q8.**

**S0.1 as built (#4826).** `scripts/ci/ci-metrics.sh` builds each row from the API and the nextest JUnit
artifacts and pushes it to `ci-metrics`; `.github/workflows/ci-metrics.yml` runs it on `workflow_run`.
The choices the table above leaves open:

- *Definitions are the audit's*, so its figures can be recomputed from rows: `duration_s` is
  `run_started_at` to `updated_at`, a job's `queue_s` is `created_at` to `started_at`. `ci-metrics.sh
  audit` replays the audit's window and reproduces every median of its §3.2; its run counts agree
  within 0 to 4 per event and conclusion (the window has gained runs since). For an even count the
  audit takes the element at index n/2 of the sorted durations, and so does the script.
- *Time to merge* is recorded on the push-to-`main` row (the latest `ready_for_review`, else opened,
  to `merged_at`), because a queue run ends before its pull request merges and a push run exists for
  every merge, cancelled or not. An *ejection* is a failed `merge_group` run, with its failing jobs
  and, where the artifacts are kept, its failed tests.
- *FLAKY* is a testcase with `<flakyFailure>` or `<flakyError>`. The XML is scanned with `grep`, never
  parsed, and capped; an artifact that holds no testcase, or cannot be read, is listed under
  `unreadable` so a format change or a partial read cannot read as zero flaky tests.
- *Trust.* A `workflow_run` job holds a write token and the run may be a fork's: it checks out the
  default branch's `scripts/ci` only, takes the run id as a number, treats everything it reads as data
  (`jq --arg`, never shell interpolation) and downloads no fork's artifacts. The token is `contents:
  write` for the one branch, `actions: read` and `pull-requests: read`; the `main` ruleset covers only
  the default branch, so no bypass is needed and the job cannot push to `main`.
- *Writes.* Each attempt starts from the branch's current tip and pushes without force, up to 8 times
  with jitter, because several runs end within seconds. A re-run of a run replaces its file. A failed
  API or git call fails the job; it never writes a partial row.

**S0.5 as built (#4886).** The rows already carry the retried tests (S0.1); S0.5 checks them against the
logs and surfaces them.

- *Checked against `grep FLAKY`.* nextest prints one `FLAKY n/m [time] (i/N) <binary> <test>` line per flaky
  test in a job's log, and the row's `junit.flaky[].test` is the JUnit `classname` and `name`, which is the
  same `<binary> <test>`. `ci-metrics.sh flaky-check <run-id>` compares the recorded row with the logs of the
  run's test jobs as sets of test names (a Windows log has carriage returns and colour codes, stripped
  first). On 2 Dec 2026 it matched on three runs, one on each OS that had a flaky test that day: a macOS run
  (`dev_inspect_agents`), and two Windows runs (`stream_request_body_workerd` and `shared_snapshots`, the
  tests #4578 and #4815 are about). The scan read 15,000 to 23,000 testcases per run, so it reads the real
  XML, not only the shape the tests assume.
- *The digest.* `ci-metrics.sh digest [DAYS]` writes, from the rows of the last DAYS days, the runs by
  event and conclusion, the queue ejections with their failing jobs, the time to merge, and a table of the
  retried tests (the runs each retried in and its retries). `ci-flaky.yml` posts it on the "CI health"
  issue through the alert sink as the gate `ci-flaky`: failing while a test retried more than
  `MAX_RETRIES` (3) times in the window, passing otherwise, so a flake is found once it recurs more than that. The
  digest is the note in either state (the sink now says "is passing", not "passing again", for a gate that
  was not failing); a digest that cannot be written reports failing, never silence. It
  is started weekly by `due.yml` (listed in `.github/due.toml`, gate cadence `weekly`, #4907), as D9 wants,
  and by hand or `workflow_call`; nothing here is on a schedule of its own.

**Alternatives rejected.** An external dashboard (another system); `actions/variables` for the
numbers (not a history); computing on demand from the API (the audit did this once; it took
hundreds of requests and cannot see `FLAKY` at all).

### D12. Security scans daily or weekly, not per commit

**Target.** `codeql.yml` drops its `push` and `pull_request` triggers and runs daily (and on
dispatch); `codeql-emitted.yml` stays daily; `scorecard.yml` runs weekly (it already has a weekly
cron and also runs on push, which goes). `Dependency review (PRs)` stays on pull requests (it is a
10-minute-timeout job that takes seconds and guards the supply chain at the point a dependency is
added). All three alert on silence (D10).

The audit's estimate for the saving is **about 300 runner-hours of CodeQL and about 17 of
Scorecard** over 22 days. The cost is that a code-scanning alert on a pull request's diff is no
longer shown on that pull request; none of these checks is required today, and CodeQL's default
setup remains an option if per-pull-request annotations are wanted (§10 Q10).

**Answers audit §6 Q9.**

---

## 6. Efficiency of the workflows

The maintainer is particularly keen on efficiency. This section collects the design's efficiency
decisions and the evidence for each; savings are in §8.

### D13. The efficiency programme

| # | Change | Evidence | Saves |
|---|---|---|---|
| E1 | OS tier on Windows and macOS pull request legs (D5) | Windows 735 and macOS 244 of 2,577 pull request runner-hours (est.); Windows leg 14 to 26 min, compile 6 to 10 of it | Runner-hours and the pull request critical path: Windows is the long pole |
| E2 | Retire `macos-tsc.yml` (**done in S3.4, #4897**) | 1,210 runs, 59 runner-hours; 34 % cancelled; `ci.yml` records that the tsc passes are OS-independent and run on Linux. What it checked that Linux does not is the corpus `tsc` pass's *memory* on a 7 GB macOS runner (v0.512.7). Today the post-merge macOS leg runs `ci-os`, which leaves that pass out, so until D6 makes the post-merge run the full suite the check runs on macOS in the nightly's full `ci` profile (daily) and in the release gate | 59 macOS runner-hours; a run per merge |
| E3 | CodeQL and Scorecard off the per-commit path (D12) | 308 and 17 runner-hours | About 300 runner-hours |
| E4 | One docs deploy run per merge (D13a) | 2,087 runs, 648 skipped, two triggers (`workflow_run` and `push`) per merge | About 25 runner-hours and the skip noise |
| E5 | No re-test at release (D2) | About 3.5 runner-hours and about 15 min per release | The release critical path |
| E6 | Apple and Windows cross-compile checks on Linux (`cargo check --target`) in place of `apple-cross-build` on a macOS runner | The job is 8 to 9 min on `macos-15-intel`; `cargo check` for a target needs no linker, only the target's std | About 8 macOS minutes per run of the job; **tried in S2.6 and does not work as planned: the C-dependency crates do not build for the targets on a stock Linux runner (§10 Q11), so the job stays and E6 saves nothing until a bundled C toolchain is tried**. **Superseded on 25 December (#5628):** with zig as the C toolchain, the Apple half of the job builds and links on Linux, so it uses no macOS runner |
| E7 | Fewer superseded runs | 1,098 cancelled pull request runs, about 650 runner-hours (est.) | Smaller once E1 lowers what each superseded run had started |
| E8 | A cache for the release ref | The macOS release leg found "No cache found" and compiled for 16 min 27 s | The macOS binary build is 19 min median, 30 max; a cache warmed by the post-merge run on the same runner image (the Intel runner) would cut it (to measure) |
| E9 | Windows compile | 6 to 10 min on a cache hit | A measure-first slice: incremental cache granularity, `sccache` on the Windows leg, or the OS tier's smaller compile (E1) |

**D13a. One docs deploy.** `deploy-site.yml` decides in `decide` whether to deploy (it compares the
changed paths against the last deployed commit and reads `ci.yml` results). Keep the logic, and
trigger on one event only, so a merge produces one run, not a `push` run and a `workflow_run` one.

*Done in S3.4 (#4897), and the event kept is `push`, not the post-merge `CI` completion this text
first named.* A merge through the queue has a passed `merge_group` run when it lands, so its `push`
can deploy at once. The `workflow_run` on `main`'s own run waits for a run that D6 keeps replaceable
by a newer one (one pending run per concurrency group), and on 22 November 2026 that left the site
65 minutes stale (ADR 0884). So `workflow_run` went, and the backstop it was (a commit the queue did
not test, such as the stamp's, deploys with the next merge's range, which `decide` now bounds by queue-passed commits alone so that the stamp's commit is inside it, instead of on its own run; a failed
deploy is re-run by hand) is what the one trigger gives up.

**Evidence the audit rules out as a saving.** The Linux unit and system tiers each compile the
workspace, but with a cache hit the compile is 14 to 19 s and 0.06 to 0.14 s (the system tier
reuses the first job's cache), so building once with `cargo nextest archive` and running tiers on
other runners would not help on Linux. It would on a cold cache and does not on a warm one. It
stays off the list until a measurement says otherwise.

---

## 7. The one-page picture

```
PR (draft)       Linux fast gates (lint, clippy, docs, Linux unit tier, cheap jobs)
PR (ready)       + Linux system tier, + OS tier on Windows and macOS (D5), + os-probe (D5)
Merge queue      Linux integration; goldens no longer shared (D7.1); no table checks (D7.2)
Push to main     Full suite on 3 OSes -> `Suite record (full)` (D2, D6); metrics (D11)
Every push, PR   `due.yml`: lazy trigger and dead-man's switch, independent of the suite (D9, D10)
Release dispatch Newest recorded commit R + stamp + page + generated-content checks -> S; merge tip
                 into S; one atomic push of main and the tag (D1) -> build 5 targets
                 once -> publish crates, npm, GitHub Release, canary (all re-run-safe) (D1-D3)
Periodic         CodeQL daily, Scorecard weekly, audit and canary on the lazy trigger (D9, D12);
                 every one alerts on silence (D10); all report to "CI health" with an owner (D8)
```

---

## 8. Estimated savings

Savings use the audit's measured durations and counts and say what they assume. Wall-clock is per
event; runner time is for the audit's 22-day window (so roughly three weeks).

| Change | Runner time (22 days) | Wall-clock | Assumption |
|---|---|---|---|
| E1 OS tier on pull requests | Windows 735 h and macOS 244 h are 979 h of 2,577 pull request hours. If the OS tier is 10 % of the tests and its compile is half of today's, the legs fall to about 25 to 40 % of their cost: **about 600 to 700 h saved** (range 450 to 800) | Windows is the long pole of the pull request run (median job 16.7, p90 24; the run's median is 22 min). With it at 5 to 10 min the run is bounded by Linux (system tier 11 min median): **from about 22 to about 12 to 14 min** | Measured in S2.1 (§8.1): the OS tier is about 7 to 16 % of the tests, and the compile of the candidate crates is about 38 to 53 % of today's (so "half" holds, and the saving is nearer the low end of the range than the high end); if the tier were 25 % of tests the saving is closer to 450 h |
| D12 CodeQL and Scorecard | 308 h and 17 h are 325 h; daily and weekly runs cost about 5 h: **about 300 h** | None on the merge path | Per-run duration unchanged |
| E2 `macos-tsc` | **About 59 macOS h** | None | Its coverage is already in the post-merge run |
| E4 docs deploy | **About 25 h** | None | Half of the 51 h is the duplicate trigger |
| D1, D2 release | About 3.5 h per release (**at most about 40 h** over the window; the tests ran in 5 of the 6 successful releases, so the plan rarely saved them) | **Tests 12 to 15 min off a 37-minute critical path, leaving 22 to 25** (p90 of the Release run is 45.6 min); no hand-tagging; no tag redone | Release cadence as in the window |
| D7.1 shared goldens | Realised by #4235 on 24 Nov, not counted here | The 13 pre-cut queue failures in the audit's sample; the ejections that remain (14 in the sample) are D7.3's | |
| D9 retire the batch stamp | The stamp job is small (about 30 h in the old per-merge form); the saving is the queue rebuilds (28 of 56 pull requests queued more than once on 24 to 25 Nov) | Pending files and the version stop depending on a stalled stamp pull request (76 h stall) | |
| E7 | Follows E1 | | |

**Total, runner time (est.): about 1,000 to 1,100 of the audit's about 3,700 `CI` hours plus
about 400 hours of non-`CI` workflows, so roughly a quarter of all runner time and about half of
the macOS and Windows hours.** The wall-clock gain that matters most is the pull request run
(median from about 22 to about 12 to 14 min) and the release critical path (from about 37 to about 22 to 25 min, bounded by the macOS Intel binary leg, 19 min median).
Neither depends on money: the repository is public, and what the savings buy is a faster path and
a smaller pool for the jobs that remain.

### 8.1 The OS tier, measured (S2.1, #4828)

Measured on `main` at `e91f9244c1` (2026-12-02), from Linux and read-only `gh api` calls; no
Windows machine was used. Method and limits are stated with each number.

**How many tests are OS-sensitive.** A static scan of every `#[test]` and `#[tokio::test]` in the
workspace (7,510, which matches the 7,463 to 7,510 that the Windows `ci-os` leg starts in its
logs). Each test function's text, up to the next `#[test]`, was matched against two patterns:

- *Strict* (the behaviour goes through the OS): `Command::new`, `std::process`, `cfg(windows)`,
  `cfg(unix)`, `std::os::`, symlinks, `canonicalize`, permissions, renames, CRLF literals, `spawn`,
  `kill`, `set_var`, `current_dir`, a built binary (`CARGO_BIN_EXE`, `cargo_bin`), file watching.
- *Broad* (strict, or the test touches fs at all): adds `std::fs`, `File::`, `TempDir`,
  `temp_dir`, `create_dir`, `read_to_string`.

| Crate | Tests | Strict | Broad |
|---|---|---|---|
| `bynk` | 1,573 | 156 | 463 |
| `bynk-tests` | 1,126 | 239 | 395 |
| `bynk-lsp` | 734 | 60 | 82 |
| `bynk-driver` | 351 | 30 | 69 |
| `bynk-check` | 977 | 16 | 24 |
| `bynk-project` | 224 | 8 | 16 |
| `bynk-emit` | 557 | 2 | 11 |
| `xtask` | 546 | 22 | 133 |
| the other ten crates | 1,422 | 13 | 39 |
| **Workspace** | **7,510** | **546 (7.3 %)** | **1,232 (16.4 %)** |

So the tier is about **550 tests (7 %) on a strict reading and about 1,230 (16 %) on a broad one**:
the "10 % of the tests" assumption in E1 sits inside the range, and the "25 %" case is not
reached. Limits: it reads text, so a test that reaches the OS only through a helper in another
function is missed (this undercounts strict), and a test that mentions a marker without depending
on it is counted (this overcounts). A file-level reading (any test in a file that mentions a strict
marker anywhere) gives 3,989 (53 %), which is the meaningless upper bound the doc warned about, since
helpers sit in most files. The count should be taken as 7 to 16 %, to be replaced by the real figure when
S2.2 seeds the tier, and it is not a classification: the 132-file registry (D5) still has to
decide each file.

**What the Windows leg costs today.** From the job logs of the last 25 successful pull request
runs (all with a warm cache): the single `ci-os` step is
`cargo nextest run --workspace --profile ci-os`. Compile (the `Finished ... in` line): **6 m 43 s
to 10 m 06 s, median 9 m 40 s**. Tests (the nextest summary): **9 m 30 s to 16 m 15 s, median
13 m 25 s**, for 7,463 to 7,510 tests in 181 to 182 binaries. The two together are a median of
about 23 min. (The job's other steps, about 3 min, are checkout, cache restore, `tsc` and the
wrangler pre-warm.)

**What the candidate crates alone would compile.** No Windows timings exist for a subset, so the
proxy is `cargo test --workspace --no-run --timings` on Linux (debug, cold target directory, 4 cores:
154 s wall, 602 s of CPU over 572 units, 198 test binaries), with each candidate set's cost taken as
the CPU time of its dependency closure (`cargo tree`) plus the test binaries of the named crates
only, which is what `cargo nextest run -p ...` builds:

| Set built | Share of the workspace's compile CPU | Test binaries | Windows compile if the share held (median 9 m 40 s) |
|---|---|---|---|
| `bynk-project` | 8 % | 3 | about 0.8 min |
| `bynk-driver` + `bynk-project` | 33 % | 11 | about 3.2 min |
| `bynk` + `bynk-driver` + `bynk-project` (the doc's candidates) | **53 %** | 70 | **about 5.1 min** |
| the same plus `bynk-lsp` | 74 % | 125 | about 7.2 min |
| floor: those three crates' libraries and no test binary | 38 % | 0 | about 3.7 min |

The point of the table is that **the closure is the cost**. `bynk` and `bynk-driver` depend on
`bynk-check`, `bynk-emit`, `bynk-ide`, `bynk-fmt` and `bynk-ts`, so the compiler is built whatever
tests are selected, and only the test binaries and `bynk-lsp` come off. A set of small `os_*`
binaries in those three crates would compile at about **38 to 53 % of today's Windows compile
(about 3.7 to 5.1 min, a saving of about 4.5 to 6 min of the 9 m 40 s)**; the test time would fall with the
selection (7 to 16 % of 13 min 25 s is 1 to 2 min, plus start-up), giving about 5 to 7 min of
compile and test, so a Windows leg of about **8 to 10 min with about 3 min of fixed steps**, against
about 26 today (see the note on the baseline below). That sits inside E1's "5 to 10 min" at its upper end, and does not support a leg much
below 8 min.
The only way to go lower is to cut the closure: an OS-tier crate that depends on `bynk-project`
and `bynk-syntax` alone is 8 % (about 50 s), which argues for placing the OS-sensitive code behind a
small crate, as the rejected `bynk-os` wrapper in D5 would.

Which baseline: the audit's Windows job median of 16.7 min (p90 24) covers its whole 22-day window,
and E1's "from about 22" run median rests on it. The 25 runs sampled here are the most recent, and
their whole Windows job (start to finish, not the sum of two medians) has a median of 26.4 min
(range 18.8 to 30.0). I could not reconcile the two beyond that: the suite has grown (7,463 to 7,510
tests in the sample), and the audit's window includes earlier, shorter runs. So today's leg is
probably longer than E1's baseline, which makes E1's wall-clock saving conservative; the shares
above, which are ratios, do not depend on which baseline is right. Re-baseline E1 from the
`Test suite (windows-latest)` durations when the slice lands.

Limits of the proxy: Linux debug units are not Windows ones. Cargo's timings include the link step
on Linux, so what is missing is the difference between the MSVC linker and the Linux one, applied to
each test binary. If a link weighs more on Windows, each set's share moves towards its
share of the binaries (70 of 198 for the three crates, 125 of 198 with `bynk-lsp`), which is below its
share of CPU (53 % and 74 %), so the proxy probably understates the saving for both sets. Cargo's
unit times vary with the core count and with what ran in parallel. The Windows step durations are
those of one runner image; the cold-cache cost was not sampled. The share should be re-measured on a
Windows runner once the S2.2 binaries exist (`cargo build --timings` in the `ci-os-tier` job's log
gives it directly); the decision it feeds, to select by binary and not by name, does not depend on
the exact figure.

---

## 9. Slice plan

Ordered. Every slice is small, mergeable on its own, and leaves CI and the release working: no slice
removes the old mechanism until its replacement has run beside it. Where a slice changes a
workflow that another lane has unmerged, it says so.

### 9.0 Slice index and start order

One line and one acceptance criterion for each slice, in the order I would start them, for cutting
into per-slice issues. "Wave" is one more than the latest wave among the slices a slice depends on
(the "Depends on" columns below), so a slice never starts before its dependencies have merged;
within a wave, slices are independent and may run in parallel lanes. Waves ignore the next rule.
**Release in flight:** slices that touch `release.yml`, the stamp (`stamp-batch.yml`,
`stamp.yml`) or the release plan wait until no release is in flight (at settling, v0.884.8 was not
yet tagged; another lane also holds an unmerged `release.yml` test-job change that S5.3 follows).
The "Before the tag" column says which slices may begin at once (those marked Yes, once their
dependencies have merged); the ones marked No wait for the release to be tagged whatever their wave.

| Wave | Slice | Title | Acceptance criterion | Before the tag? |
|---|---|---|---|---|
| 1 | S0.1 | Collect CI metrics | An orphan `ci-metrics` branch gets one file per completed `CI` run, and the last 20 runs' rows match the audit's figures | Yes |
| 1 | S0.2 | Gate registry and the CI-health issue | `cargo xtask gates --check` fails on an unmapped job; every gate has the maintainer as owner; one issue is edited in place | Yes |
| 1 | S0.4 | One `xtask release` command; sidebar and routes (#4805) | A dry run writes the page, the sidebar and the published route, and `verify` checks all three | **No** (`release.yml`) |
| 1 | S1.1 | Deduplicate the goldens' shared support files | **Done by #4235 (24 November 2026):** shared sources are one snapshot under `fixtures/shared/` and each fixture's `expected/` file is a marker, checked strictly both ways | Done |
| 1 | S1.3 | Queue-branch experiment and the fixture-output conflict class (**done 2 December 2026**) | Whether a workflow can push to a merge-queue branch is recorded in §10 Q4; the frequency and causes of fixture-own-output queue failures (contract hashes, test and handler files) are measured; D7.3's form is proposed from both | Done |
| 1 | S2.1 | Measure the OS tier | **Done (#4852):** the OS-sensitive test count and the Windows compile of the candidate crates alone are recorded in §8.1 | Done |
| 1 | S2.6 | Cross-target `cargo check` on Linux | **Tried in S2.6 (#4829): fails on a stock Linux runner, so `apple-cross-build` stays; see §10 Q11.** A zig cc or cargo-xwin route is untried. **Superseded on 25 December (#5628):** the zig route works for Apple, and the job now runs on Linux | Decided |
| 1 | S4.1 | `xtask sync` for the Wrangler pin | A simulated Dependabot bump passes with no hand step and the workflows read the manifest | **No** (workflow pre-warm lines, `release.yml`) |
| 2 | S0.3 | `due.yml`: lazy trigger and dead-man's switch | A quiet sweep or stamp batch raises an alert on its first run, and `due.yml` runs when the suite is red or cancelled | Yes |
| 2 | S0.5 | Report `FLAKY` counts | A step records the retried-test count per run, equal to `grep FLAKY` on three sampled runs | Yes |
| 2 | S2.2 | OS-tier convention, profile and `tier-probe` assertion | `ci-os-tier` selects the seed tests, `tier-probe` asserts the OS tier is a subset of the normal tiers, and the total test count is unchanged | Yes |
| 2 | S3.1 | `Suite record (full)` check run | Each merged commit's post-merge run ends with a record created by the `github-actions` app that agrees with its jobs | Yes |
| 2 | S4.2 | `tools.toml` for the other pins | Bumping one tool changes one file | **No** (`with:` blocks in `release.yml`) |
| 2 | S4.3 | Dev Container feature generated by `sync` | The feature script and its version move together with the pin | **No** |
| 2 | S5.1 | Release dry run | On a throwaway branch it produces the diff a hand release produces, refuses a diff outside the allowlist and runs the generated-content checks | **No** |
| 3 | S1.2 | Move the generated-content checks to the release run | They no longer run on pull request, queue or post-merge, and the release dry run fails on a stale generated file | **Partly done (#4946):** the greenfield table, the editor contract snapshot and the decisions index moved; the site-read generated files stay on pull requests until the follow-up below | **No** |
| 3 | S2.3 | OS tier beside the full suite on ready pull requests | **Done (28 December 2026, #4899); see the second review under D5.** Two weeks of comparisons are recorded and every pull request the full suite failed and the OS tier passed has a fix or a new test | Yes |
| 3 | S2.4 | `os-probe` and the baseline registry | A new OS-touching file without an entry fails in the Linux job; every `covers` resolves; the `triage` count only falls | Yes |
| 3 | S3.2 | The nightly's content onto the lazy trigger | Audit, canary, fuzz and trends run from `due.yml` on merges for two weeks with the crons still in place | Yes |
| 3 | S3.3 | Sweep on event and a `/ci` command | A pull request whose event was dropped (a stale head) is found within one merge; `/ci` re-triggers it | Yes |
| 3 | S3.4 | CodeQL daily, Scorecard weekly, retire `macos-tsc`, one docs deploy | The per-commit runs stop; the daily and weekly runs appear; a paused one alerts; a merge produces one docs deploy | Yes |
| 3 | S5.2 | Atomic push and tag (behind `dry_run: false`) | **Built (28 December 2026), on the tip of `main`; see "As built" under D1. Its first real release is still to come.** An `-rc` release end to end; a `main` move between the merge and the push is retried and nothing is published until the atomic push succeeds; a conflict outside the three stamp-class resolutions aborts naming the paths | **No** |
| 4 | S2.5 | **Not taken for now (28 December 2026; D5).** Switch the pull request OS legs to the OS tier | Ready-stage Windows and macOS legs run only the OS tier, the post-merge full suite passes, and a revert has been rehearsed once | Yes (gated by S2.3 and S3.1) |
| 4 | S5.3 | Replace `plan` and `test` with the suite record | **Met by reuse (28 December 2026):** `plan` and `test` stay, and a release cut by `release-cut.yml` takes its parent's results, so it runs no test the parent and the latest nightly passed. A release with a record runs no tests; one without waits (bounded) then proceeds or fails; no test job runs at release | **No** |
| 4 | S5.4 | Resumable release steps | **Built (28 December 2026):** the publishing steps were already safe to re-run, and a second dispatch is refused with the reason. A release with a failed leg completes via "Re-run failed jobs", and a second dispatch of the same version is a reported no-op | **No** |
| 5 | S3.5 | **Dropped (28 December 2026; see D9).** Remove the nightly and sweep crons | Two weeks with no cron-triggered runs and `due.yml` quiet; the release plan no longer reads the nightly | **No** (follows S5.3) |
| 5 | S5.5 | **Dropped (28 December 2026; see D9).** Retire the stamp batch and `stamp.yml` | Two releases stamped by the run alone, and the ledgers match a replay of the old process | **No** (the stamp) |

Wave 1 slices have no dependencies. Those that may begin at once (marked Yes) are S0.1 and S0.2
(S1.1, S1.3 and S2.1 are done, and S2.6 was tried and decided: the job stays, §10 Q11); the first to start should be S0.1 (it measures whether a fix lowers the queue's ejections; S1.3 decided that the remaining ones get the one-click patch). S0.4 and S4.1 are also in Wave 1 but wait for the tag.

The detail of each slice follows, by phase.

**Phase 0: measure, and fix what is cheap and independent.**

| # | Slice | Depends on | Risk | Verified by |
|---|---|---|---|---|
| S0.1 | `ci-metrics` collector (D11): `workflow_run` appends a line to an orphan branch; the digest in the "CI health" issue | none | Low: it only observes | The rows for the last 20 runs match the audit's numbers; one week of data |
| S0.2 | `.github/gates.toml`, `cargo xtask gates --check`, the "CI health" issue and the alert sink (D8) | S0.1 helpful, not needed | Low | The check fails on an unmapped job in a test pull request; the issue updates in place |
| S0.3 | The `due.yml` workflow and dead-man's switch for the schedules that exist today (D9, D10), without moving anything off cron yet | S0.2 | Low | It raises an alert for the sweep and stamp batch (which are demonstrably quiet) in its first run |
| S0.4 | `xtask release` writes the sidebar and published route (#4805) and `verify` runs the same check | none | Low | A release dry run produces all three files; `verify` passes on them |
| S0.5 | Report `FLAKY` counts from the JUnit (a step in the existing test jobs, no behaviour change) | S0.1 | Low | The count matches `grep FLAKY` on three sampled runs |

**Phase 1: remove the cause of queue ejections.**

| # | Slice | Depends on | Risk | Verified by |
|---|---|---|---|---|
| S1.1 | Deduplicate the goldens' shared support files (D7.1): **done by #4235 on 24 November 2026**; no slice remains | none | n/a | The shared-snapshot harness (`support/shared_snapshots.rs`) is already in `main` |
| S1.2 | *(Partly done, #4946: the greenfield table, editor contract and decisions index moved; the site-read generated files follow once `deploy-site.yml` regenerates them.)* Derive the tables and ledgers (D7.2): move `greenfield_status_table_is_current`, the generated-page and the editor-contract checks from the pull request, queue and post-merge gates to the release run (D1 step 3); keep the growth probes | S0.4, S5.1 (the checks need a release run to move to; the dry run is enough) | Medium: it changes what a pull request can break | The remaining checks catch a deliberate regression in a test pull request; the audit's 7 table failures per 34 do not recur |
| S1.3 | **Done 2 December 2026** (result in §10 Q4 and D7.3). The queue-branch experiment, plus measuring the fixture-own-output conflict class (the queue failures since #4235: contract hashes, per-fixture test and handler output), and, from both, D7.3's form | none | Low | The experiment's result recorded in this doc's §10 Q4; causes with counts, as incident counts and the fixtures involved (the culprit pull requests were not tabulated in this pass; D7.3's form does not depend on them); D7.3's form proposed |

**Phase 2: the OS tier.**

| # | Slice | Depends on | Risk | Verified by |
|---|---|---|---|---|
| S2.1 | Measure: the OS-sensitive tests' count and the Windows compile of the candidate crates alone, on a branch: **done by #4852 (2 December 2026); no slice remains** | none | n/a | The numbers are in §8.1 |
| S2.2 | **Done 2 December 2026 (#4887).** The convention and the seed set: `os_*` binaries and `mod os`, the `ci-os-tier` profile, and the `tier-probe` assertion | S2.1 | Low: tests move, none is removed | `tier-probe` passes; the full suite's test count is unchanged |
| S2.3 | **Done (#4899), reviewed 28 December 2026.** Run the OS tier and the full suite side by side on ready pull requests, and compare | S2.2 | Medium: both run, so it costs more for the trial | For two weeks: every pull request where the full suite failed on an OS and the OS tier passed is a tagging gap; add tests until none |
| S2.4 | `os-probe` and the baseline registry (D5), in the Linux pull request job | S2.2 | Low: it starts as a ratchet over the existing 132 files | The probe fails for a new file in a test pull request; the baseline count falls as files are triaged |
| S2.5 | **Not taken for now (28 December 2026; D5).** Switch the ready-stage Windows and macOS legs to the OS tier; the full suite stays post-merge | S2.3 clean, S3.1 (so the post-merge record exists) | Medium: an OS-only break reaches `main` and is found post-merge | The post-merge record; the policy of §10 Q2; a revert path rehearsed once |
| S2.6 | Linux `cargo check --target` for Windows and Apple in place of `apple-cross-build` (E6): **tried (#4829); fails in the C build scripts, so the job stays and no slice remains** (§10 Q11) | none | n/a | A zig cc or cargo-xwin route would reopen it. **Superseded on 25 December (#5628):** reopened and done for Apple with zig |

**Phase 3: leave the cron, consolidate the periodic and per-commit workflows.**

| # | Slice | Depends on | Risk | Verified by |
|---|---|---|---|---|
| S3.1 | The post-merge `Suite record (full)` check run (D2, D6) | S0.1 | Low: it adds a check run | The record exists on each merged commit; it agrees with the jobs |
| S3.2 | **Done (#4902), reviewed 16 December 2026: no violation and no gap in two weeks.** Move the nightly's content (D6): the `audit` job and the periodic workflows onto the lazy trigger; keep the cron as a second trigger until the lazy one has run for two weeks | S0.3, S3.1 | Low | Each periodic workflow's run times show it ran on merges; the dead-man's switch is quiet |
| S3.3 | `ci-sweep` becomes sweep-on-event, with the `/ci` command (D9) | S0.3 | Low | A pull request whose `pull_request` event is dropped (simulated by a stale head) is found within a merge |
| S3.4 | CodeQL and Scorecard cadence (D12); retire `macos-tsc.yml` (E2); one docs deploy trigger (D13a) | S0.3 | Low | The per-commit runs stop; the daily and weekly runs appear; the alert fires if one is paused |
| S3.5 | **Dropped (28 December 2026; see D9).** Remove the nightly and sweep crons (the stamp batch's schedule stays until S5.5) | S3.2 to S3.4, and S5.3 (the release plan reads the nightly until the suite record replaces it) | Low | Two weeks with none, and the dead-man's switch quiet |

**Phase 4: one source for each shared fact.**

| # | Slice | Depends on | Risk | Verified by |
|---|---|---|---|---|
| S4.1 | `cargo xtask sync` for the Wrangler pin, replacing the guard's bless; workflows read the manifest through a `read-pins` action; goldens hold a placeholder | none | Low | A simulated Dependabot bump passes with no hand step (the case of #4798) |
| S4.2 | `tools.toml` for the other pins, read by `install-tool.sh`, `install-binaryen.sh` and the actions | S4.1 | Low | A bump of one tool changes one file |
| S4.3 | The Dev Container feature rewritten by `sync` with its version bumped (the case of #4802) | S4.1 | Low | The feature's version moves with its script |

**Phase 5: the release.**

| # | Slice | Depends on | Risk | Verified by |
|---|---|---|---|---|
| S5.1 | The release dispatch in dry-run mode: stamp, page and allowlist check on a throwaway branch, no push | S0.4 | Low | It produces the diff a hand release produces, and refuses a diff outside the allowlist |
| S5.2 | The push and tag steps, with the fast-forward guard and the tag idempotence (D1, D3), behind a `dry_run: false` input; hand-tagging still works | S5.1 | **High**: it uses the bypass to push `main` and a tag; the tag ruleset question (§10 Q7) is open | A release of a pre-release tag (`-rc`) end to end; a `main` move between the merge and the push is retried and nothing is published until the atomic push succeeds; a conflict outside the three stamp-class resolutions aborts naming the paths |
| S5.3 | Replace `plan` and `test` by the suite record (D2) | S3.1, S5.2, and **the release.yml test-job change another lane holds unmerged** | Medium: a release with no re-test | A release where the record is present and one where it is missing and the run waits for the post-merge run and then proceeds (or fails after its bound); the audit's re-test (about 15 min) is gone from the release's timeline |
| S5.4 | Resumability and the step summary (D3) | S5.2 | Low | A release with a deliberately failed `binaries` leg is completed by "Re-run failed jobs"; a second dispatch of the same version is a no-op that says so |
| S5.5 | **Dropped (28 December 2026; see D9).** Retire `stamp-batch.yml` (with its schedule) and `stamp.yml`; stamping only in the release (D9) | S5.2 to S5.4 used for at least two releases | Medium: pending files accumulate between releases | Two releases stamped by the run alone; the ledgers agree with the old process on a replay |

**Order and parallelism.** Phase 0 first, because it gives the numbers every later slice is judged by
and an alert for what is silent today. S1.1 (the golden dedupe) is already done (#4235); S1.3 (the queue-branch experiment and the
measurement of the remaining fixture-output conflicts) is done and chose the one-click patch for the queue's remaining ejections; S1.2 (generated-content checks to the release run)
cannot land before a release run exists, so it follows S5.1. Phases 2, 3 and 4 are otherwise
independent and can run in parallel lanes (S2.5 waits for S2.3 and S3.1). Phase 5 carries the only
high-risk slice (S5.2), and by then the record (S3.1), the generated page (S0.4) and the sync
(S4.1) exist. S3.5 and S5.5, the two slices that remove a cron, were to come last and are dropped (D9): the nightly is read by
the release plan until S5.3, and the stamp batch is what stamps until S5.5.

---

## 10. Questions for the maintainer, and what was decided

| # | Question | Why it matters | My lean | Decided (2 December 2026) |
|---|---|---|---|---|
| Q1 | Is a direct push to `main` by the release run, through the ruleset bypass the stamp App already holds, acceptable for a commit the allowlist proves is stamp-class only? | D1; the alternative is a release pull request and its 33 to 98 minute wait | Yes, with the allowlist, the fast-forward guard and a dry-run period | Agreed as leaned |
| Q2 | When the post-merge full suite fails on an OS the OS tier missed, what happens: block the queue, revert, or fix forward with an alert to the gate's owner? | D6, S2.5; a break can reach `main` for about 25 minutes | Fix forward with the owner alerted, a block only for a failure the release depends on (the release dispatch refuses without the record) | Agreed as leaned |
| Q3 | Does the macOS leg run on pull requests at all (OS tier), or only post-merge? | The audit found macOS runner concurrency "materially tighter", and `MACOS_ON_PRS` is the existing switch | OS tier on Windows in pull requests, macOS post-merge until S2.3's comparison says macOS-only gaps exist | Agreed as leaned |
| Q4 | Can a workflow push a commit to a merge-queue branch? | D7.3 chooses between blessing in the queue and a one-click patch; S1.3 runs the experiment, but you may know | Assume not and build the patch form | Agreed as leaned. **Result (S1.3, 2 December 2026): no.** A workflow can create a ref in the queue namespace but a push to the queue branch is refused (`GH006`), and the queue's entry stays on its head; D7.3 is the patch form |
| Q5 | Who owns each gate (D8)? | The owner field is blank until you fill it | | The maintainer owns all gates for now |
| Q6 | Who may dispatch a release, and should it use a protected Environment? | `release.yml` records that the trusted publishers on crates.io and npm are registered with "no environment"; adding one means re-registering them | Maintainers only; an Environment is a separate decision (the notes in `release.yml`) | Agreed as leaned |
| Q7 | Should the deferred `v*` tag ruleset land with S5.2? | Tags are not covered by the `main` ruleset today; a dispatched release that pushes a tag is the natural point | Yes: restrict tag creation to the maintainer and the release App | Agreed as leaned |
| Q8 | Must `Suite record (full)` exist before a release can be dispatched, or only be checked by the run (which pins the newest recorded commit and waits, bounded, for an in-flight one)? | D1 step 1, D2; the first refuses early, the second absorbs the usual 25-minute gap after a merge | Checked by the run | Agreed as leaned |
| Q9 | Is an external trigger (a Cloudflare Worker cron or a GitHub App heartbeat) acceptable as the upgrade if the lazy trigger proves too coarse? | D9; it adds a second system holding a credential that can start workflows | Not now; revisit if the lazy trigger's period is missed | Agreed as leaned |
| Q10 | Is losing per-pull-request CodeQL annotations acceptable? | D12 | Yes, none is required; CodeQL's default setup is the fallback if wanted | Agreed as leaned |
| Q11 | Does `cargo check --target aarch64-apple-darwin` and `--target x86_64-pc-windows-msvc` work on Linux for the workspace (build scripts, `cc` crates)? | E6; a failure means the job stays | Tried in S2.6 (2 December, Rust 1.98.0, Linux, `--locked`, `cargo check --workspace --target ...`): **it fails, so `apple-cross-build` stays.** Both targets fail in build scripts, before any Rust is checked. `psm` (assembly through `cc`; reached through `stacker`, `recursive`, `sqlparser` and `bynk-check`, so nearly every crate depends on it) fails with the host `gcc` on both targets (`-arch`, `-mmacosx-version-min` and the Windows `.def` directives are not understood). With `CC` set to the host `clang`, `psm` builds, but `stacker` (needs `windows.h`, for MSVC) and `libsqlite3-sys` (needs the target's libc headers, for Darwin) fail, and `ring` also compiles C. No target sysroot exists on a stock Linux runner. Untried, and a possible future route: `zig cc` as `CC` (bundles Darwin and mingw headers; the MSVC target would still need `windows.h`, and `ring` on MSVC may need `nasm`) or `cargo-xwin` for Windows (it downloads the Microsoft CRT and SDK, which the environment this was tried in could not reach; a GitHub-hosted runner can, so it is not ruled out). Neither was tried here: `zig cc` adds a setup step and `cargo-xwin` a download; revisit if the macOS minutes become worth it (about 8 per run of a job that runs only on release-workflow changes and the nightly) | Decided: the job stays. **Superseded on 25 December (#5628):** `zig cc` was tried through cargo-zigbuild and builds, links and passes the macOS test suite for both Apple targets without Apple's SDK, so the job moved to Linux. Windows is unchanged |
| Q12 | Release cadence: on demand only, or also automatically after N merged increments? | D1 is on demand; an automatic release is a trigger problem (D9) | On demand | Agreed as leaned |
| Q13 | Is the golden layout change (D7.1) acceptable for review? | A fixture's directory no longer shows its full expected output | Yes: the shared snapshot is reviewed once and a fixture shows only what is its own | Agreed as leaned; moot, the layout has been in place since #4235 |

All thirteen were answered on 2 December 2026 as the last column records. What remains open is
factual, not a decision:

**Live checks the design needs on GitHub (only the queue-branch push of Q4 was done, by S1.3):** that the stamp App's bypass covers a
tag and a `main` push from a `workflow_dispatch` run; that `git push` of a fast-forward under that
bypass fails safely when `main` moved; that the bypass accepts a merge commit on `main` (the ruleset
may require linear history); that `workflow_run`-triggered
metrics see merge-queue runs.

---

## 11. Risks

| Risk | Where | Mitigation |
|---|---|---|
| An OS-only break reaches `main` | D5, D6 | The comparison period (S2.3), the post-merge record, the release dispatch refusing without it, a rehearsed revert |
| The tag-and-push path publishes the wrong thing | D1 | The allowlist, the fast-forward guard, a dry-run mode first, the tag ruleset (Q7), pre-release rehearsal |
| A bot-applied golden patch hides a real regression | D7.3 | The patch is a visible diff on the pull request, restricted to golden paths; a diff anywhere else fails as today |
| The lazy trigger is too coarse | D9 | It is measurable (D11); Q9 is the upgrade |
| The probe's registry rots | D5 | A ratchet that only falls, a failure on any new file, and `covers` entries that must resolve in `nextest list` |
| Slices collide with a lane's unmerged workflow change | S5.3 | Named in the slice; the coordinator sequences |

## 12. Out of scope

Language and compiler changes; the test suite's contents beyond moving OS-sensitive tests; the registry
service's own CI (`bynk-lang/registry`); the org canary
(`bynk-lang/.github`); billing or runner purchasing (the repository is public); self-hosted
runners (`SELF_HOSTED_LINUX` exists and is unused by any sampled job; a change in that
variable is orthogonal to this design).

## 13. Docs delta

When the slices land: `bynk-release-discipline.md` §3 (the release procedure) is replaced by D1;
the `ci.yml`, `release.yml` and `stamp-batch.yml` header comments are rewritten to match; the
tracks README row below is updated through the slices; the audit gets a pointer to this track.
