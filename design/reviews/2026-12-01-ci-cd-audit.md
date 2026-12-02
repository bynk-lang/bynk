# CI/CD audit (read-only)

*Taken 1 December 2026 (about 21:30 UTC) over runs created 10 November to 1 December 2026. Observations only: no workflow, script or test was changed, and nothing was dispatched, re-run or deployed to collect this. It is the evidence base for the planned CI/CD redesign, not a design.*

## 1. Summary

1. **Volume.** 16,276 workflow runs in 22 days (about 710 a day). `CI` is 35 % of them, `CodeQL` 25 %, the docs deploy 13 %, `Scorecard` 9 %, `macOS tsc` 7 %. One merge to `main` starts at least eight workflows (§3.1).
2. **Cost is wall-clock, not money.** The repository is public, so hosted minutes are free. By a stratified estimate `CI` used about 3,700 runner-hours in the window (63 % Linux, 26 % Windows, 11 % macOS). Runner queueing is currently small (p90 63 s on Linux, 32 s on macOS; 14 of 22,000 sampled jobs waited more than 10 minutes). The costs that remain are the length of the critical path and the human attention spent on red runs.
3. **A merge takes three runs of the same code.** The pull request run (median 22 min on the ready set), the merge-queue run (median 9.7 min, Linux only) and the post-merge `push` run (median 25 min, all three OSes). The release then runs the suite a fourth time unless it finds a complete green `ci.yml` run on the tagged commit (§2.3).
4. **29 % of `CI` runs end cancelled** (1,682 of 5,716). 1,098 are superseded pull request runs (about 650 runner-hours by estimate) and 580 are `push` runs that a newer push displaced (§4.2).
5. **The merge queue is the most expensive place to fail.** 81 of 1,340 queue runs failed (6.0 %; 9.6 % in the week of 23 November). In a log sample of 34 failed queue runs, 27 failures were one test, `integration::e2e::positive_fixtures`: 13 of them before #4235 (24 November 21:12 UTC), from golden snapshots that each held copies of shared sources (removed that day by #4235), and 14 after, from a fixture's own output colliding with a concurrent emitter change (§4.1, corrected 2 December).
6. **The release is the least reliable pipeline.** 3 of its 11 runs in the window failed and needed a person (page missing twice, a runner shortage once), and the v0.884.5 release re-ran every leg partly through two bugs in `release-test-plan.sh`, then its macOS leg timed out at 40 minutes on a cold cache (§4.3).
7. **Scheduled workflows barely run.** The `*/30` sweep fired 69 times in 22 days (about 1,000 expected). Daily crons fire 7 to 18 hours late. The scheduler is the cause, not a workflow setting, and the safety nets that depend on schedules (the sweep, the nightly, the stamp batch) are weakest when needed (§4.7).
8. **Failures are mostly real or mostly structural, not infrastructure.** Of the sampled failing test jobs, none showed a registry, network or runner error except one `ETARGET`. They are golden-output conflicts, ratchet/table checks, and genuine test failures (§4.5). What the API cannot show is flakes that the one automatic retry hides.
9. **Version pins and generated files are held in step by guards, not by construction.** The Wrangler pin lives in 14 files (#4798, #4802); the release page needs a separate command run before tagging (#4805).
10. **The questions the redesign must answer** are in §6, with ranked options and no decision.

## 2. Inventory

### 2.1 Workflows (15 files in `.github/workflows/`)

Triggers: `PR` pull request, `MG` merge group, `push` push to `main` unless stated, `cron` schedule, `disp` manual dispatch, `tag` push of a `v*` tag, `wfr` `workflow_run`.

| Workflow | Triggers | Gates or produces | Jobs (OS legs) | Timeouts (min) |
|---|---|---|---|---|
| `ci.yml` | PR, MG, push, cron `0 7 * * *` | **`CI green` is the only required status check.** Also feeds the release plan and the docs deploy | 27 jobs: `changes`, lint, clippy, api-docs, test (Linux), test-os (Windows, macOS), test-system (Linux), node-floor, msrv, wasm, registry-core-wasm, web-assets, site, grammar, runtime, drift, dependency-review, devcontainer-feature, installers-lint-ps, installers-smoke (3 OS), apple-cross-build, coverage (nightly), then `ci-fast`, `promote`, `ready-gate`, `ci-green`, `nightly-report` | 5 to 45; tests 40 |
| `release.yml` | tag `v*`, disp | GitHub Release, crates.io, npm, registry wasm, editor contract, org canary dispatch | verify, plan, test (3 OS), tests-passed, binaries (a matrix of Linux, macOS and Windows targets), web-assets, registry-core-wasm, editor-contract, release-notes, github-release, canary, publish-crates, publish-npm, release-complete | 5 to 45; tests 40, crates 40 |
| `release-bootstrap.yml` | disp | Token-based publish when trusted publishing is not yet set up | verify (Linux suite), publish-crates, publish-npm | 20 to 40 |
| `stamp-batch.yml` | cron `17 */3 * * *`, disp | Opens one stamp PR per batch and arms auto-merge | stamp | 40 |
| `stamp.yml` | disp | Emergency stamp straight to `main` through the ruleset bypass | stamp | 40 |
| `deploy-site.yml` | wfr (CI), push, disp | Docs site to Cloudflare Pages | decide, deploy | 15, 40 |
| `codeql.yml` | push, PR (paths-ignore docs), cron | Code scanning (not required) | analyze (matrix of languages) | 60 |
| `codeql-emitted.yml` | cron, disp | Scan of emitted TypeScript | scan, report | 45 |
| `macos-tsc.yml` | push (path filter), disp | `tsc` corpus check on macOS (not required) | tsc-verify (macOS) | 40 |
| `registry-canary.yml` | cron, disp | The registry service on `main`'s toolchain; floats Wrangler on purpose | canary, report | 45 |
| `fuzz.yml` | cron, disp | Daily fuzz (parse, compile, template) | fuzz (3 targets) | 30 |
| `devcontainer-feature-publish.yml` | wfr (Release), disp | Publishes the Dev Container feature to GHCR | test, publish | 30, 15 |
| `greenfield-trends.yml` | cron weekly, disp | Refreshes trend rows via a bot PR | refresh | 40 |
| `scorecard.yml` | push, cron weekly, branch-protection event | OpenSSF Scorecard | analysis | 20 |
| `ci-sweep.yml` | cron `*/30`, disp | Finds pull requests and queue groups that got no `CI` run | sweep | 10 |

Not in the repository but present in Actions history: `Claude PR Review` (523 runs, app-owned), `Dependabot Updates` (76 runs), and two throwaway workflows, `diag-4579` and `tmp-job-flake` (3 runs between them).

### 2.2 Composite actions and scripts

| Item | What it does |
|---|---|
| `.github/actions/install-tool` | Installs a prebuilt Rust tool (nextest, wasm-bindgen-cli) from its GitHub release through the API with the job token, checking a sha256. Replaced `taiki-e/install-action` after anonymous downloads returned 504s on 9 November |
| `.github/actions/binaryen` | Pinned, authenticated wasm-opt install. Replaced `apt-get install binaryen` after the Ubuntu mirrors were unreachable for three hours on 11 November |
| `.github/actions/tree-sitter-deps` | `npm ci` for the grammar with the CLI binary fetched authenticated (same 9 November class) |
| `.github/actions/playwright-chromium` | Playwright with apt's `.deb` files served from the Actions cache (a mirror once fetched 25 MB at 49 kB/s) |
| `scripts/ci/release-test-plan.sh` | Decides which release test legs may be skipped (§2.3) |
| `scripts/ci/run-unless-sibling-fails.sh` | Polls the run's jobs API and stops the system tier early if the unit tier fails |
| `scripts/ci/ci-sweep-report.sh` | Reports the sweep's findings |
| `scripts/ci/gh-release-fetch.sh`, `install-tool.sh`, `install-binaryen.sh`, `tree-sitter-deps.sh`, `devcontainer-feature-prefetch.sh` | Authenticated downloads for the actions above |
| xtask commands called from workflows | `stamp --apply` (3 call sites), `release-page --apply` (named in `verify`'s error), `greenfield-status --check-growth` and `--trend-only`, `tier-probe`, `editor-contract`; `cargo test -p xtask` runs the drift guards (`drift` job) |

### 2.3 How the pieces connect

**Stages inside `ci.yml`** (ADR "ci-staged-gates"; the header comment is the specification):

| Event | What runs |
|---|---|
| Draft PR push | Linux only: lint, clippy, API docs, the Linux unit and integration tier, path-gated cheap jobs. **`CI green` fails by design at the end of a draft-only run** |
| Ready PR | The draft set, then (after `ci-fast` passes) `ready-gate`: Windows, macOS (when the repository variable `MACOS_ON_PRS` is `true`; the data suggests it is, since macOS ran on 196 of 474 sampled PR runs), the Linux system tier, Node floor, MSRV |
| Merge queue | Integration only: the draft set on Linux. No ready set, no cache save |
| Push to `main` | Every job the queue did not pass on that commit (`queue_passed`), so Windows, macOS and the system tier always run here |
| Nightly (cron 07:00) | Everything, unfiltered, full `ci` profile on all three OSes, coverage, installer smokes, Dev Container test. A failure opens or comments on one tracking issue |

`changes` also chooses runners (`SELF_HOSTED_LINUX` switch; every sampled Linux job ran on hosted `ubuntu-latest`), the stage, the OS list and which jobs the queue already passed.

**Release plan (`release-test-plan.sh`).** `release.yml`'s `plan` job looks up `ci.yml` runs on the tagged SHA through the REST API: the `push` run first, then the `merge_group` run. A Linux leg is dropped only on an explicit `success` of both `Test suite (ubuntu-latest)` and `System tests (Linux)`. A Windows or macOS leg is dropped only if its own job passed *and* the Linux pair passed *and* the latest nightly's leg for that OS passed. It fails closed: no run, a cancelled or failed job, a skipped one or a lookup error keeps the leg. A manual dispatch always runs every leg. `macos-latest` is the name matched in `ci.yml`; the release runs it on `macos-15-intel` (#4263).

**Docs deploy (`deploy-site.yml`).** `decide` reads `ci.yml` runs (queue-green and main-green) and compares the changed paths against the last deployed commit, then `deploy` builds and publishes with a pinned `wrangler@4.112.0`. It runs on both `push` and `workflow_run`, so most merges produce two runs; 648 of 2,087 are `skipped`.

**Stamp.** `stamp-batch.yml` opens one `chore(stamp)` PR from the pending files and arms auto-merge, and does nothing while a `stamp/*` PR is open. After two further slots (6 h) an open stamp PR makes the run fail ("so a batch stuck in review, CI or the queue is noticed"). `stamp.yml` is the manual emergency path and refuses to run while a stamp PR is open.

**`ci-sweep.yml`.** Every 30 minutes looks for pull requests and queue groups with no `ci.yml` run (the failure being guarded against is GitHub dropping an event) and reports them.

**Release dependencies.** `release.yml`: `verify` (tag matches version, commit on `main`, release page exists) then `plan` then `test` legs, `tests-passed`, then in parallel the per-target binaries, web assets, registry wasm, editor contract, crates.io and npm publishes; `github-release` waits for the first four plus the notes; `canary` notifies the org; `release-complete` is the aggregator. `devcontainer-feature-publish.yml` follows a successful Release through `workflow_run`.

## 3. Measured cost and reliability

*Sources and limits are in Appendix C. Run-level figures are the full population of 16,276 runs. Job-level figures come from a sample of 1,050 runs (every failed `CI` run, plus random samples of successful, cancelled and re-run ones, and every run of the low-volume workflows), so job failure counts are biased towards failure and are used for shape, not rates. Duration is `run_started_at` to `updated_at`. Queue time is job `created_at` to `started_at`.*

### 3.1 Per workflow

| Workflow | Runs | Success | Failure | Cancelled | Skipped/other | Re-run (attempt > 1) | Median min | p90 min |
|---|---|---|---|---|---|---|---|---|
| CI | 5,716 | 3,722 | 310 | 1,682 | 2 | 50 | 18.5 | 31.7 |
| CodeQL | 4,022 | 3,501 | 3 | 4 | 514 | 5 | 3.3 | 13.9 |
| Deploy the docs site | 2,087 | 1,436 | 1 | 2 | 648 | 0 | 2.4 | 3.9 |
| Scorecard | 1,433 | 890 | 29 | 1 | 513 | 0 | 0.8 | 1.8 |
| macOS tsc corpus check | 1,210 | 784 | 15 | 411 | 0 | 0 | 3.7 | 7.1 |
| Stamp increments (the old per-merge stamp, retired about 25 Nov) | 1,020 | 970 | 0 | 50 | 0 | 0 | 2.1 | 3.4 |
| Claude PR Review | 523 | 522 | 1 | 0 | 0 | 0 | 1.8 | 2.7 |
| Dependabot Updates | 76 | 70 | 6 | 0 | 0 | 0 | 2.0 | 3.0 |
| CI sweep | 69 | 69 | 0 | 0 | 0 | 0 | 0.2 | 0.6 |
| Registry canary | 26 | 17 | 9 | 0 | 0 | 0 | 4.5 | 5.2 |
| CodeQL (emitted TypeScript) | 22 | 21 | 1 | 0 | 0 | 0 | 5.9 | 7.6 |
| fuzz | 21 | 17 | 4 | 0 | 0 | 0 | 12.5 | 14.2 |
| Stamp batch | 19 | 11 | 8 | 0 | 0 | 0 | 3.4 | 5.1 |
| Dev Container feature (publish) | 14 | 6 | 3 | 0 | 5 | 0 | 2.5 | 5.2 |
| Release | 11 | 7 | 3 | 0 | 1 in progress | 2 | 17.0 | 45.6 |

Only 0.9 % of `CI` runs were re-run (50): people mostly push again rather than re-run. Queue time (run level) is under a second at the median for every workflow.

### 3.2 `CI` by event

| Event | Conclusion | Runs | Median min | p90 min | Wall-clock hours |
|---|---|---|---|---|---|
| pull_request | success | 1,650 | 22.2 | 33.9 | 633 |
| pull_request | failure | 175 | 17.8 | 28.6 | 53 |
| pull_request | cancelled | 1,098 | 8.8 | 22.1 | 1,230 (includes a few runs left pending for days) |
| merge_group | success | 1,255 | 9.7 | 14.3 | 209 |
| merge_group | failure | 81 | 10.7 | 17.6 | 16 |
| push | success | 804 | 24.8 | 39.4 | 356 |
| push | failure | 46 | 25.9 | 35.0 | 21 |
| push | cancelled | 580 | 3.2 | 12.1 | 124 |
| schedule | success / failure | 13 / 8 | 25.8 / 28.2 | 44.7 / 30.4 | 9 |

The nightly failed 8 times in 21 runs (38 %).

Estimated `CI` runner-hours (stratified from the job sample, so approximate): pull request 2,577 (Linux 1,599, Windows 735, macOS 244), push 857, merge queue 261, nightly 14; **3,710 in all**. Cancelled pull request runs average about 36 runner-minutes each.

### 3.3 `CI` jobs that matter (median and p90 minutes, from the sample)

| Job | PR | Queue | Push |
|---|---|---|---|
| Test suite (ubuntu), unit + integration | 7.6 / 11.3 | 8.3 / 10.8 | 7.5 / 9.3 |
| System tests (Linux), workerd | 11.1 / 17.7 | not run | 11.1 / 17.8 |
| Test suite (windows) | 16.7 / 24.1 (max 56) | not run | 16.6 / 26.3 |
| Test suite (macOS) | 11.5 / 14.9 | not run | 13.5 / 20.3 (14 of 112 cancelled) |
| Browser artefacts (package) | 7.2 / 8.5 | 6.8 / 9.2 | 6.7 / 8.0 |
| Node floor | 4.4 / 6.5 | not run | 4.0 / 5.8 |
| Lints, clippy, API docs, wasm, registry wasm | 0.8 to 1.1 each | the same | the same |

The fast gates take about 1.5 minutes; the first three legs above (Windows, system, Linux) set the critical path. A test job's wall time is mostly its build; the Linux unit and integration tier is one nextest pool of about 5,400 tests running for about 3 minutes.

### 3.4 Queue time for runners

| OS | Jobs | Median s | p90 s | p99 s | Over 10 min |
|---|---|---|---|---|---|
| Linux | 20,207 | 2 | 63 | 337 | 9 |
| Windows | 1,372 | 0 | 23 | 150 | 0 |
| macOS | 660 | 2 | 32 | 361 | 5 |

This is far better than the p95 of about 8 minutes recorded in `ci.yml` for November. The stages (draft Linux-only, ready set after `ci-fast`, queue Linux-only) probably account for the change, but the record does not show it.

### 3.5 Failure shape (310 failed `CI` runs, all analysed from the job data)

| Failed runs by what failed | PR | Queue | Push | Nightly |
|---|---|---|---|---|
| Test jobs only, 1 job | 20 | 71 | 6 | 1 |
| Test jobs only, 2 to 4 jobs at once | 86 | 0 | 3 | 0 |
| A non-test job only (lints, docs site, wasm, installers) | 25 | 7 | 23 | 3 |
| Test and non-test jobs | 21 | 2 | 0 | 0 |
| Only the aggregator (draft stage by design, or no job data) | 22 | 0 | 14 | 4 |

Failing steps across all failed runs: Linux unit and integration tier 167, Windows OS tier 97, system tier 96, macOS OS tier 46, npm audit gate 19, `_redirects` check 15, binaryen install 9 + 5, clippy 8, growth probes 7, `cargo-deny` 6, API docs 6.

Reading: a pull request failing in three or four test jobs at once is a real defect caught where it should be caught. A queue run failing in exactly one Linux job, after the pull request passed everything, is an integration problem (§4.1).

### 3.6 Scheduled workflows

| Workflow | Cron | Runs in 22 days | Expected | Delay behind cron (median / max) |
|---|---|---|---|---|
| CI nightly | `0 7 * * *` | 21 | 22 | 9.0 h / 12.9 h |
| CodeQL | daily | 21 | 22 | 8.8 h / 12.8 h |
| CodeQL (emitted) | daily | 21 | 22 | 8.6 h / 13.1 h |
| Registry canary | daily | 21 | 22 | 9.3 h / 13.1 h |
| fuzz | daily | 21 | 22 | 8.5 h / 17.9 h (1 Dec: fired at 21:06) |
| Stamp batch (added about 25 Nov, so about 6 days) | every 3 h | 14 | about 50 | median gap 9.7 h, longest 16.1 h |
| CI sweep | every 30 min | 69 | about 1,056 | median gap 7.6 h, longest 14.7 h |
| Greenfield trends, Scorecard | weekly | 2, 3 | 3, 3 | 11 to 12 h |

### 3.7 Releases in the window

| Tag | Result | Time | Notes |
|---|---|---|---|
| v0.562.0, v0.603.9, v0.603.10, v0.606.0, v0.614.0, v0.639.1, v0.655.0 | success | 1 to 47 min | |
| v0.653.0 | failure | 1.5 min | `verify`: the release page was not in the Book |
| v0.661.1 | failure (attempt 2) | 15 min | `aarch64-apple-darwin` build cancelled twice |
| v0.884.5, attempt 1 | failure | 51 s | `verify`: release page missing; tag redone |
| v0.884.5, attempt 2 | macOS leg timed out at 40 min; re-run at 20:44 | open | §4.3 |

## 4. Friction catalogue

Each entry gives how often it happens, what it costs, the root cause as far as the record shows, and how sure the evidence makes me.

### 4.1 Merge-queue ejections from stacked golden changes

| | |
|---|---|
| Frequency | 81 of 1,340 queue runs (6.0 %). By week: 3.2 %, 2.0 %, **9.6 %**, 3.6 % (weeks of 9, 16, 23, 30 Nov) |
| Shape | 71 of the 80 failed queue runs that have job data (81 failed in all) failed in exactly one Linux test job, after the pull request had passed everything |
| Cost | About 10 minutes per failed queue run, plus a re-queue and a re-run of every entry behind it; the author must notice and push |
| Root cause | In a log sample of 34 failed queue runs (35 failures: one run failed two kinds), 27 were `integration::e2e::positive_fixtures`, 7 a generated-table check (`greenfield_status`, `fn_length_ratchet`, `module_lines_ratchet`). **Corrected 2 December 2026:** the 27 split by date. 13 are before 24 November 21:12 UTC, when each fixture's golden still held full copies of the std modules and the test runtime, so one change to a shared source staled hundreds of goldens; #4235 removed that duplication that day (the `expected/` files are now one-line `<<bynk-shared: …>>` markers over a shared snapshot tree; this audit first counted those markers as 2,458 "redundant copies" without reading them). 14 are after it (25 and 27 November), and are a different class: a fixture's own output (`bynk-contracts.json` hashes in `4046_sql_column_types`, the `*.test.ts` files of `3959_*`, handler output of `3879_queue_typed_send`, `3937_bearer_claims`, `4181_*`, `4305_*`, `4619_*`) going stale against an emitter change that merged ahead of it. Git sees no conflict, so only the stacked tree fails. The ratchet checks have the same shape: shared generated state that two pull requests each move |
| Confidence | High for both mechanisms (logs read); the counts are from a sample of 34 of the 73 queue runs that failed in a test job. By day, queue failures were 15 %, 13 %, 0 % and 19 % on 24 to 27 November and 1 %, 6 % and 0 % on 29 November to 1 December, so the class after #4235 is not rare; its frequency has not been measured beyond this sample |
| Related | #4765 merged at a head other than the one intended, and disarming auto-merge does not dequeue a pull request; a push to a queued branch is rejected. These come from the coordinator's report and from this lane's own experience on #4765, #4767; not measured here |

### 4.2 Cancelled and superseded runs

| | |
|---|---|
| Frequency | 1,098 cancelled pull request runs (38 % of 2,925 pull request runs) and 580 cancelled `push` runs (41 % of push runs), plus 411 cancelled `macOS tsc` runs (34 %) and 50 cancelled stamp runs |
| Cost | About 650 runner-hours by estimate for cancelled pull request runs. For `push`, the concurrency group keeps one pending run, so when merges and stamps arrive faster than a run takes, most commits on `main` never get their own backstop run (`ci.yml` records this: every push from 14:48 to 15:40 UTC on 22 November) |
| Root cause | `cancel-in-progress` on pull requests plus one pending run per group on `main`. Both are deliberate |
| Confidence | High for counts; the cost is an estimate from a sample of 60 cancelled runs |

### 4.3 The release: re-testing, cold caches, tag-time failures

v0.884.5 (run 46728096982, 1 December):

| Time (UTC) | Event |
|---|---|
| 18:32 | Attempt 1 fails in 51 s: `verify` finds no release page. `release-page --apply` had not been run. #4805: it also does not write `reference-sidebar.json` or `published-routes.txt`. The tag was moved |
| 19:22 | The release-page change merges through the queue (Linux only) |
| 19:34 | The `push` run for that commit starts. Its macOS leg is cancelled after 15 min at 19:50 with no failing step; a re-run at 20:33 is cancelled after 15 min again. Cause not established; a person may have cancelled it |
| 19:36 | Release `plan` finds "no complete green ci.yml run" for the tagged SHA (the push run was still running), so **every leg runs**, again |
| 19:36 to 20:02 | Ubuntu and Windows legs pass in 25 and 28 min |
| 19:36 to 20:17 | macOS leg (`macos-15-intel`): "No cache found", compile 16 min 27 s, 7,656 tests started at 19:55:40, job cancelled at 40 min (20:16:58). Tests had run 21 min |
| 20:44 | macOS leg re-run (attempt 2), still running at the time of this audit |

Frequency in the window: 3 of the 11 release runs failed and needed a person. Two were the missing release page (v0.653.0, v0.884.5); one a cancelled arm64 macOS build (v0.661.1, the shortage that led to #4263).

Root causes visible in the record:

- **The release re-runs the suite.** The plan reuses `ci.yml` results only when a complete green run for the exact commit exists. The queue run covers Linux only and the `push` run covers the rest. For v0.884.5 two things in `release-test-plan.sh` each defeated the reuse (checked against the script and the API):
  1. **The queue-run fallback never matches.** `job_state` asks for `event=merge_group&branch=main`, but a queue run's `head_branch` is `gh-readonly-queue/main/pr-…`. For the tagged SHA the query with `branch=main` returns 0 runs; without it, 1 (the queue run, green). The documented fallback from the push run to the queue run is therefore dead code. A test that stubs `gh` and ignores `branch` would not see it.
  2. **A job still running counts as failed.** A push-run job with a null conclusion is reported as `ran`, and `ran` stops the search before the queue run is consulted. The tag was cut 1 min after the push run started.
  Both are filed as #4807. Either alone sends the plan to "every leg runs"; together they make that the usual result for a tag cut soon after a merge. The saving is real when the plan works (seven releases ran in 1 to 47 min) and absent when it does not.
- **The macOS release leg is cold.** `release.yml` runs it on `macos-15-intel` with a default-key `rust-cache` on a tag ref, while `ci.yml` saves its macOS caches from `macos-latest` on `main`. A cache is restorable only from its own ref and `main`; whether the runner architecture is in the key I have not established, but the log shows a miss. The 40-minute timeout is a function of that miss: compile 16.5 min plus a 21-minute test phase did not fit.
- **The release page is a manual step before tagging**, enforced by `verify` only after the tag exists, so the failure costs a tag.

Confidence: high for the v0.884.5 timeline and for both plan-script causes (script read, API queried); medium for the cache-key explanation.

### 4.4 Flakes fixed one at a time

| Issue | Class |
|---|---|
| #4769, #4770, #4795 | Windows bless race in a shared snapshot read |
| #4754, #4780 | SIGINT/stop-state flake in a deploy-messages test |
| #4794 | Two workerd smokes passing the same scratch name, so a directory collision |
| #4796 | Wranglers booting at once on one machine (boot saturation), cap added |
| #4797 | Five more helpers with the same collision pattern |
| #4578 | Still open: `stream_request_body`, port 28911 |

Frequency: five flake classes found in about three weeks (#4797 repeats #4794's pattern), with #4578 still open. Cost: each needed an investigation, a pull request and review. The pipeline's own view is thin: nextest retries once (`retries.count = 1`), so a test that fails then passes is `FLAKY` in the log and the run is green. The JUnit artefact is uploaded but I did not read it. **The count of retried tests in green runs is the missing number**, and the cheapest way to size the flake problem.

In the failing-test sample, workerd and system-tier tests were the named failure in 8 of 78 failed runs, and `bynk-fmt::comment_slots` shards, `accepted_contracts_behaviour`, `cross_context_caller` and `events_*` bundle tests recurred on pull requests; most were multi-job failures (real defects). One `ETARGET` (the Wrangler 4.170.0 registry inconsistency) was the only infrastructure error found in 78 failed test jobs.

### 4.5 Gates that fail on outside state

| Gate | Failed runs | Why it is outside the pull request |
|---|---|---|
| Audit every npm tree | 19 | An advisory published since the last run |
| Check `_redirects` against the build | 15 | Docs content, owned by whoever touched the docs |
| Install binaryen | 9 + 5 | apt mirror or network; the pinned authenticated install fixed the class on 11 November but the failures are in the window |
| `cargo-deny`, `cargo audit` | 6 + 4 | Advisory or licence data moving |
| Growth probes | 7 | A real repository rule |

Frequency is modest per gate, but each blocks an unrelated pull request until someone fixes it on `main`.

### 4.6 Stale stamp pull request

| | |
|---|---|
| Frequency | Of 12 stamp pull requests since 24 Nov, 3 were closed unmerged (#4415, #4577, #4642); each time a manual `stamp.yml` or batch dispatch followed |
| Cost | #4642 stayed open 3 days 4 hours (27 Nov 12:32 to 30 Nov 16:36). The batch guard failed **eight consecutive scheduled runs**, and nothing was stamped for about 76 hours. Pending files piled up on `main` |
| Root cause | One open stamp pull request blocks the next by design (to avoid handing out the same versions twice), and nothing closes or repairs a stuck one. The failure alert is the red `Stamp batch` run, which nobody was positioned to act on until a person looked |
| Confidence | High |

### 4.7 Scheduled runs are late or missing

| | |
|---|---|
| Frequency | The `*/30` sweep runs at about 7 % of the expected rate and the 3-hourly stamp batch at about 28 %; daily crons run daily but 7 to 18 hours late (§3.6). "Nothing has run since 06:37 UTC on 1 December" holds for the sweep and the stamp batch; `fuzz` did run at 21:06 UTC, 17.9 hours after its 03:14 cron |
| Why (what the record rules out) | The workflows are `active` (`ci-sweep.yml` last updated 9 November). The repository is active (`pushed_at` today), so GitHub's 60-day inactivity rule does not apply. Only two commits touch `cron:` text in the window (#4330, which added the stamp batch, and #4224); no existing expression was changed. Delays are uniform across unrelated workflows (all daily crons 7 to 18 h late; `fuzz`'s run on 1 December is the extreme), which points at the scheduler, not at any one workflow |
| Probable cause | GitHub's scheduled-event delays and drops under load, which are worst for frequent crons. I could not confirm this from the REST API and have no access to the status history or the organisation's Actions settings |
| Consequences | The nightly (the only full three-OS `ci` profile run apart from release tags) arrives about nine hours late and failed 8 of 21 times. `ci-sweep`, the safety net for dropped pull request events, is itself schedule-driven, so it is least reliable when GitHub is loaded. The stamp batch cadence (every 3 h) is really 9 to 16 h. `ci.yml` and `stamp-batch.yml` are written as if cron fired on time |
| Confidence | High for the numbers, medium for the cause |

### 4.8 The Wrangler pin and other version pins

| | |
|---|---|
| Frequency | One incident (`npm error code ETARGET` for `wrangler@4.170.0`, 1 December) |
| Cost | The fix needed two pull requests (#4798, #4802), touched about 25 files, and added a guard (`the_wrangler_pin_is_one_exact_version_everywhere`) that holds the version in 14 files: `package.json`, `pins.rs`, four workflow lines, the doctor and preflight goldens, `editor-contract.json`, two docs pages, the Dev Container script and its version. A bump is Dependabot plus one manual `BYNK_BLESS=1` command, and every Dependabot bump is red until someone runs it |
| Root cause | The version is a fact the product, the harness, CI and the installers all need, and each file is a literal copy |
| Outside the guard | `registry-canary.yml` (floats on purpose), the docs deploy's own pinned `wrangler@4.112.0`, other tool pins held by `install-tool.sh`, `install-binaryen.sh` and `devcontainer-feature-prefetch.sh` |

### 4.9 Cold caches and slow OS legs

Windows is the slowest job in the pipeline (median 16.7 min, p90 24 to 26, max 56) against Linux at 7.6. macOS runs 11.5 to 13.5 min. `ci.yml` records the cache problem for the queue (writes of 2 to 3 GB per run once evicted `main`'s caches, so a queue Windows leg cold-compiled for about 5.5 minutes) and fixed it by not saving there. The release macOS leg is the same problem on another ref (§4.3). The Actions cache has a 10 GB cap that large `target/` trees fill quickly.

### 4.10 The same commit is checked many times

For one merge to `main`, in this window: the pull request run (and every superseded push to the branch), the queue run, the `push` run, `CodeQL` on push and on the pull request, `Scorecard` on push, `macOS tsc` on push (three OS-specific runs of overlapping tests: `macos-tsc.yml`, the `ci.yml` macOS leg, and the release macOS leg), the docs deploy twice (`workflow_run` and `push`), and a stamp pull request that restarts the cycle. `CodeQL` alone is 25 % of all runs and `Scorecard` 9 %, at 3.3 and 0.8 median minutes. None of the three is required, and none blocks a merge.

### 4.11 One nextest pool of about 7,600 tests

The suite is 7,656 tests in 182 binaries, one process per test, run as two tiers on Linux (unit and integration about 5,400; system with workerd required) and as `ci-os` (the whole suite minus corpus-wide tsc and Node passes) on Windows and macOS. A tier split and a profile per tier exist (`tier-probe` checks that every test falls in one tier). Observed consequences: a failure in the unit tier is reported next to the system tier's, the system tier is a sibling process that polls the API to stop early (`run-unless-sibling-fails.sh`), and the retry policy and timeouts are the same for tests that take 1 s and for workerd boots that take 180 s.

## 5. Observations that cut across the catalogue

1. **Most queue failures are integration state, which no earlier stage can see.** 34 of the 35 sampled queue failures were golden or ratchet state (one was another test), whether the shared sources of the days before #4235 or a fixture's own output after it, so moving jobs between stages will not make the queue cheaper; the number of entries stacked together decides the cost.
2. **Much of the machinery exists to compensate for a platform property.** The sweep exists because events are dropped, `run-unless-sibling-fails.sh` because one job cannot be cancelled, the authenticated downloaders because anonymous downloads 504, the Playwright cache because a mirror was slow. Each is sensible and each adds a moving part with its own tests.
3. **State that must agree is held by guards, not derived.** Pins (Wrangler, binaryen, wasm-bindgen, nextest), the release page, the stamp, the generated goldens and tables. Each guard turns drift into a red run on someone else's pull request.
4. **There is no measure of flakiness or of time-to-merge in the pipeline.** I could not get either from the API cheaply. `ci.yml` quotes "median 36 min to land" for 7 to 9 November, so someone measured it once.
5. **Alerting rests on red runs and tracking issues.** Nightly, canary and stamp failures each report differently (an issue, a comment, a red run). None pages anyone, and a silent schedule (§4.7) produces no signal at all.
6. **Required checks are one aggregator, `CI green`.** That keeps the ruleset stable while jobs move, at the price that its failure explains little: about 22 red PR runs were the draft stage failing by design or had no job data.

## 6. Questions a redesign must answer, and ranked options

Decisions are the maintainer's. Options are ordered by how much evidence above supports them, not by effort.

### 6.1 Questions

1. **Build once, promote, or re-test at release?** Today the release re-tests when it cannot prove a green run on the exact commit. Which artefacts should be built before merge and carried to the release?
2. **Should a release be resumable?** A failed leg means a new run (v0.661.1, v0.884.5). What must be idempotent for a leg to be re-run alone (crates.io and npm publishes, the GitHub Release, the tag)?
3. **Who owns each gate, and which are required?** Only `CI green` is. CodeQL, Scorecard, `macOS tsc`, canary, fuzz and the Dev Container tests are not. Which should block, and who acts when each goes red?
4. **Do macOS and Windows need the full suite on every pull request?** Windows has caught real defects (the `ci.yml` history); the macOS evidence in this window is 46 failing runs, but I did not separate real from environmental.
5. **Should the queue stack fewer entries, or should shared generated files stop being shared?** What can be regenerated at merge time instead of compared (goldens, ratchets, ledgers)?
6. **What happens when a schedule goes silent?** Can any safety net depend on cron at all, and what replaces the nightly's full three-OS run?
7. **How are shared facts (versions, the release page, generated tables) kept in step without a copy in each file?**
8. **What is measured continuously?** Time to merge, queue ejections, retried tests, per-gate failure cause.
9. **What is the policy for non-required scans (CodeQL, Scorecard, macOS tsc): per commit, per day or per week?**

### 6.2 Options, ranked

| # | Option | Addresses | Evidence | Trade-off |
|---|---|---|---|---|
| 1 | Make the golden conflict class mergeable: regenerate fixture goldens and ratchets in the queue (or a bot commit) instead of failing, or move them out of per-PR comparison | §4.1 (the remaining cause of queue failure; the duplicated-sources part was fixed by #4235) | 14 of 27 sampled `positive_fixtures` queue failures are after #4235 | Needs a rule for who may regenerate and a way to see the change; hides real golden regressions if done carelessly |
| 2 | First, fix `release-test-plan.sh` (#4807: drop `branch=main` for the queue lookup; treat an unfinished job as "wait", not "failed"). Then let the release use the queue's or the push run's artefacts and results by commit, and wait for a pending push run instead of re-testing | §4.3, §3.7 | Plan fell back to "every leg" on v0.884.5; legs are 25 to 40 min | Needs an artefact store or a trusted result record; couples release latency to the push run |
| 3 | Move the release page into the tag path (a pre-tag check, or generate it in `verify`) and make the release resumable per leg | §4.3 | 2 of 3 failed releases; #4805 | Generated files committed after the tag need a plan for the tagged commit |
| 4 | Stop depending on `schedule` for correctness: trigger the sweep, the nightly and the stamp on merge or on a self-owned timer, and add an out-of-band alert that fires when no run arrives | §4.7, §4.6 | 69 of about 1,056 sweep runs; 9-hour daily lag | A self-owned timer is another service; merge-triggered stamping returns the per-merge rebuild cost the batch removed |
| 5 | Cap the stack depth of the merge queue or batch by changed area | §4.1, §4.2 | Failure rate rose to 9.6 % in the busiest week | Lengthens time to merge when the queue is busy |
| 6 | Give stuck stamp pull requests an owner and a repair path (close and restamp automatically after the stale threshold) | §4.6 | 3 of 12 stamp pull requests; 76 h stall | Automation that closes a pull request needs a safe-failure story |
| 7 | Derive pins from one file and generate the rest (workflow lines, hint strings, goldens), or make the product read its pin from the manifest | §4.8 | 14 files guarded by a test | Build-time reads of a file outside the crate, or generated sources checked in |
| 8 | Count `FLAKY` retries and surface them (a summary line or a trend) before choosing a flake policy | §4.4 | Retry hides the data; five classes found by hand | Needs JUnit parsing; the number may be uncomfortable |
| 9 | Review non-required workflows for cadence and overlap (three macOS runs of overlapping tests, two docs deploys per merge, per-commit CodeQL) | §4.10 | 25 % and 9 % of all runs | Lower coverage latency; saves runner pool more than time |
| 10 | Warm the macOS (and Windows) caches for the release ref, or build them on the release's own runner image in `ci.yml` | §4.9, §4.3 | Cold 16.5-minute compile | Cache budget (10 GB cap) and a second macOS leg |

## Appendix A. Other raw numbers

**Queue and attempts.** `CI` runs with `run_attempt > 1`: 50 of 5,716; `Release`: 2 of 11. Draft-stage `CI green` failures are by design.

**Failing test jobs in the log sample (78 runs with output, 69 jobs with a named final failing test).** By event, grouped:

| Event | Ratchet or generated table | `positive_fixtures` | Workerd or system | Other unit or integration |
|---|---|---|---|---|
| merge_group (34 runs; one run failed two kinds) | 7 | 27 | 0 | 1 |
| pull_request (35 runs) | 15 | 6 | 6 | 9 |
| push (9 runs) | 1 | 0 | 2 | 0 |

Infrastructure errors in those logs (ETARGET, ECONNRESET, ETIMEDOUT, DNS, HTTP 5xx, runner shutdown, no space, step timeout): one `ETARGET`, no others.

**Week by week (`CI` runs).**

| Week (Mon) | PR runs | PR failed | PR cancelled | Queue runs | Queue failed | Queue fail % | Push runs | Push cancelled |
|---|---|---|---|---|---|---|---|---|
| 9 Nov | 870 | 62 | 339 | 402 | 13 | 3.2 | 483 | 213 |
| 16 Nov | 453 | 23 | 171 | 247 | 5 | 2.0 | 349 | 104 |
| 23 Nov | 1,469 | 81 | 533 | 635 | 61 | 9.6 | 546 | 257 |
| 30 Nov | 133 | 9 | 55 | 56 | 2 | 3.6 | 52 | 6 |

**Stamp pull requests since 24 Nov (created, closed, merged).** #4347, #4366, #4429, #4461, #4513, #4586, #4764, #4783, #4803 merged in 33 to 98 minutes; #4415 and #4577 closed unmerged after 2.4 and 1.4 h; #4642 closed unmerged after 76 h.

## Appendix B. Not examined

- Branch-protection and ruleset settings, repository variables (`MACOS_ON_PRS`, `SELF_HOSTED_LINUX`) and organisation Actions limits: the API path is blocked in this environment.
- Billing and cache usage (the cache API is not read here).
- Time from pull request open to merge, review latency and human time. The Actions record does not hold them.
- JUnit artefacts and `FLAKY` counts in green runs.
- The three-OS `ci` profile outside the nightly and the release.

## Appendix C. Method

- **Window.** Runs created 10 November to 1 December 2026 (UTC), 22.9 days. Fetched through `gh api repos/bynk-lang/bynk/actions/runs?created=<from>..<to>` in daily windows, split to 4-hour windows where a day exceeded the API's 1,000-result cap. 16,276 runs.
- **Jobs.** `actions/runs/{id}/jobs?filter=all` for 1,050 runs: every failed `CI` run (310), every re-run `CI` run, random samples of 150 successful pull request runs, 150 queue, 100 push, 60 cancelled pull request and 40 cancelled push runs, every run of Release, Stamp batch, Registry canary, fuzz, CodeQL (emitted) and Dev Container publish, and samples of `macOS tsc` and others. Runner-hour totals weight each stratum (event and conclusion) by its population; they are estimates. Job failure rates from the sample are biased towards failure and are not quoted as rates.
- **Logs.** `actions/jobs/{id}/logs` for the failing test jobs of 79 failed `CI` runs (35 pull request, 35 queue, 9 push; 78 produced a matching line), after stripping colour codes, matching nextest's final-try failure lines and a list of infrastructure error strings.
- **Durations.** `run_started_at` to `updated_at` for runs; `started_at` to `completed_at` for jobs. Queue time is `created_at` to `started_at`. The scheduled-run delay is against the cron expression's time on the creation day.
- **Limits.** Runs with an `in_progress` conclusion are counted as other. Cancelled runs left pending for days inflate cancelled-run wall-clock hours, so those are not used for cost. The REST rate limit was not a constraint (about 2,000 requests of 15,000).
- **Caveat on causes.** A cause marked "high" was read in a log or a record; "medium" is an inference from several records; the scheduler explanation is a hypothesis I could not test from here.
