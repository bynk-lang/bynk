---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v0.909.12**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v0.915.0** | A `system` case seeds a participant's agent with `seed shop.carts.Cart("c1") raw "{…}"`, and a `seed` after the instance has served a call is refused with `bynk.test.seed_after_use` |
| **v0.914.0** | A test case seeds an agent instance's stored record with `seed Cart("a") raw "{…}"`, so a case can start from a record an earlier build wrote and prove a `migrate` step or the version-marker checks |
| **v0.913.1** | `bynk deploy --percentage N` now starts, adjusts and resumes a gradual deployment of every Worker (upload the candidate, record it, route it, confirm it against the account), and a run that stops part-way is `bynk.split.partial`; `--promote` is still planned only |
| **v0.913.0** | A `system` case seeds a participant's test D1 database with `D1.seed(<participant>.<Capability>)`, a write handle offering `run` and `batch` over literal SQL checked against the migrations (data only, never the schema), per case and refused under `--against` |
| **v0.912.0** | `List.range(start, end)` builds the integers from `start` up to but not including `end` as a `List[Int]`, for N fixtures, rows or polls; a range of more than a million elements is a runtime fault |
| **v0.911.6** | `bynk dev` refuses a context's HTTP port that something else already holds, instead of reporting a stranger's answer as its own Worker being ready, and `bynk test --against dev` picks its ports below the OS's ephemeral range |
| **v0.911.5** | `--mutate-timeout` is decisive: a run not seen to finish by its limit is a timeout, so `0` times every mutant out on every platform |
| **v0.911.4** | `bynk deploy --percentage` and `--promote` check every pair of versions that can meet across a service binding, and `--promote --dry-run` plans promoting an open gradual deployment (`bynk.split.none` when there is none); a real run is still refused with `bynk.split.not_yet` |
| **v0.911.3** | The test suite's free-port helper no longer briefly occupies a port that another test process has just been issued, which made that process's own bind fail with "Address already in use" on a busy runner |
| **v0.911.2** | `bynk dev` no longer fails to start a lone worker with "Address already in use (socket direct:1:default)" when a busy machine takes its inspector port first; wrangler now picks the inspector port itself |
| **v0.911.1** | `bynk deploy --percentage N --dry-run` plans a gradual deployment (every `bynk.split.*` check and what each Worker would do, in the plan's `splits`, `refusals` and `warnings`); a real run is refused with `bynk.split.not_yet` until it can be applied |
| **v0.911.0** | The type a call is declared to produce reaches the body of a lambda passed to a built-in collection method, so `None`, `[]`, `Ok`/`Err` and refined literals inside it are typed from that context instead of needing a `let` annotation |
| **v0.910.5** | The `cannot_infer_result_type_params` notes say that a sibling `match` arm does not complete a `Result`, and how to annotate the `let` |
| **v0.910.4** | `bynk book Clock` searches the Book as `bynk book --search Clock` does, instead of failing with a bare argument error; `bynk explain bynk.parse.let_else_staircase` now has an explanation with a before and after (#5036, part 1) |
| **v0.910.3** | The checks a gradual deployment runs before it uploads anything (`bynk.split.*`), the stable's cron set in the deploy facts, and a `bynk explain` page per code; nothing runs them yet |
| **v0.910.2** | The first-party `mysql2` pin follows the runtime to 3.26.1 |
| **v0.910.1** | The first-party `postgres` pin follows the runtime to 4.2.0 |
| **v0.910.0** | A trailing comma after the last argument of a call is accepted, as in a record or a list literal; the formatter drops it |
| **v0.909.22** | Each Worker version's deploy facts record a hash of every agent class's surface (state shape, `migrate` chain, invariants, handler signatures), the groundwork for refusing an unsafe gradual deployment; nothing refuses on it yet |
| **v0.909.21** | The declared type a built-in collection method's call is expected to produce now reaches its lambda, so `xs.map((x) => Ok(x))` in a function declared `-> List[Result[Int, String]]` type-checks instead of failing with `cannot_infer_result_type_params` |
| **v0.909.20** | The cargo group bump keeps `oxc_sourcemap` with `oxc` at 10 and keeps rustls on the ring provider despite its new deprecation notice |
| **v0.909.19** | A context's own type named `CallOutcome` or `CallFailure` can be constructed; only `bynk`'s own are refused by `bynk.call.outcome_construction` |
| **v0.909.18** | Account calls for gradual deployments (`versions upload`, `versions deploy`, `deployments status`) behind the Cloudflare seam, with strict readers for their answers; nothing calls them yet |
| **v0.909.17** | A `stub` value whose type is wrong now reports the real cause, such as a missing record field, and a nested field added without a default is reported as added rather than retyped |
| **v0.909.16** | A `system` suite no longer fails to type-check when a WebSocket service has no `on message` handler (TS2339) |
| **v0.909.15** | `bynk deploy --plan` shows the gradual deployments `bynk.deploy.lock` records as open (a `splits` section and JSON array); the ledger gains an additive `splits` table, and nothing creates one yet |
| **v0.909.14** | The CLI, `bynk dev` and the Dev Container feature run Wrangler 4.171.0 (was 4.169.1) |
| **v0.909.13** | Gradual deployments slice 0: two decisions record the split ledger (the account is the truth) and the audited splittable surface; no code changes |
