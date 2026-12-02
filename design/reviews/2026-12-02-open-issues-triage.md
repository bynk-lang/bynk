# Open-issues triage, 2 December 2026

A read-only triage of the 47 open issues in `bynk-lang/bynk` other than the pre-1.0 tracking issue #4093 (48 open in all). Nothing was changed on GitHub: no comments, closes, edits or labels. This document proposes; the maintainer decides, and the coordinator then acts.

**Method.** Each issue and its comments were read, then checked against current `main` (code, `design/tracks`, `design/decisions`, merged PRs that reference it). Five reviewers each took a disjoint set. Every classification below cites evidence that was looked up, and its confidence. Where a claim could not be verified (GitHub search is noisy for small issue numbers, and `bynk-lang/registry` was not readable from this session) it is marked medium or low. Sizes are S (hours), M (a day or two), L (a slice or more). "v1" is whether the issue blocks 1.0, judged against #4093 and `design/bynk-1.0-definition.md`.

## Summary

| Class | Count | Issues |
|---|---|---|
| CLOSE-DONE | 0 | none |
| CLOSE-SUPERSEDED | 0 | none (#4805 may become one, see below) |
| CLOSE-OBSOLETE | 1 | #3854 |
| UPDATE | 13 | #555, #843, #2308, #2413, #2534, #3055, #3185, #3544, #3545, #3676, #3752, #4578, #4696 |
| NEEDS-DECISION | 5 | #918, #3563, #3789, #3882, #4805 |
| KEEP | 28 | the rest; #3898 and #4301 are KEEP with a body note to add |

The backlog is healthier than 48 suggests. Almost nothing is closable, because most open issues are deliberate records: deferred ideas with triggers, parked tracks, platform-gap stubs, and maintainer-only verification. The real work is (a) fifteen stale bodies, (b) five decisions, (c) a handful of live CI failures, and (d) the few v1-relevant items that remain: #3898 slice 8, #3752's close-out, #3055's external deployments, and the #918 ruling.

## Table

Class codes: **C-OB** close-obsolete, **UPD** update, **DEC** needs-decision, **KEEP**. Confidence in brackets.

| # | Title | Class | v1? | Size | One-line finding |
|---|---|---|---|---|---|
| 555 | Observability: production spans via the capability-seam proxy | UPD (med) | no | L | Cross-context correlation is answered by #3895 (ADRs 1000, 1024, 1166); production spans, sink, cost and redaction remain |
| 843 | Track: Packaging & distribution | UPD (high) | no | L | Prose status stale ("Slice 1 Next", "4b settling"); slices 6 and 7 remain gated |
| 910 | messages: ICU MessageFormat exclusions | KEEP (high) | no | S–M each | All five constructs still rejected in `bynk-check/src/icu.rs`; build on demand |
| 918 | Track: envelope refinement | DEC (med) | unclear | L | No track doc, ADR or code; slice 2 is a breaking removal; other tracks lean on it |
| 1524 | [Deferred] A lossless CST (rowan) | KEEP (med) | no | L | Trigger not fired |
| 1526 | [Deferred] Emit-side UnitSignature (R7.8) | KEEP (med) | no | L | Trigger not fired |
| 2308 | Track: the first-party registry | UPD (high) | unclear | M | Built and extracted; only R6.2 (#2413) remains; intro text stale |
| 2413 | First-party registry R6: go-live | UPD (high) | unclear | M + maintainer | Item 3 done (#4522); client `bynk`-id check and R6.2 not done; `FIRST_PARTY` is `None` |
| 2534 | Capability paths across units | UPD (high) | no | M | Gap 2 shipped server-side (#2577); gap 1 (cross-unit chains) open |
| 3055 | 1.0 validation bar: two external deployments | UPD (high) | yes (the gate) | L, external | #551 closed 26 Nov, so the added precondition is met |
| 3060 | [Deferred] C4b: move corpus tests into crates | KEEP (med) | no | L | Neither trigger evidenced |
| 3145 | `--mutate`: narrow runs by baseline coverage | KEEP (med) | no | L | Not built; build only if node phase exceeds ~25% of a mutant |
| 3156 | `--mutate`: cheaper type-check per mutant | KEEP (med) | no | M | Not built; no `proposal` label |
| 3182 | [Deferred] Time zones and calendar fields | KEEP (med) | no | L | Trigger not fired |
| 3185 | [Deferred, post-1.0] Sagas and compensation | UPD (high) | no | L | "Everything has shipped except sagas" is wrong: agent alarms (#3934) are also unbuilt |
| 3514 | Browser Run binding | KEEP (high) | no | L | Research stub; nothing built |
| 3516 | Video: Stream and Media Transformations | KEEP (high) | no | L | Nothing built |
| 3517 | Tail Workers | KEEP (high) | no | L | Nothing built; related #555 |
| 3518 | TCP sockets | KEEP (high) | no | L | Only the internal Postgres driver uses sockets |
| 3519 | HTMLRewriter | KEEP (med) | no | M–L | Nothing built; cross-link typed-html (#3989) at pickup |
| 3520 | The Cache API | KEEP (high) | no | M | Demand-gated |
| 3521 | EventSource client, Flagship | KEEP (med) | no | S–M each | Two unrelated items; split at pickup |
| 3544 | [Deferred] Containers C4 and C5 | UPD (med) | no | M | C4 trigger depends on #2791, closed not_planned before this was filed |
| 3545 | Track: event replay, dedupe, ordering | UPD (high) | no | M | Part 2 shipped always-on (ADR 1111); part 3 ruled best-effort (ADR 1110); part 1 is #918 slice 4 |
| 3563 | Test seeding for D1 | DEC (med) | no | M | Typed API vs seed files; unresolved |
| 3676 | Track: back-half paydown | UPD (high) | unclear (rec. no) | L | Phases 0 to 2 done; Phase 3 (test rebalancing) open; keep open |
| 3752 | Track: serving and forwarding arbitrary paths | UPD (high) | yes (L19) | M | Slices 1 to 3 and most of 4 merged; checklist wholly stale; sandbox scripts and blog port remain |
| 3789 | Gradual deployments | DEC (med) | no | L | Text stale (`revert` now refuses mid-split; #3562 landed); decisions A to C unruled |
| 3806 | Length refinements on List and Map | KEEP (high) | unclear | L | Predicates still `String`-only; v1 status needs a ruling |
| 3822 | Track: WebAuthn | KEEP (high) | no | L | No track doc; nothing built |
| 3853 | `bynk explain`: 18 codes need gate modes | KEEP (high) | no | M | All 18 still in `design/explain-exceptions.txt`; freeze lifted 23 Nov |
| 3854 | Nightly: re-run `abandoned` jobs | C-OB (med) | no | – | No `abandoned` job since 17 to 20 Nov; the issue's own rule says close |
| 3855 | Docs nits from #3837 and #3836 | KEEP (high) | no | S | All three nits still present |
| 3882 | Queue: `on batch` handler | DEC (med) | no | M–L | Dependencies closed; verdict shape (Decision B) open |
| 3898 | Track: Durable event delivery | KEEP (high) | yes | S–M left | Slices 0 to 7 merged; only slice 8 remains; body checklist wholly unticked |
| 3934 | Track: Agent alarms | KEEP (high) | no | L | Settling draft #3990 still open; nothing built |
| 4102 | Track: tool calling | KEEP (high) | no | L | No track doc; dependencies all done |
| 4194 | Named arguments and parameter defaults | KEEP (high) | no | L | Accepted, after the programme, "not a 1.0 blocker" |
| 4265 | Registry canary | KEEP (high) | no | S | Still failing on the 2 Dec scheduled run; registry-side migration |
| 4293 | Insertion-order index for store collections | KEEP (high) | no | L | Accepted, deferred post-1.0 |
| 4301 | Storage queries: a Query in a let reads whole | KEEP (high) | no | M | Deferred past 1.0 by ruling in #4093; the issue body does not say so |
| 4427 | Verify email routes in a non-default environment | KEEP (high) | no | S | Needs a maintainer sandbox domain; ADR 1025 not yet confirmed |
| 4576 | Re-measure Hyperdrive behaviour on postgres 4.1.1 | KEEP (high) | no | S | Needs a Postgres origin reachable from Cloudflare |
| 4578 | Flaky workerd system tests | UPD (med) | no | S–M | Mostly fixed (#4794 to #4797); three items remain; table stale |
| 4696 | deploy: shorten the agent-move window | UPD (med) | no | M | "17 s" stale (#4711, #4733; docs say 10 to 15 s); (b) and (c) wait on a Scratch measurement |
| 4805 | xtask release-page: sidebar and route | DEC (med) | no | S | Still true; the CI/CD audit (#4808) covers the same gap |
| 4815 | Nightly CI failed | KEEP (high) | no | S | Windows `shared_snapshots` bless race (os errors 2 and 5) is unfixed on main |

## Close

### #3854: CLOSE-OBSOLETE (medium confidence)

The issue says "check first whether drops still happen. If they have stopped, close this." The scheduled nightly failed on four nights (17 to 20 Nov), then passed 21 to 23 Nov, failed 24 Nov, 28 Nov and 2 Dec. The failing jobs of the last three failures were a Windows test failure (2 Dec), a macOS test failure (28 Nov) and a macOS installer-smoke `cancelled` job (24 Nov); none was `abandoned`. Caveat: only those three runs were inspected, and the 24 Nov cancel is not clearly a GitHub drop. The gate itself (`ci.yml`, `xtask/tests/ci_gate_results.rs`) is unchanged and still correct.

Proposed close comment: "The nightly has not reported an `abandoned` job since the four nights of 17 to 20 November (recent failures are real test failures or a cancel), so an automatic re-run isn't needed; reopen if drops return."

### #4805: fold into the CI/CD redesign (decision, below)

If the maintainer agrees, close as CLOSE-SUPERSEDED once the L11 redesign issue exists, carrying over its three done-when items (regenerate `reference-sidebar.json`, add the route to `published-routes.txt`, a scratch-tree test).

## Updates

The replacement text or corrections for each UPDATE issue. These are body edits, not new comments.

- **#555.** In Problem, replace "no correlation between the Workers' logs" with: "A request's trace id now crosses contexts and event fan-out and appears on `Logger.log` and runtime fault lines (#3895; ADRs 1000, 1024, 1166). What is missing is per-capability-call and per-handler spans with timings in production builds." Mark question 3 settled by ADRs 1000 and 1024. Note that dev-only per-step recording exists (ADR 0860, opt-in, `bynk dev --trace-events`) and a production emit would reuse its call-site wrapping, not the deps proxy. Keep questions 1, 2 and 4 open. Add "post-1.0 unless the maintainer says otherwise".
- **#843.** Remove "*Next.*" from Slice 1 and mark slices 1, 2, 3, 4a, 4c and 5 shipped in the prose list. State that 4b is #2308 with R6 (#2413) outstanding. Drop "still open" for #606 and note #911 is closed. Keep the issue open as the spine until slices 6 and 7 are decided; recommend a one-line ruling that both are post-1.0.
- **#2308.** Replace the intro ("Slicing is next…") with: "Built and extracted to `bynk-lang/registry`; only R6.2 (#2413) remains. R6.1 merged as `bynk-lang/registry#2`." Rewrite "lives in this repo until it goes live" to say it moved before go-live (ADR 0612). Keep open until #2413 closes, then close the track and retire the track doc.
- **#2413.** Mark L7 (#2417), R7 and R6.1 done; mark item 3 of the 25 Oct scope comment done (#4522, split out as #4512). State that R6.2 remains: `FIRST_PARTY` (`bynk-project/src/lock.rs:28`), the Decision E `test-first-party` seam, scope items 1 and 2 (client refuses id `bynk` from any registry other than the pinned one; expects `"id": "bynk"`), the publish guide, the "isn't live yet" sites (`bynk/src/registry/mod.rs:122`), docs and the pin bump. It is gated on the maintainer's key ceremony, Cloudflare zone and first production deploy. The `services/registry/` file references now live in `bynk-lang/registry`.
- **#2534.** Strike gap 2 as done (#2577, server side: `AllPaths::by_path` in `bynk-lsp/src/capability_path.rs`; client grouping in `vscode-bynk` unverified). Retitle to "Capability paths: follow chains across units". Gap 1 remains.
- **#3055.** Add to "Where it stands": "#551 (N:M grouping) closed 2026-11-26, so the maintainer's added precondition is met." Otherwise valid.
- **#3185.** Replace "everything has shipped except sagas" with "everything has shipped except sagas and agent alarms (#3934)". Replace the "typed agent-fault channel that is itself still deferred" clause with: agent calls now share `CallOutcome` (#3933) and `AgentBusy` maps to 503 (#3932). Change the substrate bullet to "a Durable Object with alarms (#3934)".
- **#3544.** Replace the C4 trigger "once #2791 has a second consumer" with "once a typed capability-read mechanism exists (#2791 was closed not_planned) or a real project needs typed JSON calls". Keep C5 and its trigger.
- **#3545.** Replace the body with: "Part 1: open, tracked as #918 slice 4. Part 2: done, always on rather than opt-in (ADR 1111). Part 3: decided as best effort (ADR 1110); opt-in ordering via an envelope `sequence` stays possible. Part 4: not built, needs an event-log store (candidate K2); build only on demand." Keep the track open for parts 1, 3 and 4, or close it once part 1 moves to #918 and parts 3 and 4 become one demand-gated issue.
- **#3676.** Add: "Phases 0 to 2 complete (Phase 2 on 24 Nov 2026). Phase 3, test rebalancing (3.1 to 3.4 and 2.6c), is open and is the only remaining work." Link per-slice issues when drafted. Do not close.
- **#3752.** Update the checklist to: [x] track doc (#4532), [x] rest segments (#4559), [x] header enumeration (#4544; repeated headers folded in via `entries()`), [x] pass-through route and response (#4588, #4607, #4636), [~] forwarding with safety defaults (#4660, #4667, #4677, #4678; sandbox scripts S1 to S7 outstanding), [ ] blog port and guide (maintainer). Medium confidence on the slice 4 wording: not every slice 4 item was confirmed from PR titles.
- **#3898.** Tick slices 0 to 7 with their PRs: slice 0 #4608 (settling #4529, #4537, #4539); 1 #4571 (closes #4526); 2 #4615; 3 #4628, #4658, #4674 (and #4684, #4685); 4 #4703, #4710; 5 #4727, #4734, #4755 (and #4758, #4750, #4753); 6 #4790; 7 #4793. Leave slice 8 unticked: "legacy route goes, plan refuses stranding a pre-cut-over publisher (D8), book rewritten, L9 recorded".
- **#4301.** Add: "Deferred past 1.0 by maintainer ruling (see #4093): needs a runtime marker on every chained Query, with wide golden churn; results are already correct, only slower."
- **#4578.** Rewrite the table: `ai_stream`, `postgres/hyperdrive` and `cron_failed` are fixed or explained (#4794, #4796 with ADR 1192, #4797). Open: `stream_request_body` (`stream_request_body_workerd.rs`), the `workers_runtime_smoke` websocket port 28911 (use `wrangler::port_holders` to name the holder), and `dev_inspect_agents` (`bynk/tests/dev_inspect_agents.rs:483`, from an 11-28 comment, no cause yet). New "Done when": close when each of the three next fails with its diagnostic and gets a cause, or after a soak with no recurrence (the maintainer's "close as unreproduced" option).
- **#4696.** Retitle to "deploy: shorten the agent-move error window (about 12 s measured vs about 4 s for one push)". Mark candidate (a) done (#4711) and the docs figure done (#4733; `agent_move.rs:734` says 10 to 15 s). Candidates (b) and (c) are blocked on the Scratch measurement plan in the last comment; (c) is probably unworkable. Suggest labelling post-1.0.

## Decisions needed from the maintainer

1. **#918, envelope refinement: before or after 1.0?** Its slice 2 is a breaking removal of the claim-predicate catalogue (`hasClaim`, `claimEquals`). Other work leans on it: api-keys slice 6 (`design/tracks/api-keys.md`), #3890, #3899, #3888, #3937 and #3939 slice 6. There is no track doc, ADR or code. *Recommendation:* either settle the track and ship slice 2 before 1.0, or rule it additive and post-1.0 (keep `hasClaim` and `claimEquals` stable) and record that in the track. The GitHub-hooks receiver can run on the current surface meanwhile.
2. **#3789, gradual deployments: confirm Decisions A, B and C and the timing.** A: per Worker group, callee before caller. B: `bynk.deploy.lock` records `{stable, candidate, percentage}`. C: unknowns are refusals, as `bynk revert`. *Recommendation:* confirm all three Recommended options and schedule after #4093, like #4194, since a split only adds a deploy mode. Then update the text: `revert` lives in `bynk/src/deploy/revert.rs` and refuses mid-split; "Worker" becomes "Worker group" (#3562).
3. **#3882, `on batch`: which verdict shape (Decision B)?** Options: (1) whole-batch `QueueResult`, (2) positional `List[QueueResult]`, (3) handle-keyed `BatchResult { retry }`. Its dependencies (#3877, #3878, #3880) are now closed. *Recommendation:* (3), with (1) as the default when no element is named, keep "one consumer per queue: `on message` XOR `on batch`", and confirm post-1.0 (additive). Also decide whether event-subscriber services may use `on batch` (#3898 slices 3 and 7 made them queue consumers).
4. **#3563, D1 seeding style.** (a) a typed API in the test prelude beside `D1.peek`, or (b) a `tests/seed/<db>.sql` convention. *Recommendation:* (a), validated against the migration schema, reset per case; defer KV and R2 fixtures; label it `proposal`; post-1.0 unless a project is blocked.
5. **#4805, fold into the CI/CD redesign?** *Recommendation:* yes, unless a release is due before the redesign lands, in which case do the S fix first.

Smaller rulings that would settle labels:

- **Registry and 1.0.** `design/bynk-1.0-definition.md:162` calls the registry "1.0-optional", yet #4093 includes #2413. Say which. This decides whether #2308 and #2413 are v1-blocking.
- **#843 slices 6 and 7** (agent capability encapsulation; ABI freeze): rule both post-1.0.
- **#3806, length refinements on collections:** list as post-1.0 additive unless unbounded lists at the boundary are a 1.0 concern. It changes the wire contract, so it deserves a deliberate answer.
- **#3676 Phase 3:** v1 or not. *Recommendation:* no.

## Stale items in #4093 (not triaged)

- The status paragraph is dated 25 Nov, a week old. The "In progress" lanes still say L11 "#4523 next" and L12 "#4118 (revising…)", and the "in the merge queue" line reads as of 25 Nov.
- The Done count says 320; the list holds 323 numbers.
- About 75 lane checkboxes are unticked although the issue is in the Done list (for example #3793, #3883 to #3889, #3895, #3899 to #3905, #3917 to #3919, #3924 to #3926, #3936 to #3938, #3941 to #3943, #3945, #3958, #3966, #3971, #3973 to #3976, #3982, #3983, #3999, #4035, #4038, #4044 to #4046, #4048, #4049, #4097 to #4101, #4104, #4105, #4111, #4112, #4114 to #4118, #4123 to #4128, #4181, #4183, #4246, #4266, #4300, #4334, #4344, #4348, #4352). The full set is a diff of unchecked boxes against the Done list. All but #3906 and #4301 are in it.
- #3906 (L9, after #3900 and #3903, both done) is unticked and not in Done. #4301 is correctly unticked (deferred past 1.0) but still counts in L11's scope; mark it deferred.
- "Waiting on the maintainer: nothing" and "Awaiting acceptance: nothing" contradict open #4427 (needs a sandbox domain) and #4576 (needs an origin).
- #4696 and #4805 (filed after the programme's scope date) are in no lane and not in the Excluded list. #4265 (canary, still open and failing) is mentioned only in the L1 #4270 line.
- #4253 is ticked but absent from Done (moved to `vscode-bynk`, so fine).

## Plan

Batches in priority order. Each is sized for one lane.

**Batch 0: housekeeping, now (S, coordinator or one lane, one pass).**
- Close #3854 once the maintainer agrees.
- Apply the thirteen body updates above, add the #4301 note, and tick #3898's slices 0 to 7.
- Refresh #4093: tick the 75 boxes, update the status block, fix the count, list #4427, #4576, #4696, #4805 and #3906.
- This is the cheapest batch and removes most of the staleness. It changes only issue text.

**Batch 1: maintainer decisions (no code; unblocks lanes).** #918 first (it gates api-keys slice 6 and #3939 slice 6, and may be a pre-1.0 breaking change), then the registry-and-1.0 ruling, then #3789, #3882, #3563, #4805.

**Batch 2: v1-relevant remaining work.**
- #3898 slice 8: legacy `/_bynk/event/` route removal, the plan's D8 refusal for a stranded pre-cut-over publisher, the book rewrite, L9 cost record. It needs the cut-over (slice 4) to have shipped in an earlier minor release, so it follows the release in flight.
- #3752: close out slice 4 (sandbox scripts S1 to S7, recorded by the maintainer) and slice 5 (the blog port, the maintainer's).
- #3055: the external deployments (calendar-driven, not code).
- #2413 R6.2, if the registry ruling makes it v1: the client id check and `FIRST_PARTY`, then the maintainer's key ceremony and first production deploy.

**Batch 3: CI reliability (S each; one lane).**
- #4815: the Windows `a_bless_never_hides_a_snapshot_from_a_parallel_reader` failure. #4770's bounded `NotFound` retry does not cover os error 5 (access denied) or this concurrency. Treat `PermissionDenied` like `NotFound` in the bounded retry in `read_snapshot`, or fix the bless rewrite, and add the test name to the issue.
- #4578: give `stream_request_body`, the port 28911 smoke and `dev_inspect_agents` each a diagnostic and a cause, or close as unreproduced after a soak.
- #4265: nothing on the bynk side; it closes on the next green scheduled run once the registry migration lands on registry `main`.

**Batch 4: small docs and tooling (S to M; one lane, any time).** #3855 (three docs nits), #3853 (18 `bynk explain` codes; the freeze lifted 23 Nov; three independent PRs), #2534 gap 1 (cross-unit capability paths, M).

**Batch 5: post-1.0 language and tooling, in the maintainer's order of value.** #4194 (named arguments, accepted), #4293 (insertion-order index, accepted), #3806 (collection length refinements, once ruled), #3882 (`on batch`, once ruled), #3789 (gradual deployments, once ruled), #3563 (D1 seeding, once ruled), #4301 (lazy Query), #3934 (agent alarms; settle #3990 first), #4102 (tool calling), #3822 (WebAuthn), #3185 (sagas, after #3934), #3676 Phase 3 (test rebalancing).

**Batch 6: demand-gated; leave open, consider a `demand-gated` label.**
- Platform stubs #3514, #3516, #3517, #3518, #3519, #3520, #3521: nothing built, each waits for a user.
- Deferred records with triggers: #1524, #1526, #3060, #3145, #3156, #3182, #3544 (after rewording its trigger), #910, #555 (production spans), #3545 parts 3 and 4.

**Batch 7: maintainer-only or external.** #4427 (needs a sandbox domain with Email Routing), #4576 (needs a Postgres origin reachable from Cloudflare), #4696 candidates (b) and (c) (a Scratch measurement first), #2413's key ceremony and Cloudflare zone.

## Caveats

- GitHub's issue search is noisy for small numbers, so "no merged PR references #N" is medium confidence for #555, #910, #1524, #1526, #3145, #3156, #3182 and #3185.
- `bynk-lang/registry` could not be read from this session. #2413's R6.1 status rests on #2308's text.
- #3752's slice 4 and #3545's ADR 1111 acceptance were checked from ADR text and PR titles, not by reading each PR.
- #3854 was judged from the last three failing nightlies only.
- The vscode-bynk side of #2534 gap 2 was not checked.
