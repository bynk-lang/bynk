# Gradual deployments: split, promote and revert with Bynk's safety checks

- **Status:** Settled (7 December 2026): the maintainer ruled D1 option 1 and accepted D2–D10 as recommended (§12). Slice 0 (the ADRs) is done (bynk-lang/bynk#5126); slices 1 to 7 (the ledger, the account seam, the agent surface, the splittable rule, start and adjust, promote, revert with the plain-deploy rule, and the docs) are done (bynk-lang/bynk#5127 to #5134), and the live check, part 2 (bynk-lang/bynk#5135), is the coordinator's; P11, P12 and the other unmeasured items (§13) stay open as probes and risks. Spine bynk-lang/bynk#3789 (the issue is the spine; it
  carries the `track` role for this doc). The maintainer accepted Decisions A, B and C as
  recommended and, on 7 December 2026, ruled that this is wanted **before v1**, replacing the
  2 December "after v1" ruling ([ruling](https://github.com/bynk-lang/bynk/issues/3789)). The
  VS Code extension's gradual-rollout work (bynk-lang/vscode-bynk#222, part 2) waits on it.
  Decisions D1–D10 below are **ruled** (maintainer, 7 December 2026). **D11** (contracts across versions in a split, from bynk-lang/bynk#5284) is **Ruled** (maintainer, 10 December 2026), staged as in D11's "Staging" paragraph: slices D11-1 to D11-3 are built (bynk-lang/bynk#5330, #5331, #5337), D11-4's docs are in the guide and the reference, and **§11.4 is the coordinator's live-check script for it** (#5318); its results are not in yet. The coordinator's live probes P1–P10
  (Scratch account, wrangler 4.171.0, 7 December 2026) are folded in, each marked **(measured)**.
- **Posture:** feature track per [ADR 0076](../decisions/0076-feature-track-posture.md), run
  GitHub-native per [ADR 0167](../decisions/0167-feature-tracks-run-github-native.md). It spans
  several increments (§10) and is a safety boundary: a split puts two builds in front of real
  traffic at once, which is only safe when both agree on stored state and wire contracts (§6).
  It changes no language surface: no grammar, no checker, no editor *language* behaviour. The
  ADR 0156 tooling delta is none, because this changes the CLI and the ledger only.
- **Not a build authorisation.** Each slice in §10 is cut as an ordinary increment proposal, a
  sub-issue of the spine.
- **Evidence.** Bynk facts come from `main` at `28593745` and carry a `file:symbol` reference.
  Cloudflare facts carry their developers.cloudflare.com URL and were read from the public docs
  only; **no Cloudflare API was called and no account was touched** to write this. Where the docs
  are silent this doc says so, and the design treats silence as a refusal (Decision C). The five
  claims the design rests on were re-read first-hand from the pages themselves on 7 December 2026:
  the one-version rule (§2.3 item 1), the `exports` sentence (item 4), lifecycle changes not
  uploadable (item 3), the two-version maximum (§2.1), and `wrangler deploy` setting 100% (§2.1;
  the page does not say it replaces an open split, which is why P7 measures it). The
  questions the docs leave open are measured by the live check in §11, which the coordinator runs.

---

## 1. The problem, from the code

| # | Today | Where |
|---|---|---|
| H1 | **`bynk deploy` is all or nothing.** Each Worker is pushed with `wrangler deploy`, which creates a version and gives it 100% of traffic. | `bynk/src/cloudflare/api.rs:CloudflareApi::push`; `bynk/src/deploy/apply.rs:apply_one` |
| H2 | **`bynk revert` already knows what makes two versions unsafe together**, and refuses on each: D1 migrations the live version applied, an agent schema stamped newer, a storage layout, a changed class set, contract skew against live Workers, a replaced resource id, a secret change, a changed group membership, an open agent move. Every unknown is a refusal. | `bynk/src/deploy/revert.rs:evaluate`, `d1_findings`, `membership_finding`, `code::*` |
| H3 | **The checks read facts the version carries about itself.** Each push sets one plain-text variable, `BYNK_DEPLOY_FACTS`, holding migrations, agent schema versions, classes, `provides` and `expects` contract hashes, ids, group members, `build` and `trace_sample`. Revert reads it back from the account, so it works from a fresh CI checkout. | `bynk/src/deploy/facts.rs:Facts`, `FACTS_VAR` |
| H4 | **Revert refuses a split outright.** `locate` returns "a gradual deployment is in progress (traffic is split between versions); finish or cancel it first" when the newest deployment is not one version at 100%. Nothing in Bynk can make or finish a split. | `bynk/src/deploy/revert.rs:GRADUAL`, `locate`, `Deployment::sole_version` |
| H5 | **The deployment listing already carries percentages.** A `Deployment` is `(id, created_on, trigger, versions: Vec<(version id, percentage)>)`. | `bynk/src/deploy/revert.rs:Deployment` |
| H6 | **A secret change is itself a deployment.** `wrangler secret put` mints a version and deploys it at once, and `bynk revert` carries the `secret` trigger through its history walk. | `revert.rs:Deployment::is_secret`; [wrangler `secret`](https://developers.cloudflare.com/workers/wrangler/commands/workers/) ("creates a new version of the Worker and deploys it immediately") |
| H7 | **The ledger records a Worker's contracts and ids, not its versions.** `WorkerRecord` holds `contracts`, `expects`, `foreign`, `contexts`, `consumes`, `build`, `trace_sample`, and so on. The version id of the live code is only ever read back from the account. | `bynk/src/deploy/ledger.rs:WorkerRecord`, `Environment` |
| H8 | **The deploy order is callee before caller**, because Cloudflare rejects a Worker uploaded before a Worker it binds to. Revert goes the other way, callers first. | `bynk/src/deploy/graph.rs`, `bynk/src/deploy/gates.rs:ordered` |
| H9 | **Contract skew has a four-way vocabulary already**: a caller's recorded `expects` shape against a callee's `provides` shape, classified by `check_call` as compatible or breaking, with silence (no recorded shape) never a verdict. | `bynk/src/deploy/graph.rs:classify_contract_skews`, `classify_callee_skews`; `bynk_check::contract_compat::check_call` |
| H10 | **Account operations sit behind one trait with a recording fake.** Wrangler-backed operations (`push`, `rollback`, `triggers_deploy`, `worker_deployments`) are methods of `CloudflareApi`; `Recording` logs each as its wrangler arguments. | `bynk/src/cloudflare/api.rs`, `bynk/src/cloudflare/fake.rs:Recording` |
| H11 | **A ledger written with an open agent move is `version = 2`** so an older bynk refuses it. Every other field added since v1 is additive and `default`ed, and the ledger is serialised by destructuring so a new field fails to compile until it is written. | `ledger.rs:LOCK_VERSION_MOVING`, `DeployLock::written_version`, `impl Serialize for DeployLock` |
| H12 | **Events already say which version produced them.** `bynk tail` JSON events carry `version` (`scriptVersion.id`, #5049), so an editor can colour or filter errors by version. | `bynk/src/tail.rs:parse_tail_json` |

**What already exists to build on:** the deployments listing, the facts read-back (`Account::version_facts`),
the revert `Finding` vocabulary and its `--format json` document (ADR 1098), the plan's
`refusals` and `warnings` entries (`plan/report.rs:Entry`), contract-shape storage keyed by hash
(`DeployLock::contract_shapes`), and the recording fake. What does not exist: any way to upload a
version without deploying it, to set a percentage, or to record that a Worker is split.

## 2. What Cloudflare provides, and what Bynk controls

### 2.1 Versions and deployments

From [Versions & deployments](https://developers.cloudflare.com/workers/configuration/versions-and-deployments/)
and [Gradual deployments](https://developers.cloudflare.com/workers/configuration/versions-and-deployments/gradual-deployments/):

- A **version** is created "every time you upload code or change a Worker's settings or secrets".
  A **deployment** "can reference one version (serving 100% of traffic) or two versions (with
  traffic split between them during a gradual deployment)". Two is the maximum: "Workers
  currently only supports serving **two** different versions in one deployment"
  ([version overrides](https://developers.cloudflare.com/workers/versions-and-deployments/version-overrides/)).
- `wrangler versions upload` creates a version **without** deploying it. `wrangler versions deploy
  <id>@<pct>% <id>@<pct>% -y` makes a deployment of one or two existing versions at those
  percentages. `wrangler deploy` "creates a version and sets its deployment to 100% of traffic".
- By default "each request is independently routed to a version based on the configured
  percentages": a client can see either version on consecutive requests.
- Only "the last 100 uploaded versions" can be used in a gradual deployment; versions are kept 30
  days unless deployed or among the 100 most recent.
- `wrangler rollback` "replaces both versions with the selected version at 100% traffic", and is
  refused across a Durable Object lifecycle change.
- Minimum wrangler 3.40.0 for versions commands (`--x-versions` before 3.73.0); Bynk's own floor,
  `bynk_emit::WRANGLER_MIN`, is already past both.
- `wrangler versions upload` has no `--routes`, `--domain` or `--triggers` flag; **routes, custom
  domains and cron triggers look `wrangler deploy`-only**. The docs do not say so outright; the
  design assumes it and the live check (P4) confirms it.
- Output **(measured, P8)**: `WRANGLER_OUTPUT_FILE_PATH` is **NDJSON**: a `wrangler-session` line,
  then `{"type":"version-upload","version":1,"worker_name","worker_tag","version_id",…}`; a reader
  takes each line and filters on `type`. `versions upload` and `versions deploy` exit `0` on
  success and `1` on a bad percentage ("Could not parse percentage value … Expected format:
  <version-id>@<percentage>") or a bad total ("add up to 90%, but must total exactly 100%").
  `deployments status --json` is `{id, source, strategy: "percentage", annotations{workers/message,
  workers/triggered_by}, versions[{version_id, percentage}], created_on}`; `deployments list --json`
  is an array of those; `versions list --json` is `[{id, number, metadata, annotations{workers/triggered_by,
  workers/tag, workers/message}}]`; `versions view --json` exposes `script_runtime.exports` and the
  bindings. `--message` is recorded as `workers/message` and `--tag` as `workers/tag`. The
  `workers/triggered_by` values seen are `upload`, `deployment`, `secret`, `version_upload` and
  `create_version_api`. So a version Bynk promotes is recognisable by its message, which §8.2 uses.
- Triggers **(measured, P4)**: a cron is unchanged after `versions upload` and after `versions
  deploy`, and wrangler says "Changes to triggers … must be applied with wrangler triggers deploy".
  Routes were **not** tested (the Scratch account has no zone), so the route and custom-domain
  half of "changed trigger set" stays an assumption (§13).

### 2.2 What the docs do not say (and so what the design must not assume)

| Silence | Consequence in this design |
|---|---|
| Whether percentages may be fractional | **(measured, P3)** `99.5/0.5` is accepted and stored as given, and so is `100/0` (stored as two entries). So integers 1 to 99 are **Bynk's own rule**, kept for a simple control and a clear "0 is revert, 100 is promote" (D4), not a Cloudflare limit. |
| What `wrangler deploy` does to an open split | **(measured, P7)** It **replaces** the split with one version at 100%, recorded `triggered_by: upload`. A plain `bynk deploy` is therefore refused while a split is open (D5), never allowed to do it by accident. |
| Whether a secret change alters an open split | `secret put` "creates a new version of the Worker and deploys it immediately" ([wrangler `secret`](https://developers.cloudflare.com/workers/wrangler/commands/workers/)). **(measured, P7)** While a split is open Cloudflare **refuses** a plain `secret put` (exit 1: "the latest version of your Worker isn't currently deployed … use `wrangler versions secret put`"); `versions secret put` succeeds and makes a new version **without touching the split** (`triggered_by: create_version_api`). Bynk refuses first, with its own message, before calling wrangler (D9). |
| Which version consumes a **queue** or runs a **cron** during a split | The docs are silent ([queues](https://developers.cloudflare.com/queues/), [cron triggers](https://developers.cloudflare.com/workers/configuration/cron-triggers/)). **(measured)** Both versions run them: a cron's `scheduled()` ran once per firing, on a version chosen by the percentages (7 firings: 5 on the candidate, 2 on the stable, P5); queue messages were consumed by both versions, roughly 50/50 (P6; the tail undercounts under load, so the counts are partial). D1 allows a Worker with crons, with a warning, and refuses one with a queue consumer. |
| Which version a **service-binding** call reaches | The docs say only that "the two Workers may be at different points in their own gradual deployment"; version overrides "only apply to `fetch()`-based service binding calls" and not to RPC. **(measured, P9)** With caller and callee both at 50/50, all four (caller version, callee version) pairs occurred, each about 25%, over both RPC and `fetch`. So all four are checked (§6.2). A caller-set `Cloudflare-Workers-Version-Overrides: callee="<id>"` on a service-binding `fetch` pinned the callee (30/30); a client-sent override naming both Workers pinned both (20/20). Overrides on RPC were not tested. **Bynk's calls are a service-binding `fetch`** to `/_bynk/call/` (`bynk-emit/runtime/src/boundary.ts:callServiceCore`, `binding.fetch(request)`), not RPC, so the header can pin the callee. v1 does not use it, and the consequence for contracts is in §6.2 and D11. From the Cloudflare docs ([version overrides](https://developers.cloudflare.com/workers/versions-and-deployments/version-overrides/), read 10 December 2026, not measured here): the value is a Dictionary Structured Header whose **key is the Worker's name** and whose value is the version id as a quoted string, `my-worker="<version id>"`; an override "will only be applied if the specified version is in the current deployment", and otherwise the request "will be routed according to the percentages"; the page does not say whether the header reaches the Worker's own `request.headers`. |
| Whether `wrangler tail` or Workers Logs name the version | Only Logpush's `ScriptVersion` is documented. **(measured)** Tail messages carry `scriptVersion.id`, and cron messages carry `tailAttributes.cron` and `scheduledTime`, so #5049's `version` works for both versions in a split. A tail can stall silently, so a client re-runs it after a long gap. |
| Whether `versions upload` accepts a bundle with an unchanged `exports` map | **(measured, P1)** Yes: an unchanged `[exports.Counter] type="durable-object" storage="sqlite"`, as Bynk emits it, uploads with exit 0, and so does an unchanged legacy `[[migrations]] new_sqlite_classes`. A **changed** class set was not tested. See §2.3. |

### 2.3 Durable Objects

This is the part that decides how much of Bynk can split at all.

What the docs say ([Gradual deployments with Durable Objects](https://developers.cloudflare.com/workers/versions-and-deployments/gradual-deployments/with-durable-objects/),
[known issues](https://developers.cloudflare.com/durable-objects/platform/known-issues/),
[code updates](https://developers.cloudflare.com/durable-objects/deployments/durable-objects-code-updates/)):

1. "Only one version of each Durable Object can run at a time." The split is **per object, not per
   request**: "each Durable Object is assigned a Worker version based on the percentages you
   configured … This version will not change until you create a new deployment." So one namespace
   serves both versions at once, instance by instance, and a request that lands on version X of the
   Worker may call an object running version Y.
2. Raising a percentage in the same order keeps objects already assigned to the new version on it;
   an object "will only be reset … when it is assigned a different version".
3. "Versions of Worker bundles that change Durable Object class lifecycle cannot be uploaded. This
   applies to both the declarative `exports` field and the legacy `migrations` array." Lifecycle
   changes "should be deployed independently of other code changes" and need `wrangler deploy`.
4. The migrations page says "Gradual deployments are not supported with `exports`". Read with item
   3 it means *lifecycle changes in* `exports`. **(measured, P1)** That is the reading that holds: an
   unchanged `exports` map uploads as a version. A changed class set was not probed, and stays
   refused (§6.3).
5. **Silent in the docs, measured once (P2):** which version a *newly created* object gets. At
   50/50, 50 new names went 20 to the stable and 30 to the candidate; each name stayed on its
   version over three rounds, including after 75 s idle, and kept its state. **True eviction was not
   proven** to have happened in that time, so a restarted object's version is still inferred from
   the docs' "based on the percentages", not observed.
6. The docs tell you to keep Worker and object code "forward and backward compatible for as long
   as any version might still be running".

**What this means for Bynk.** Bynk's emitter writes a live `[exports.<Class>]` entry for every agent
class (`bynk-emit/src/emitter/wrangler.rs`, the `[exports.<Class>]` loop). **(Measured, P1, P2)** An
agent-hosting Worker with an unchanged class set **can** be uploaded as a version and split, and each
object is pinned to one version, per object, as the docs say. So the open question is no longer
whether such a Worker can split but whether it is *safe* to run two builds of an agent against
shared state. Three things decide it, all Bynk's own:

- **Schema.** An agent's stored state carries a schema version (`__v`); a candidate that advances it
  leaves stable instances faulting on `NewerSchema`, and an instance pinned to the candidate may
  already have migrated records forward (`bynk migrate`, ADR 0545). Revert refuses exactly this
  (`bynk.revert.agent_schema_older`). Refused for a split too (§6.3).
- **Surface.** A Worker reaches its agents through generated stubs whose method set is part of the
  build, and a request on version X of the Worker may call an object pinned to version Y (§2.3
  item 1). Two builds with different handler signatures meeting on one object is a wire skew, and
  `Facts` holds `agents` (schema versions) and `classes`, **not a hash of an agent's surface**. So
  v1 adds one (D1, slice 2b): without a recorded surface on both versions the split is refused as an
  unknown.
- **Alarm-driven machinery.** The agent outbox and storage runtime use Durable Object alarms
  (`bynk-emit/src/emitter/runtime/outbox.ts`, `storage.ts`), and an alarm runs on the object's pinned
  version; an agent that publishes events also puts messages on a queue that another Worker consumes.
  None of that is audited under two versions, so v1 refuses an agent that publishes events (§6.1).

So Bynk **can** control which Workers split, in which order, by how much, and what is checked
first. It **cannot** control which version a given request, object, queue message or cron
reaches, whether a client keeps the same version between requests (that needs the
`Cloudflare-Workers-Version-Key` header, [version affinity](https://developers.cloudflare.com/workers/versions-and-deployments/gradual-deployments/version-affinity/),
which is the client's or an upstream Worker's to set), or when an object moves to the other
version. The guide says so (§9), and may name the per-request escape hatch for testing a candidate
before any traffic reaches it, `Cloudflare-Workers-Version-Overrides: <worker>="<version-id>"`
(**measured, P9**, on `fetch`; not used by Bynk in v1).

## 3. Terms

- **Split.** One Worker in one environment serving two versions: its **stable** version (what it
  served at 100% before) and its **candidate** (the new build), the candidate at **percentage**
  `p`, 1 ≤ p ≤ 99, the stable at 100 − p.
- **Worker** means what the rest of `deploy` means: a context on its own script, or a
  `[deploy.workers.<key>]` group, which is one script and splits, promotes and reverts as a unit
  (ADR 0874, #182).
- **Open split.** A Worker with a recorded candidate that has been neither promoted nor reverted.

## 4. The ledger (Decision B)

### 4.1 Shape

Decision B ruled: `bynk.deploy.lock` records a split as `{ stable, candidate, percentage }` per
Worker. The concrete shape is one additive map on the environment, beside `agent_moves`:

```toml
[environments.default.splits.shop-orders]
stable = "9b1c…"          # Cloudflare version id serving (100 - percentage)%
candidate = "4e7a…"       # Cloudflare version id serving percentage%
percentage = 10           # integer 0-99; 0 means uploaded, not yet routed (§5.2)
```

Optional, defaulted fields carry what later checks need while the split is open, so no check has
to read the account for what the ledger already knew at upload:

```toml
deployment = "d3f…"       # the deployment id that made the split, for the stale check (§7.3)
contracts = { Quote = "ab12…" }              # the candidate's `provides` hashes, as WorkerRecord::contracts
expects  = { "shop.pricing" = { Quote = "ab12…" } }   # its `expects`, as WorkerRecord::expects
foreign = { partner = { Quote = "ab12…" } }  # the foreign callers' contracts, as WorkerRecord::foreign
contract_owners = { Quote = "shop.pricing" }  # which member provides each service, as WorkerRecord::contract_owners
build = "…"               # the candidate's build identity (#5049)
trace_sample = 1000       # the candidate's sampling rate in ppm (#5052), absent when none
```

`contracts` and `expects` are what other Workers' deploys check against while the split is open
(§6.2); the stable's are the Worker's ordinary `WorkerRecord` entries, which a split leaves
untouched. At promotion the candidate's `contracts`, `expects`, `foreign`, `contract_owners`, `build`
and `trace_sample` move into `WorkerRecord` and the split entry is removed, in one write; what a push
also records (the queues it consumes, the class tombstones, the resource ids) cannot differ between
the two versions, since a Worker with a queue consumer or a changed resource is not splittable;
at revert the split entry is removed and `WorkerRecord` is as it was.

### 4.2 It extends the lock without a version bump

It does, because of how the ledger is read and written today (`ledger.rs`):

- `DeployLock` and `Environment` do **not** use `deny_unknown_fields`, and every field added since
  v1 (`build`, `trace_sample` in #5049/#5052, `consumes` in #4683) is `#[serde(default,
  skip_serializing_if = …)]`, so an older ledger reads and a ledger with no split writes
  **byte-identical** to today's.
- `splits` is a new `BTreeMap` field of `Environment`, defaulted and omitted when empty.
  `Environment` derives `Serialize`, so the field is written with no change to the hand-written
  `DeployLock` serialiser (whose destructuring covers only `DeployLock`'s own fields: `version`,
  `environments` and `contract_shapes`), and nothing fails to compile if it is forgotten. What guards
  it is the round-trip and byte-identity tests in `ledger/splits.rs` (slice 1).
- `lock_version()` stays `1`. This is the difference from agent moves (H11), which bumped to `2`
  while open: a half-done move, dropped by an older bynk, would be pushed over as plain live
  classes and **lose data**. A split dropped by an older bynk loses only a record, and the account
  is the truth about it (§7.3): any older-bynk `wrangler deploy` or `rollback` ends the split in
  the account too, and a deploy of a *different* Worker that rewrites the ledger leaves the split
  open in the account unrecorded, which a current bynk detects by reading the deployments and
  refuses to act past (`bynk.split.unrecorded`, §7.3). See D3 for the rejected bump.

### 4.3 What `--plan` and `--format json` carry

`bynk deploy --plan` reads the ledger, and the account only when credentials are set (ADR 1098), so it shows what the ledger records and says it is the ledger's word unless it also read the account. It adds, only when an environment has an open split or the run would make one:

- **Short format:** a `splits` section after the order, one line per Worker, for example
  `shop-orders  stable 9b1c  candidate 4e7a  10%  (recorded)`, and for a run that would start one,
  `shop-orders  would upload a candidate and route 10% to it`.
- **JSON:** a top-level `splits` array on the plan, **omitted when empty** (the convention of
  `moves`, `plan/model.rs:Plan`, so a project with no split sees a byte-identical document):

```json
"splits": [
  { "worker": "shop-orders", "contexts": ["shop.orders"],
    "state": "open",              // open | would_start | would_adjust | would_promote | would_revert
    "stable": "9b1c…", "candidate": "4e7a…", "percentage": 10,
    "source": "ledger",           // "ledger" (offline) or "account" (read, §7.3)
    "requested": 25 }             // only for would_adjust: the new percentage
]
```

Each refusal is an ordinary `refusals` entry (`code`, `message`, `worker`, optional `override`),
exactly like the entries a plan already has, so the extension reads one shape. Versions are ids;
the extension's `vN` label is the version's `number` from `wrangler versions list --json` when
the run read it, else the first eight characters of the id (§8.3).

`bynk revert --dry-run` and `bynk deploy --promote --dry-run` read the account (revert already
does, ADR 1098) and set `"source": "account"`, with `"ledger_agrees": false` when the two differ.

## 5. Splitting

### 5.1 The command

```text
bynk deploy --percentage N [--context C | --worker W] [--env E] [--dry-run] [--format json] [--yes]
bynk deploy --promote       [--context C | --worker W] [--env E] [--dry-run] [--format json] [--yes]
bynk revert                 [--context C | --worker W] [--env E] [--dry-run] [--format json] [--yes]   # splits too
```

`--percentage` and `--promote` conflict with each other and with `--move-agent`,
`--accept-fresh-agent`, `--cancel-move`, `--prune`, `--secrets-file`, `--secret`, `--force`,
`--confirm-delete` and `--confirm-jurisdiction`: each changes something a split cannot carry
(lifecycle, secrets, deletion). A flag that does not apply is a usage error naming the reason, not
silently ignored. `--yes` skips the confirmation and **never** overrides a refusal, as everywhere.

### 5.2 One Worker's steps (Decision A: per Worker, callee before caller)

Decision A ruled: split each Worker separately, in the dependency order `deploy` uses today
(`gates.rs:ordered`). The unit of work for one Worker `W` with candidate build `b` and percentage
`p`:

1. **Read.** The account's deployments for `W` and the stable version's deploy facts (the existing
   `Account::deployments`, `version_facts`). Refuse if `W` is not deployed
   (`bynk.split.no_stable`: a first deploy has nothing to split, so run an ordinary `bynk deploy`),
   if the newest deployment is already split and the ledger does not agree (§7.3), or if any §6
   refusal applies.
2. **Provision and migrate as `deploy` does** (resources, wiring), except that D1 migrations are
   applied only under the §6.4 assertion. Resource provisioning that would create or replace an
   id is refused, because the stable would not have it (`bynk.split.resource_changed`).
3. **Upload.** `wrangler versions upload` from `W`'s generated config, with
   `--tag bynk-<build id>`, `--message "bynk split"` and the `BYNK_DEPLOY_FACTS` variable exactly
   as `deploy` sets it. The version id is read from the output file. **Record
   `{ stable, candidate, percentage = 0 }` before the next step** and flush the ledger, so an
   interrupted run knows the candidate exists.
4. **Route.** `wrangler versions deploy <stable>@<100-p>% <candidate>@<p>% --name <script> --message "bynk split" -y`.
5. **Confirm and record.** Read the deployments again; the newest must be exactly those two
   versions at those percentages, else `bynk.split.unconfirmed` and the record stays as written in
   step 3. Then record `percentage = p` and the candidate's `contracts` and `expects`.

`percentage = 0` in the ledger therefore never means a live 0% deployment; it means "uploaded,
not routed", and a re-run resumes at step 4 without uploading again (§7.1). The command never
creates a 0% deployment.

### 5.3 The whole project

`bynk deploy --percentage N` with no `--context` or `--worker` runs 5.2 for every Worker whose
build differs from its stable, in dependency order, callee first. A Worker whose build is
byte-identical to its stable (the same `build` in the facts) is skipped with a note, not split.
`--context` and `--worker` split one Worker and, as `deploy --context` already does, assume the
Workers it binds to are live; the four-way check (§6.2) still runs against them.

Each Worker's percentage is `N`; per-Worker percentages are not offered in v1 (D4). A group is one
Worker: `--context` naming a member of a group is refused with the Worker that holds it, as revert
does, and `--worker <key>` is the way.

### 5.4 When a split fails half-way

The sequence is not atomic across Workers and cannot be: each Worker is its own script on the
account. Rules:

- Each Worker's record is written at step 3 and step 5, and the ledger is written atomically after
  each (`ledger.rs:write_lock`, ADR 0233), exactly as `apply_plan` records a push Worker by Worker.
- A failure at Worker `k` stops the run. Workers before `k` stay split at `p`; `k` is recorded as
  far as it got; Workers after `k` are untouched. The run exits non-zero and says which is which,
  with `bynk.split.partial` as the entry, listing the Workers `split`, `uploaded` and `untouched`.
- **No automatic undo.** Rolling the earlier Workers back is itself an account action that can
  fail, and during it a user would have traffic moving the other way. The run states the two ways
  out: re-run the same command to finish (§7.1), or `bynk revert` to put every split Worker back.
- **Interrupted** means killed, or wrangler exited without a clear answer. A `versions deploy`
  whose outcome is unknown is settled by reading the deployments (step 5), never assumed, which is
  how revert settles an interrupted rollback (`Stopped::Moved`).

## 6. Refusals (Decision C: unknowns are refusals, as for `revert`)

Decision C ruled: the same unknowns-are-refusals rule as `revert`. Every refusal is an `Entry`
with a registered `bynk.split.*` code and a `bynk explain` page, applied **before anything is
uploaded**, `--dry-run` included, and none is cleared by `--yes`. Where a refusal has an
assertion it is named; it is always per binding or per context, never a blanket.

### 6.1 The splittable-surface rule (D1)

A Worker may be split only if every construct it deploys is one whose behaviour under two
concurrent versions is understood. In v1 that is: HTTP routes, `on call` services, Service
Bindings, the KV, R2, D1 and rate-limit bindings, **agents whose shape is unchanged** and **cron
triggers whose set is unchanged**. A Worker with **any** of the following is refused with
`bynk.split.unsupported_surface`, naming the construct:

| Construct | Why | Evidence |
|---|---|---|
| An **agent whose class set, schema version, storage layout or surface (§6.3) differs** from the stable's, or either version records no surface | Per-object pinning means both builds touch shared state (§2.3); a changed schema or surface is a skew Bynk cannot show to be safe | §2.3; P1, P2 (an unchanged agent splits) |
| An **agent that publishes events** (the outbox), or that uses alarms Bynk emits for its own machinery | Alarm-driven delivery onto a queue another Worker consumes; not audited under two versions | §2.3 |
| A **queue consumer**, including an event subscriber and a dead-letter consumer | **(Measured, P6)** both versions consume, about 50/50, so a message may be read by a build other than the one that produced it, and Bynk records no payload shape for a plain queue to check; a consumer is attached by script name (`WorkerRecord::consumes`) | §2.2; P6 |
| An **email handler**, a **container**, a **static-assets** binding, a **Hyperdrive / Vectorize / AI Search / mTLS / stored-secret** binding | Not audited under two versions; an asset or container image is versioned with the code and a request may mix versions | For static assets the gradual-deployments page itself warns of version skew: "during a gradual rollout, different versions of your application will have different asset filenames", so one version's HTML can reference another's files ([gradual deployments](https://developers.cloudflare.com/workers/configuration/versions-and-deployments/gradual-deployments/)); the others have no evidence either way |
| A **changed trigger set**: any route, custom domain or cron differing from the stable's | `versions upload` does not apply them (**measured, P4**, for crons), so the candidate could not own them | §2.1; P4 |

**A cron trigger with an unchanged set is allowed, with a warning** (`bynk.split.cron_both_versions`,
a `warnings` entry, not a refusal): **(measured, P5)** each firing runs once, on whichever version
the percentages pick, so a cron behaves like any request routed by percentage. Its work reaches the
same shared state the HTTP checks already cover, and it carries no wire contract of its own. The
warning says both versions will run scheduled work during the split, so a job that must run on one
build alone should not be split.

The list is closed and named in the code as the audited set; everything else is "unsupported until
audited", so a new construct is refused by default. Relaxing a row is its own slice, gated on its
live-check result (§10, follow-ons).

### 6.2 Contracts: every pair that can meet

The issue asks for `contract_compat::check_call` against live callers. With a split on **either
side** the question is wider than "new callee against old callers": a caller's candidate may call a
callee's stable, and Bynk's call is a service-binding `fetch`, which Cloudflare routes by percentage unless the caller sets a version override (§2.2). So for every
service binding edge, caller `C` and callee `S`, with each side's set of versions that can serve
(stable only if not split; stable and candidate if split or being split), **every pair
(C version, S version)** is checked with `check_call(caller's expects shape, callee's provides
shape)` and must be identical (same hash) or classified compatible. The shapes are the ledger's
`contract_shapes` (hash-keyed, `DeployLock::contract_shapes`) and each version's `expects`
and `provides`, from the ledger for a recorded split and from the version's facts otherwise.

- A **breaking** pair, or a pair with **no recorded shape** (silence is not a verdict), is refused:
  `bynk.split.contract_breaking` and `bynk.split.contract_unknown`.
- Foreign callers (`foreign`, I4) are checked against the callee's candidate and stable alike.
- The existing `deploy --context --accept-compatible-skew` rule (callee ahead of callers) is
  unchanged and is what a split relies on for the callee-first order: callee candidate compatible
  for the stable callers, then callers.
- The same check runs **again at promote** (§8) and when a different Worker is deployed while a
  split is open, because the set of versions that can meet changed.

**Correction (bynk-lang/bynk#5284, found by the live check, part 2).** "Compatible" in this check
says a pair *could* be made to work, not that it *will*. At run time the callee accepts a caller's
`X-Bynk-Contract` only when it equals the callee's own hash or is one `bynk.contracts.lock`
records the callee as accepting (`bynk-emit/src/emitter/workers_entry/call.rs`, the `mismatch`
test around `accepted_contracts`; #2554), and only `--accept-compatible-skew` writes that list
(`bynk/src/deploy/gates.rs`, `shapes_to_accept`, `record_accepted`, `rebuild`). The split path
checked compatibility and recorded nothing, so a split that changed a contract served `409
ContractMismatch` (a 500 at the caller) on both cross pairs. The released behaviour is to refuse
such a split (`bynk.split.contract_changed`, the short-term fix); D11 (§12, **Ruled**) is the
design that lets it start.

### 6.3 The remaining refusals

| Code | Refused when | Assertion |
|---|---|---|
| `bynk.split.unconfirmed` | after `versions deploy` the Worker's newest deployment is not the stable and the candidate at the asked percentages (§5.2 step 5): something deployed on top, or the routing did not land; the ledger is left as it was | none: a re-run records the split if the account comes to show it, else `bynk revert` or `--promote` settles it |
| `bynk.split.none` | `--promote` finds no open split for the Worker: none on the account and none in the ledger, or a candidate uploaded but not routed (`percentage = 0`); a split the ledger does not record or does not match is `unrecorded` or `ledger_stale` (§8.1 step 2) | none: start one with `--percentage` |
| `bynk.split.no_stable` | the Worker is not on the account, or has no single-version deployment | none: run an ordinary deploy |
| `bynk.split.partial` | a Worker after the first was refused or failed, so some Workers are split, one may be uploaded but not routed, and the rest are untouched (§5.4): listed in the message; nothing is undone | none: run the same command again to carry on, or `bynk revert` |
| `bynk.split.open` | a split is already open for the Worker and the build or request is not the same candidate (§7.2) | none: promote or revert |
| `bynk.split.unrecorded` / `bynk.split.ledger_stale` | the account has a split the ledger does not record, or records one the account does not have (§7.3) | none |
| `bynk.split.facts_missing` | the stable or candidate has no readable deploy facts (a version from before facts, or too large) | none: redeploy normally |
| `bynk.split.agent_schema` | the candidate's agent schema version or storage layout differs from the stable's, for any class either declares | none |
| `bynk.split.agent_surface_changed` | an agent's surface hash (class name, state shape, `migrate` chain, handler names and wire signatures; slice 2b) differs between the stable and the candidate | none: ordinary deploy, alone, or make the change in two releases |
| `bynk.split.agent_surface_unknown` | the stable or the candidate records no surface hash for a class it declares (a stable deployed before slice 2b) | none: one ordinary deploy records it, then split |
| `bynk.split.trigger_set_unknown` | the stable or the candidate records no trigger set in its deploy facts (`Facts::crons`, `routes` and `custom_domains`: a stable deployed before slices 3a and 3b-1, or a record cut to fit the 4000-byte cap), so a changed set cannot be ruled out. The set is the crons from the emitted config plus the routes and custom domains of the Worker's `[deploy.workers.<key>]` entry, compared as sorted sets; a change is `bynk.split.unsupported_surface` (changed trigger set) | none: one ordinary deploy records it, then split |
| `bynk.split.classes_changed` | the class set differs (a lifecycle change, which `versions upload` cannot carry, §2.3; **not probed**, so refused on the docs) | none: ordinary deploy, alone |
| `bynk.split.migrations_pending` | the candidate has D1 migrations not yet applied to a database the stable also uses | `--accept-schema-ahead <BINDING>` (§6.4) |
| `bynk.split.resource_changed` | the candidate's pushed id for a binding (KV, D1, rate-limit namespace; a Hyperdrive id would join this list only once §6.1 stops refusing Hyperdrive bindings) differs from the stable's, or the plan would create one | none |
| `bynk.split.secrets` | the run would set, rotate or delete a secret on a Worker that has, or is about to have, a split (D9); Cloudflare refuses a plain `secret put` then anyway (**measured, P7**), and Bynk says why before calling it | none |
| `bynk.split.membership_changed` | a group's candidate has other members than the stable (a context moved in or out) | none: ordinary deploy |
| `bynk.split.move_open` | an agent move touches the Worker, or `--percentage` is combined with a move flag | none |
| `bynk.split.wrangler_old` | wrangler below `WRANGLER_MIN` (the run would otherwise fall back to a path that does not exist for splits) | upgrade |
| `bynk.split.credentials_missing` | no `CLOUDFLARE_API_TOKEN`/`CLOUDFLARE_ACCOUNT_ID`; the reads in §5.2 need them (reuses `bynk.cloudflare.credentials_missing`'s document under JSON, ADR 1098) | set them |

Two warnings are reported beside these refusals and never refuse: `bynk.split.cron_both_versions` (§6.1) and
`bynk.split.accept_schema_ahead_unused`, for an `--accept-schema-ahead` binding that no Worker of the run
declares as a D1 binding (a typo asserts nothing).

### 6.4 D1 migrations

D1 migrations are forward-only and `wrangler d1 migrations apply` runs before the push today
(`apply.rs`, the `Migrations` slot). For a split the stable keeps serving against the migrated
schema, so the candidate's pending migrations must be **additive for the stable**. Bynk cannot
prove that, which is why revert has `--accept-schema-ahead` for the mirror-image case
(`bynk.revert.database_schema_ahead`). The split uses the **same flag with the same meaning**:
without it a candidate with pending migrations is refused; with it, naming each binding, the
migrations are applied before the upload. A revert from a split whose candidate applied
migrations needs the same assertion again, which is the existing `bynk.revert.database_schema_ahead`
check run between the candidate (as live) and the stable (as target) (§8.2).

### 6.5 Other things two concurrent versions make unsafe

- **Secrets and edge keys.** A secret change is a deployment (H6), and **(measured, P7)** while a
  split is open Cloudflare refuses a plain `secret put`; `versions secret put` succeeds but makes a
  third version outside the split. A run whose secret plan is not empty is therefore refused
  (`bynk.split.secrets`) before wrangler is called, and while a split is open an ordinary deploy
  that would set one on that Worker is refused for the same reason (D9), reported as
  `bynk.split.secrets` after `bynk.split.open` so the message names the secret too (#5285).
  A rotation (`--force`)
  goes through promote or revert first.
- **Group members.** A group is one script: all members split, promote and revert together, so
  contract skew *between members* is never counted (as in revert); the contracts to other Workers
  are.
- **Non-Bynk changes.** A version made or deployed outside Bynk (the dashboard, a bare `wrangler`)
  during a split is the §7.3 case: the account is read first and a mismatch is a refusal.
- **Observability.** Nothing is refused for it, but `bynk tail` should be run with the Worker's
  two version ids in view (§8.3): an error rate on the candidate is the signal a user is watching.

## 7. The account is the truth, the ledger is the record

### 7.1 Resume

A re-run of the same `bynk deploy --percentage N` with the same build finishes an interrupted
split: Workers recorded `split` at `N` are skipped, a Worker recorded `percentage = 0` resumes at
step 4 (route, no re-upload), and an untouched Worker starts at step 1. A re-run with a different
`N` is an **adjustment** (D4). A re-run with a different build is `bynk.split.open` for any Worker
that already has a candidate.

### 7.2 Adjusting

`bynk deploy --percentage M` where `M ≠ p` and the build equals the recorded candidate's build
(compared by `build`, #5049) runs step 4 and 5 only: no upload, no migrations, no provisioning. It
re-runs the §6 checks, because live peers may have changed since. Raising and lowering are the same
operation. Cloudflare keeps objects already assigned to the candidate on it when `p` rises (§2.3
item 2); lowering `p` reassigns some of them to the stable, which is safe only because D1 requires
the agent's class set, schema, layout and surface to be unchanged (§6.1, §6.3).

### 7.3 Reconciliation

Before every step that acts, the run reads the Worker's deployments (as revert does just before a
rollback and stops "if anything was deployed since the plan"). The ledger can lag the account by
one step, because a record is written after the step it describes (§5.2), so the table compares the
account against **every state the ledger could be in after a stop**, not only the settled one:

| Ledger | Account's newest deployment | Result |
|---|---|---|
| no split | the stable alone at 100% | proceed: nothing is open |
| open, `percentage = 0` (uploaded, not routed) | the recorded stable alone at 100% | resume at step 4 (route), no re-upload |
| open, at `p` or `0` | exactly the recorded stable and candidate at some `q` | step 4 landed and step 5's record did not: record `q`, then continue (for an adjustment, this is also how a lost `p` → `q` write is found) |
| open | the same two versions at the same percentages | proceed |
| open | any version id the ledger does not know (someone deployed, rolled back, or changed a secret) | `bynk.split.ledger_stale`: nothing changes; `bynk revert` or `--promote` settle it from the account |
| open | the recorded candidate alone at 100% | a promotion landed and its record did not: `--promote` records it (the candidate's record replaces the Worker's, the split goes), without deploying again; a start is `bynk.split.ledger_stale` and names `--promote` |
| no split | a deployment of two versions | `bynk.split.unrecorded`: the same, working from the account: `--promote` and `revert` read the candidate and its facts from the account, so a lost or old-bynk-rewritten ledger does not strand a split |

`ledger_stale` is for a version id the ledger cannot account for; a known pair at an unrecorded
percentage is a resume, never a refusal.

A second checkout's ledger is not this one's; the account decides. There is no lock between
deploys, as ever (agent-context-moves §7.2): the re-read is an optimistic check, not a guarantee.

## 8. Promote and revert during a split

### 8.1 `bynk deploy --promote`

Semantics, exactly: make the **candidate** the Worker's only version at 100%.

1. **No build, no provisioning, no migrations.** Promote uses the candidate version already on the
   account, like revert, so it works from a fresh CI checkout and needs no `.bynk/` tree.
2. Read the deployments and facts (§7.3). Refuse if there is no split (`bynk.split.none`), or the
   split is not the recorded one.
3. **Re-run the §6.2 contract check** with the stable removed from the set (the candidate alone
   will serve), so a pair that was compatible *because the stable was still there* is judged on its
   own; re-run `bynk.split.migrations_pending` against the account (a migration applied by a
   *different* Worker's deploy since is fine, an unapplied one is not); refuse on a changed
   `resource_changed`/`secrets`.
4. `wrangler versions deploy <candidate>@100% -y --name <script> --message "bynk split promote"`
   (recorded as the deployment's `workers/message`, P8, which §8.2 reads). **Not** `wrangler deploy`: a
   deploy would rebuild, re-apply routes and rewrite the version.
5. Read the deployments: the newest is the candidate at 100%, else `bynk.split.unconfirmed`.
6. Ledger: the candidate's `contracts`, `expects`, `build` and `trace_sample` replace the Worker's `WorkerRecord`
   entries; the split entry is removed. One atomic write.

Order is the deploy order (callee first). With the four-way check holding, any order is safe for
the contracts; callee first keeps the existing rule that a callee is never behind its callers.
`--promote --context C` promotes one Worker; with no selector it promotes every open split in the
environment, passing over a Worker with none (promoted by an earlier run, or never split) so long as
some Worker promotes, and refusing `bynk.split.none` when none does. A partial run is the §5.4 case in reverse and resumes the same way.

### 8.2 `bynk revert` during a split

Today revert refuses a split (H4). The new behaviour, and **only** for a Worker with an open split:

- **What it does.** Make the **stable** the only version at 100%, by `wrangler versions deploy
  <stable>@100%`, not `wrangler rollback`: a rollback would "create a new deployment with the
  specified version", which is equivalent, but the stable is by definition not "the deployment
  before", and `locate` would walk a history that now has a split in it. Revert goes through the
  same `Case`/`Finding` machinery with `live` = the candidate's facts and `target` = the stable's.
- **What it checks.** The existing checks apply with that pairing. In practice a split already
  passed most of them (same classes, same agent schema, same layout), so what remains live is
  `bynk.revert.database_schema_ahead` (the candidate applied migrations, §6.4: the same
  `--accept-schema-ahead`), contract skew against the *other* Workers' versions (the pair now
  disappearing), `bynk.revert.secret_changed` (a secret changed after the stable was live), and
  `bynk.revert.facts_missing`. Every unknown is a refusal, as before.
- **The ledger.** The split entry is removed; `WorkerRecord` is untouched, since it was never
  changed.
- **One selection rule.** Callers first, as revert orders today. With any open split in the
  environment, a plain `bynk revert` touches **only the split Workers**, and says so; `--all`
  restores the whole-project behaviour (every Worker to its previous deployment); and
  `--context`/`--worker` act on the named Worker whether or not it is split (a split one goes back
  to its stable, an unsplit one to its previous deployment as before). D7 records the reason: an
  unsplit Worker should not be rolled back by a command meant for the split ones.
- **A ledger that disagrees with the account** (#5210) is refused, never guessed past: the account
  is split between other versions than the ledger records, or the history shows another stable than
  the ledger names. `bynk lock forget-split --worker W` is the remedy: it removes that Worker's
  `splits` entry through bynk (reading the deployments, writing nothing to the account), so the next
  revert reads the split from the history. It also clears a record the account has moved past (a
  split promoted or put back outside bynk), which an ordinary revert would clear only by rolling the
  code back. It refuses when the ledger agrees (a revert or `--promote` handles that), when a move
  is under way, and when the history cannot place the stable; that last case, with no record, still
  needs a manual `wrangler versions deploy`.
- **A revert of a promoted split** is an ordinary revert, and `locate` must cope with the history a
  `versions deploy` leaves: the promoted version has **no upload deployment** (an upload makes a
  version, not a deployment) and the deployment that promoted it has trigger `deployment`, which
  `locate` already reads as a re-activation (`revert.rs`, the #3112 comment and its
  `a_version_deployed_outside_bynk_is_refused_with_the_to_hint` test). Without a change, the first
  revert after a promote would say "name the target with `--to`". Slice 5 teaches `locate` to read
  a `versions deploy` that Bynk recorded (the deployment's `message`, `bynk split promote`, or the
  version's `tag`, `bynk-<build>`) as the live code's upload, so a revert after a promote goes back
  to the stable the promote left.

### 8.3 What the extension reads

`stable vN · candidate vN+1 (10%)` needs the two versions' numbers and the percentage. The plan
JSON `splits` entry (§4.3) has ids and percentage; the number is `versions list --json`'s
`number`, read when the run has account credentials, with the short id as the fallback. The
extension should not parse the ledger: it runs `bynk deploy --plan --format json` and reads
`splits`. Events are filtered by the `version` already on every `bynk tail` JSON event (#5049):
`version == stable` or `== candidate` gives the two error streams side by side.

### 8.4 An ordinary `bynk deploy` while a split is open (D5)

Refused for that Worker: `bynk.split.open`, "a gradual deployment is open: `--promote` it, `bynk
revert` it, or `--percentage` again for the same build". A plain deploy would replace the split
with 100% of the new build, which is the sudden rollout a split exists to avoid, and would end it
in the account without the user choosing to. Other Workers deploy normally, with the §6.2 check
extended to both of the open Worker's versions. **Not** refused: `bynk deploy --context B` for a
Worker that merely binds to a split one, provided the pair checks pass.

## 9. Docs to write

A guide, `Gradual deployments`, under `site/src/content/docs/book/guides/projects-build-and-deployment/`
(beside `roll-back-a-deployment.md`), covering: what a split is and is not; what Cloudflare
controls (per-request routing, no stickiness, version affinity and overrides headers, per-object
assignment); what Bynk refuses and the code of each (a table like revert's); the worked sequence
`--percentage 10`, watch `bynk tail`, `--percentage 50`, `--promote`; revert during a split; and
the plain-deploy rule. The guide must say that a whole-project split of a callee and its caller needs contract changes
that are compatible **in both directions**, because the caller's candidate can meet the callee's
stable (§6.2): the most common change, a new required response field, fails that check. The way
through is an optional or defaulted field, or splitting and promoting the callee alone first
(`--worker`), then the caller. Plus:

- `reference/tooling/bynk-cli.md`: `--percentage`, `--promote`, the new `bynk revert` behaviour
  and `--all`, the conflicting flags, the JSON `splits` and its `state` words.
- The ledger format: the `splits` table and its fields, the "no version bump, account is the truth"
  rule, and `percentage = 0` meaning "uploaded, not routed" (find the ledger's existing page and
  add to it; if there is none, the CLI reference's `bynk.deploy.lock` section).
- `bynk explain` entries and fixtures for every `bynk.split.*` code, as the revert codes have.
- The revert guide's `history` row (a gradual deployment is no longer a refusal for a Worker the
  ledger records as split) and the "what it does to `bynk.deploy.lock`" section.
- Release notes and the version, which no slice writes by hand: each slice's `design/pending/<slug>.md` carries its `level` and `changelog`, and the merge-time stamp picks the version and writes the changelog row (the issue's "version bump" Done-when is met that way).

**ADRs the slices need (named, not written here).**

1. *Gradual deployments: the split ledger and the account as truth* (§4, §7): `splits` shape,
   no version bump, `percentage = 0`, reconciliation. Slice 0.
2. *A split is refused outside an audited surface* (§6.1, D1): the closed list, the default
   refusal, how a row is relaxed. Slice 0.
3. *Promote and revert during a split* (§8): `versions deploy`, not `deploy`/`rollback`; the
   `--all` rule. Slices 5 and 6.

## 10. Slices

Each is one reviewable PR with its own `design/pending/<slug>.md`, citing this doc. Ordered so the
extension can show a split as early as possible: the ledger and `--plan` come first, and nothing
creates a real split until slice 4. Slices 1, 2 and 2b can merge in any order after 0; slice 3 needs all three (it uses slice 1's `Environment::splits` and plan array, slice 2's `CloudflareApi` methods and `Recording` answers, and slice 2b's surface hash); 4 needs 3; 5 and 6 need 4; 7 closes.

| # | Slice | Done when |
|---|---|---|
| 0 | **ADRs and the pre-build probes.** ADRs 1 and 2 above, and the coordinator's live-check part 1 (§11.2) on the Scratch account, with its results folded into §2 and the splittable rule | the ADRs merged; §11.2's results are in this doc (**done**, 7 December 2026: P1 narrow, P2–P10 measured); §2.3's reading of `exports` is settled (narrow) |
| 1 | **Ledger shape and the plan's `splits`.** `Environment::splits`, its optional fields, read/write, the `splits` array in `deploy --plan` (short and JSON), the `would_*` states for a flag the plan has not wired yet are not emitted; `deploy_plan_json.rs` fixtures with a recorded split. **The extension can build its view against this.** | a ledger with no split writes byte-identical to today's (`snapshot_tests.rs`); a recorded split round-trips and shows in short and JSON; an older-format ledger reads; `lock_version()` is still `1`; the plan for a project with no split is byte-identical |
| 2 | **The account seam.** `CloudflareApi::versions_upload`, `versions_deploy`, `deployments_status`; `Op` lines for each; `Recording` and the on-disk fake wrangler answer them; parsing of the output file and of `deployments status --json` into `Deployment` | `fake.rs` tests pin each argument line; a malformed answer is an error, never "no split"; no behaviour calls them yet |
| 2b | **Agent surface in the deploy facts.** The emitter computes a hash per agent class of its surface (class name, state shape, `migrate` chain, handler names and wire signatures) and `Facts` records it as an additive `agent_shapes` field (class → hash), omitted when there are no agents; a `bynk.schema.lock`-independent value, so it needs no lock change | `Facts` round-trips with and without it and an older reader ignores it; a golden fixture per kind of change (a renamed handler, a changed parameter type, a changed state field) changes the hash and a handler-body edit does not; nothing refuses on it yet |
| 3 | **The splittable rule and the refusals, as a plan.** `--percentage` and `--promote` parse; the §6 checks run against the ledger, the facts and a fake account, as entries; `--dry-run` and `--format json` show every refusal and every `would_*` state; a non-dry run is refused with `bynk.split.not_yet` | one test per `bynk.split.*` code in §6.3 (schema advance, changed and unknown agent surface, an agent that publishes events, breaking contract, unapplied migration, queue consumer, changed trigger set, secrets, membership, move open), plus the cron warning for an unchanged cron set, which must not refuse; the four-way contract check passes its table of 8 cases; `bynk explain` covers each code |
| 4 | **Apply: start, adjust, resume.** §5: steps 1–5 per Worker, dependency order, groups, the record at step 3 and 5, `bynk.split.partial`, `bynk.split.unconfirmed`, reconciliation (§7.3), adjusting (§7.2); `bynk.split.not_yet` removed | `apply_tests.rs` fixtures with a ledger watch pin each write; a kill at each step resumes by repeating that step (never skipping it) and never re-uploads after step 3; a failure at Worker `k` leaves 1..k−1 split, `k` as far as it got, the rest untouched; an end-to-end run against the fake wrangler (as `move_e2e_tests.rs` does) |
| 5 | **Promote.** §8.1, including the re-run checks, the ledger move, and `locate`'s change that reads a Bynk-made `versions deploy` as the live code's upload | `--promote` end to end against the fake account; a promote that a changed peer now makes unsafe is refused; the first `bynk revert` after a promote goes back to the stable |
| 6 | **Revert and the plain deploy while split.** §8.2 and §8.4: `bynk revert` on a split Worker, `--all`, `bynk.split.open` for a plain deploy, the revert JSON's split vocabulary | `revert.rs` tests for each row of §8.2; a plain deploy against an open split changes nothing and exits non-zero; a project-wide revert with a split reverts only the split Workers |
| 7 | **Docs, explain, release.** §9 in full | docs-consistency and explain-coverage pass; the guide's worked sequence is the live check's script (§11.3); every slice's pending file sets its `level` and `changelog`, and no slice edits a version |
| — | **Live check part 2** (§11.3), run by the coordinator after slice 6 | every row passes on the Scratch account |

**Follow-ons, not in v1, each its own proposal and gated on a live-check result:** a Worker with a
queue consumer (P6; needs a recorded payload shape for a plain queue), an agent that publishes
events, a changed class set or trigger set (needs probes P11 and P12, §13), per-Worker percentages, and a
0% candidate for header-only testing.

### 10.1 Slice scopes (one paragraph each, for filing as sub-issues)

**Slice 0, ADRs and probes.** Write ADR 1 (the split ledger and the account as truth) and ADR 2 (the
audited splittable surface, with D1's option 1 and how a row is relaxed), each with its `design/pending`
file. The probe half is **done** (P1 to P10, §11.2); fold any later P11 or P12 result into §2 and §6.
No code. Done when both ADRs are merged and the track's status line records slice 0 done.

**Slice 1, ledger shape and the plan's `splits`.** Add `Environment::splits` (stable, candidate,
percentage, and the optional `deployment`, `contracts`, `expects`, `build`, `trace_sample`) with no
`lock_version` change, round-trip it, and show it in `bynk deploy --plan` (short and JSON `splits`,
omitted when empty). Nothing creates a split yet; the extension builds its view against fixtures. Done
when a no-split ledger and plan are byte-identical to today's and a recorded split round-trips and shows.

**Slice 2, the account seam.** Add `CloudflareApi::versions_upload`, `versions_deploy` and
`deployments_status` with their `Op` lines, the `Recording` and on-disk fake-wrangler answers, and the
parsing of the NDJSON output file and of `deployments status`/`versions list` JSON (§2.1) into
`Deployment`. No behaviour calls them. Done when each argument line is pinned by a test and a malformed
answer is an error, never "no split".

**Slice 2b, agent surface in the deploy facts.** Have the emitter compute a surface hash per agent
class (class name, state shape, `migrate` chain, handler names and wire signatures) and record it in
`Facts` as an additive `agent_shapes` field, omitted when there are no agents. Nothing refuses on it
yet; mind the 4000-byte facts cap (§13, item 5). Done when `Facts` round-trips with and without it, an
older reader ignores it, and a golden fixture per change kind moves the hash while a handler-body edit
does not.

**Slice 3, the splittable rule and the refusals, as a plan.** Parse `--percentage` and `--promote`,
run every §6 check against the ledger, the facts and a fake account, and report them as `bynk.split.*`
entries and `would_*` states in `--dry-run` and `--format json`, with the cron warning; a real run is
refused with `bynk.split.not_yet`. Add a `bynk explain` page per code. Needs slices 1, 2 and 2b. Done
when each §6.3 code has a test, the four-way contract check passes its 8-case table, and an unchanged
cron set warns without refusing.

**Slice 4, apply: start, adjust, resume.** Implement §5 and §7: per Worker upload, record, route,
confirm, in dependency order and for groups; adjusting without an upload; resume from every ledger
state in §7.3; `bynk.split.partial` and `bynk.split.unconfirmed`; remove `bynk.split.not_yet`. Done
when a kill at each step resumes by repeating that step and never re-uploads after step 3, a failure at
Worker `k` leaves the rest as §5.4 says, and an end-to-end run against the fake wrangler passes.

**Slice 5, promote.** Implement `bynk deploy --promote` (§8.1) with its re-run checks, its
`versions deploy ... --message "bynk split promote"`, the ledger move, and `locate`'s change to read a
Bynk-made `versions deploy` as the live code's upload. Done when promote works end to end on the fake
account, a promote a changed peer now makes unsafe is refused, and the first `bynk revert` after a
promote goes back to the stable.

**Slice 6, revert and the plain deploy while split.** Implement §8.2 and §8.4: `bynk revert` on a split
Worker by `versions deploy` of the stable, the one selection rule with `--all`, the revert JSON's split
vocabulary, and `bynk.split.open` for a plain deploy. Done when each §8.2 row has a `revert.rs` test, a
plain deploy against an open split changes nothing and exits non-zero, and a project-wide revert with a
split touches only the split Workers. It also emits the plan's `would_revert` state (with `source: "account"` and `ledger_agrees`, §4.3) for `bynk revert --dry-run`: slice 3b-2 emits `would_start`, `would_adjust` and `would_promote` only.

**Slice 7, docs, explain, release.** Write the guide, the CLI reference and ledger-format pages (§9),
the `bynk explain` fixtures not already added, and the revert guide's changed rows; each slice's pending
file carries its `level` and `changelog` and none edits a version. Done when the docs-consistency and
explain-coverage checks pass and the guide's worked sequence is §11.3's script.

**Live check, part 2 (coordinator).** Run §11.3's L1 to L16 on the Scratch account after slice 6 and
record the results on the spine. Done when every row passes or a failure is filed against its slice.


## 11. Testing and the live check

### 11.1 Offline

Everything in slices 1–7 runs without an account, through seams that exist:

- **`Recording` (`cloudflare/fake.rs`)** answers each new `CloudflareApi` method and logs it as
  its wrangler arguments, so a test asserts the exact `versions upload` and `versions deploy`
  lines and their order.
- **The fake wrangler and fake REST of `move_e2e_tests.rs`** run a whole `bynk deploy` from build
  to ledger; the slice adds `versions upload` and `versions deploy` answers (a new version id, a
  deployment with two versions) and the deployments listing.
- **`apply_tests.rs` and the ledger write watch** pin each write; a fake that fails at step *n*
  covers §5.4 and §7.1.
- **`revert.rs`'s `Fake` account and `plan_at`** cover §8.2, and `deploy_plan_json.rs` the JSON.
- **Round-trip and byte-identical tests** for the ledger (§4.2).

No test calls Cloudflare, and nothing in the repository gains a way to.

### 11.2 Live check, part 1: before slice 1 (raw wrangler, probe Workers only)

**Coordinator only.** Scratch account, Workers prefixed `splitprobe-`, all deleted afterwards,
wrangler at `WRANGLER_MIN`. A small hand-written probe Worker that returns its own version
(`env.CF_VERSION_METADATA.id`) and a body marker `v1`/`v2`. "Load" is 200 requests with a 50 ms
gap, logging the body.

| # | Probe | Steps | Expected / what it settles |
|---|---|---|---|
| P1 | **`versions upload` with `exports`** | A Worker with `[exports.Counter]` `created`, unchanged, deployed with `wrangler deploy`. Change the body, `wrangler versions upload` | accepted → narrow reading (§2.3); an error naming `exports` → broad reading. **Settles whether any agent Worker can ever split** |
| P2 | **A new Durable Object during a split** | With P1 accepted: split 50/50 of two builds that answer different markers; 50 *new* object names, then the same 50 again | the marker per object is stable between calls; the share on each version of the *new* names; the marker a restarted object gets after 30 s idle. Settles item 5 of §2.3 |
| P3 | **Percentage granularity** | `wrangler versions deploy A@99.5% B@0.5% -y`; `A@100% B@0%` | accepted or the error text. Settles D4 |
| P4 | **What `versions upload` carries** | A Worker with a cron and a route; upload a version whose config changes the cron; `versions deploy` it; `wrangler deployments list --json`; read the live cron list | the cron is unchanged until `wrangler deploy`/`triggers deploy`. Settles §6.1's "changed trigger set" |
| P5 | **Cron during a split** | 50/50 split of two builds, each logging its marker from `scheduled()`; a cron every minute for 10 minutes | the share per version. Settles the cron row |
| P6 | **Queue consumer during a split** | As P5 with a queue consumer and 200 messages | the share per version, and whether it changes after `versions deploy` at 100. Settles the queue row |
| P7 | **`wrangler deploy` and `secret put` during a split** | With a split open: `wrangler deploy`; reopen the split; `wrangler secret put X` | whether each replaces the split (the docs imply yes), and the `trigger` each records in `deployments list --json` (`upload`, `deployment`, `secret`). Settles D5, D9 and `locate`'s history reading |
| P8 | **Output shapes** | `versions upload` with `WRANGLER_OUTPUT_FILE_PATH`; `versions deploy -y`; `deployments status --json`; `versions list --json` | the file's `version_id`; the exit code of `versions deploy` on a malformed percentage; a `number` per version; the deployment's `message` and `trigger` after `versions deploy --message`. Settles §2.1 and §8.3 |
| P9 | **Service-binding RPC during a split** | Caller A (10% candidate) binds to callee B (10% candidate) by RPC and by `fetch`; 400 calls | the four (A version, B version) pairs all occur; the `fetch` path with an override header pins B. Confirms §6.2's premise |
| P10 | **Facts variable** | `versions upload --var BYNK_DEPLOY_FACTS:<4000 bytes>`; read it with `versions view --json` | the variable is on the version and readable. Confirms the facts variable (H3) can be set on an upload and read back |

#### Results (run 7 December 2026 on the Scratch account, wrangler 4.171.0, free plan, SQLite Durable Objects, this kit unchanged)

| # | Result |
|---|---|
| P1 | **Narrow.** `versions upload` accepted an unchanged `[exports.Counter] type="durable-object" storage="sqlite"` (the shape Bynk emits): exit 0 and a version id. An unchanged legacy `[[migrations]] new_sqlite_classes` control was also accepted. A **changed** class set was not tested. |
| P2 | At 50/50, 50 new object names went 20 to v1 and 30 to v2. Each name stayed on its version over three rounds, including after 75 s idle, and kept its state. True eviction was not proven. |
| P3 | Fractions are accepted and stored as given (`99.5/0.5`), and so is `100/0` (stored as two entries). Integers 1 to 99 are Bynk's rule, not Cloudflare's (D4). |
| P4 | The cron was unchanged after `versions upload` and after `versions deploy`; wrangler prints "Changes to triggers … must be applied with wrangler triggers deploy". **Routes were not tested** (no zone on Scratch). |
| P5 | During a split a cron's `scheduled()` ran on **both** versions, once per firing: 7 firings, 5 on v2, 2 on v1. |
| P6 | During a split queue messages were consumed by **both** versions, roughly 50/50. The tail undercounts under load, so the counts are partial. |
| P7 | A plain `wrangler deploy` **replaced** the split (one version at 100%, `triggered_by: upload`). A plain `secret put` during a split was **refused** by Cloudflare (exit 1: "the latest version of your Worker isn't currently deployed … use `wrangler versions secret put`"); `versions secret put` succeeded and made a new version without touching the split (`triggered_by: create_version_api`). |
| P8 | `WRANGLER_OUTPUT_FILE_PATH` is NDJSON (a session line, then the `version-upload` line); exit 0 on success, 1 on a bad percentage or a bad total; the JSON shapes and `triggered_by` values are in §2.1. `--message` is `workers/message`. `versions view --json` shows `script_runtime.exports` and bindings. |
| P9 | With caller and callee both at 50/50, all four version pairs occurred on both RPC and `fetch`, each about 25%. A caller-set override on a service-binding `fetch` pinned the callee (30/30); a client-sent override naming both Workers pinned both (20/20). Overrides on RPC were not tested. |
| P10 | `versions upload --var BYNK_DEPLOY_FACTS:<3996-char base64>` round-tripped byte-identical through `versions view --json`. The limit was not probed. |
| Tail | Messages carry `scriptVersion.id`; cron messages carry `tailAttributes.cron` and `scheduledTime`. A tail can stall silently, so re-run it after a long gap. |
| Cleanup | Deleting a queue-consumer Worker fails (`10064`) until `wrangler queues consumer remove`, and deleting the queue fails (`11005`) until the Worker is gone. |

#### The probe kit (P1, P2, P5, P6 and the tail check)

Two probe Workers, no Bynk build needed. Config files are written as Bynk emits them
(`bynk-tests/tests/fixtures/positive/1197_agent_held_map_only_write_still_commits/expected/workers/chat/wrangler.toml`
and `.../4652_queue_exact_route_system/.../rt-jobs/wrangler.toml`). Run in an empty directory with
`CLOUDFLARE_ACCOUNT_ID` set to the Scratch account.

`index.js` (both Workers; change `MARKER` between versions):

```js
const MARKER = "v1";
export class Counter {
  constructor(state) { this.state = state; }
  async fetch() {
    const n = ((await this.state.storage.get("n")) ?? 0) + 1;
    await this.state.storage.put("n", n);
    return Response.json({ n, do_marker: MARKER });
  }
}
export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    if (url.pathname.startsWith("/do/") && env.COUNTER) {
      const stub = env.COUNTER.get(env.COUNTER.idFromName(url.pathname.slice(4)));
      return stub.fetch(req);
    }
    if (url.pathname === "/send" && env.JOBS) { await env.JOBS.send({ marker: MARKER }); return new Response("sent"); }
    return Response.json({ marker: MARKER, version: env.CF_VERSION_METADATA.id });
  },
  async scheduled(_e, env) { console.log(JSON.stringify({ kind: "cron", marker: MARKER, version: env.CF_VERSION_METADATA.id })); },
  async queue(batch, env) { for (const _m of batch.messages) console.log(JSON.stringify({ kind: "queue", marker: MARKER, version: env.CF_VERSION_METADATA.id })); },
};
```

`a.toml` (Case A, the Durable Object, as Bynk emits it):

```toml
name = "splitprobe-a"
main = "index.js"
compatibility_date = "2026-08-11"
[version_metadata]
binding = "CF_VERSION_METADATA"
[[durable_objects.bindings]]
name = "COUNTER"
class_name = "Counter"
[exports.Counter]
type = "durable-object"
storage = "sqlite"
[observability]
enabled = true
head_sampling_rate = 1.0
```

`b.toml` (Case B, cron and queue consumer, no Durable Object). Create the queue first with
`wrangler queues create splitprobe-jobs`:

```toml
name = "splitprobe-b"
main = "index.js"
compatibility_date = "2026-08-11"
[version_metadata]
binding = "CF_VERSION_METADATA"
[triggers]
crons = ["* * * * *"]
[[queues.producers]]
queue = "splitprobe-jobs"
binding = "JOBS"
[[queues.consumers]]
queue = "splitprobe-jobs"
max_batch_size = 1
[observability]
enabled = true
head_sampling_rate = 1.0
```

Per case, with `W` = `a` or `b`:

1. `wrangler deploy -c W.toml` (marker `v1`). Note the version id from `wrangler deployments status -c W.toml --json`.
2. Set `MARKER = "v2"`. `WRANGLER_OUTPUT_FILE_PATH=$(mktemp) wrangler versions upload -c W.toml --tag v2 --message probe`, and read `version_id` from the file.
   **Case A expected:** either an upload that succeeds (narrow reading, P1 passes) or an error naming `exports`/Durable Objects (broad reading). Record the exact text. **Case B expected:** succeeds.
3. If it succeeded: `wrangler versions deploy <v1-id>@90% <v2-id>@10% -c W.toml -y`, then `wrangler deployments status -c W.toml --json`: **expected** two versions at 90 and 10.
4. Case A only, split at 50/50 (`@50%` each): `for i in $(seq 1 50); do curl -s https://splitprobe-a.<subdomain>.workers.dev/do/obj$i; done`, twice. **Expected:** each name returns the same `do_marker` both times (assigned per object); record the share of `v2` over the 50 new names (P2). Wait 60 s idle and request all 50 again: record whether any changes.
5. Case B only, 50/50, with `wrangler tail splitprobe-b --format json` running for 6 minutes: record, per cron firing and per queue message (`curl .../send` 20 times), the `marker` logged and whether the tail message carries `scriptVersion.id` (this is what Bynk's `bynk tail` reads, #5049). **Expected:** each firing is attributed to one version; the share of `v2` is the answer to P5 and P6.
6. `wrangler deploy -c W.toml` while the split is open, then `wrangler deployments status`: P7 (does it replace the split with one version at 100%).
7. Clean up: `wrangler delete --name splitprobe-a`, `wrangler delete --name splitprobe-b`, `wrangler queues delete splitprobe-jobs`.

### 11.3 Live check, part 2: after slice 6 (the coordinator's script)

A two-context HTTP project, `splitprobe`, with `splitprobe.pricing` (callee, `on call Quote`) and
`splitprobe.orders` (caller, an HTTP route that calls it and returns `pricing_version` and
`orders_version`), no agents, queues, crons or assets at first (L11 to L14 add them). Bynk names a
Worker after its context, so the contexts are `splitprobe.pricing` and `splitprobe.orders` (not `shop.*`),
which keeps every Worker the run creates under `splitprobe-*` on the shared account. Scratch account, `CLOUDFLARE_API_TOKEN` and
`CLOUDFLARE_ACCOUNT_ID` set, `--env split` so nothing touches `default`. Version `v1` is first
deployed with `bynk deploy --env split --yes`; the edit for `v2` adds an `Option` field to `Quote`'s
response (compatible in both directions: a caller that expects it can be served by a callee that
does not send it, and the reverse) and changes the route's body marker.

**The project's sources.** `splitprobe` is two files and a manifest; the live check had to reconstruct
them, so they are here, and both versions below build with `bynk build` (checked on 11 December 2026).

`bynk.toml`:

```toml
[project]
name = "splitprobe"
version = "0.1.0"
```

`src/splitprobe/pricing.bynk`, `v1`:

```bynk
context splitprobe.pricing

exports transparent { Quote }

type Quote = { amount: Int, marker: String }

service price {
	on call(sku: String) -> Effect[Quote] by Caller {
		Quote { amount: 100, marker: "v1" }
	}
}
```

`src/splitprobe/orders.bynk`, `v1`:

```bynk
context splitprobe.orders

consumes splitprobe.pricing as Pricing

service api from http {
	on GET("/") () -> Effect[HttpResult[String]] by v: Visitor {
		let q <- Pricing.price("widget")
		Ok("pricing_version=\(q.marker) orders_version=v1")
	}
}
```

**The edit for `v2` (E1)** gives `Quote` a `note: Option[String]` (compatible both ways), and changes
the markers: in `pricing.bynk`, `type Quote = { amount: Int, marker: String, note: Option[String] }`
and `Quote { amount: 100, marker: "v2", note: None }`; in `orders.bynk`, `orders_version=v2`. §11.4 uses
the same edit. A later `v3` edit changes the two markers again (`"v3"`, `orders_version=v3`).

| # | Command | Expected |
|---|---|---|
| L1 | `bynk deploy --env split --percentage 10 --dry-run --format json` | exit 0; `splits` has two entries, state `would_start`, callee first; `refusals` empty |
| L2 | `bynk deploy --env split --percentage 10 --yes` | exit 0; order pricing then orders; `bynk.deploy.lock` has two `splits` entries at `percentage = 10`; `wrangler deployments status --name splitprobe-…` shows each Worker's two versions at 90/10 |
| L3 | 200 requests to the route | between ~5% and ~15% carry the `v2` marker (random per request; assert a wide band, not 10%); every response is 200; no 409 from the contract |
| L4 | `bynk tail --env split --all --format json` during L3 (a multi-context project needs `--context` or `--all`) | events carry `version`; both ids appear |
| L5 | `bynk deploy --env split --percentage 50 --yes` | exit 0, no upload (no `Uploaded` line in the output, and the candidate version ids in `bynk.deploy.lock` unchanged; `bynk` does not print its wrangler calls), ledger `percentage = 50` |
| L6 | `bynk deploy --env split --yes` (plain, build unchanged or changed) | exit non-zero, `bynk: error: bynk.split.open: …` in the output (the code is printed), ledger and account unchanged |
| L7 | change `Quote` to a breaking shape, `bynk deploy --env split --percentage 10 --dry-run` | refused, `bynk.split.contract_breaking`; nothing uploaded; revert the edit |
| L8 | `bynk deploy --env split --promote --yes` | exit 0; each Worker at one version at 100%; `splits` empty; ledger's `WorkerRecord` has the candidate's contracts; 200 requests all `v2` |
| L9 | edit to `v3`, `--percentage 10 --yes`, then `bynk revert --env split --yes` | exit 0; each Worker back to the version before the split at 100%; the ledger has no `splits`; 200 requests all `v2` |
| L10 | edit to `v3`, `--percentage 10 --yes`, kill `bynk` during the second Worker's `versions deploy` | the killed run exits non-zero; re-run the same command: it completes cleanly, with no second upload for the first Worker |
| L11 | with `v3` at 10%, add a queue consumer to `splitprobe.orders`, `--percentage 10 --dry-run --format json` | `bynk.split.unsupported_surface` naming the consumer. Remove it |
| L12 | `bynk revert --env split --yes` to close L10's split (a plain deploy is refused while one is open, D5). Then add an agent (`Counter`, one handler) to `splitprobe.orders` and run an ordinary `bynk deploy --env split --yes` (this records its surface). Then edit only a handler **body** and run `--percentage 10 --yes` | exit 0; `splits` has the Worker; 50 object names each keep one marker over three rounds |
| L13 | with L12's split open, change that agent's handler **signature** (or add a state field), `--percentage 10 --dry-run --format json` | refused, `bynk.split.agent_surface_changed` (and `agent_schema` for a state field with a version advance); nothing uploaded. Revert the edit |
| L14 | `bynk deploy --env split --promote --yes` to close L12's split. Then add a cron to `splitprobe.orders` in an ordinary deploy, change only the route body, and run `--percentage 10 --yes` | exit 0 with a `bynk.split.cron_both_versions` **warning** printed in the output (`bynk: warning: bynk.split.cron_both_versions: …`), not a refusal; the split is open. (A dry run that changes the cron's schedule instead is refused `bynk.split.unsupported_surface`, changed trigger set) |
| L15 | with L14's split open, `bynk deploy --env split --secret X --yes`, where `splitprobe.orders` reads `X` with `Secrets.get("X")` | refused by Bynk before wrangler is called, `bynk.split.open` then `bynk.split.secrets` |
| L16 | clean up | `bynk revert --env split --yes` to close L14's split, then `wrangler queues consumer remove` for any queue consumer first, then `wrangler delete` each `splitprobe-*` Worker, then the queue (the coordinator, by hand); `bynk.deploy.lock` for `--env split` removed |

L3's assertion is deliberately a band: per-request routing is random (§2.1).

### 11.4 Live check, part 3: contracts across versions (D11; the coordinator's script)

For bynk-lang/bynk#5318, with P13 and P16 folded in. Run on the Scratch account only, with the §11.3
project (`splitprobe.pricing` the callee, `splitprobe.orders` the caller, `--env split`), after the
D11 slices (#5330, #5331, #5337) are in the `bynk` being run. Nothing here is run by the lane that
wrote it. A Worker's directory name is its context's with `-` (`splitprobe-pricing`, `splitprobe-orders`),
which `--worker` takes; its script on the account is `splitprobe-<context>-…` as `bynk deploy` prints it,
and the commands below write `PRICING` and `ORDERS` for those scripts.

**Setup.** `v1` deployed with `bynk deploy --env split --yes`, no split open, no
`bynk.contracts.lock`, a clean `git status`. **Edit E1** (the contract change, compatible in both
directions): add `note: Option[String]` to `Quote`'s response in `splitprobe.pricing`, and change the
route body marker in both Workers to `v2`. The route returns `pricing_version` and `orders_version`.
A request loop is `for i in $(seq 200); do curl -s "$ROUTE"; done`, run twice (random per request:
assert bands, never exact shares, §2.1). `bynk tail --env split --all --format json > tail.json` runs
alongside every traffic row; a `wrangler tail PRICING --format json > pricing-tail.json` too for C2.
Each version's variables are read from the REST version record (`GET
/accounts/<id>/workers/scripts/<script>/versions/<version id>`, the bindings), as the probes did.

| # | Step | Expected |
|---|---|---|
| C0 | after E1, before any split: `git status`; note that `bynk.contracts.lock` is absent | baseline |
| C1 | **L1 re-run, plan.** `bynk deploy --env split --percentage 10 --dry-run --format json` | exit 0; `splits` has two entries, `would_start`, callee first; the pricing entry carries `lock_changed` (file `bynk.contracts.lock`, one entry added) and `effective_share` `{percentage: 19, basis: "calculated"}`; the orders entry carries neither; `refusals` empty; no `bynk.contracts.lock` written; no upload |
| C2 | **L2 re-run.** `bynk deploy --env split --percentage 10 --yes` | exit 0, pricing first; stderr says `bynk.contracts.lock changed: 1 accepted contract(s) added for …pricing; commit it`; the lock file now holds one entry under `[accepts."splitprobe.pricing"]`; `bynk.deploy.lock` has both `splits` entries at 10, pricing with `accepts` (one hash, the one orders' stable expects), orders with `pins` naming pricing's candidate version id; orders' **candidate** version carries `BYNK_SPLIT_PINS` = `{"<PRICING>":"<that id>"}` and orders' **stable** version carries none; commit the two files |
| C3 | **L3 re-run, P16 at 10%, P13.** 200 requests twice at 10%, with the tails running | every response is 200; no 409 and no `ContractMismatch` in either tail; orders `v2` between 5% and 15%; the pricing candidate's marker between 10% and 30% (predicted 19%, measured 17.3% on 10 December); of the responses with `orders_version` = `v2` **all** have `pricing_version` = `v2` (the pin); `pricing-tail.json` shows the candidate-caller calls with a `cloudflare-workers-version-overrides` request header, or, if the tail redacts it, record that (P13: nothing depends on it) |
| C4 | **P16 at 50%.** `bynk deploy --env split --percentage 50 --dry-run --format json`, then `bynk deploy --env split --percentage 50 --yes`, then 200 requests twice | the dry run's pricing entry carries `effective_share` `{percentage: 75, basis: "calculated"}` (both Workers at 50%); the deploy exits 0 with no upload (the candidates' version ids in `bynk.deploy.lock` unchanged); all responses 200; the pricing candidate's marker between 65% and 85% (predicted 75%, measured 75.8%) |
| C5 | `bynk revert --env split --yes` | exit 0, callers first; no `splits`; the lock entry C2 added is gone and nothing else changed (`git diff bynk.contracts.lock` shows only that removal, and because the lock held nothing else the file is **deleted**, not left with an empty `[accepts]` table, #5393); commit |
| C6 | **L3a, a callee-only split.** `bynk deploy --env split --percentage 10 --worker splitprobe-pricing --yes` | exit 0; the lock entry is added and reported; orders is not uploaded or routed (`wrangler deployments status` for ORDERS unchanged); 200 requests twice: every response 200, no 409; the pricing candidate's marker between 5% and 15% (no pinned caller here, so about 10%, not 19%); `effective_share` was absent from the plan |
| C7 | **L3b.** `bynk revert --env split --yes`, then `bynk deploy --env split --percentage 10 --worker splitprobe-orders --dry-run --format json` with E1 applied to orders only while pricing's live stable still provides the old contract | refused, `bynk.split.contract_callee_fixed`, naming the pair; nothing uploaded; revert the edit |
| C8 | **L3c, both split.** E1 again; `bynk deploy --env split --percentage 10 --yes`; 200 requests twice | as C2 and C3; of the responses with `orders_version` = `v2` every one has `pricing_version` = `v2`; those with `orders_version` = `v1` have `pricing_version` = `v2` about 10% of the time |
| C9 | **L3d.** `bynk revert --env split --yes`; `bynk deploy --env split --percentage 10 --yes` and kill `bynk` during ORDERS's `versions deploy` (as L10); run the same command again | the killed run exits non-zero; the rerun completes with no second upload for either Worker; `bynk.deploy.lock`'s orders `pins` equals the id pricing's candidate has; orders' candidate variable names that id |
| C10 | **L3f.** with C9's split open, `bynk revert --env split --worker splitprobe-pricing --dry-run` | refused, `bynk.revert.split_pinned`, naming `splitprobe-orders` to revert first; nothing changes. Then `bynk revert --env split --yes` (callers first) closes both |
| C11 | **L3e and P14.** edit to `v3`; split both (`--percentage 10 --yes`); `bynk deploy --env split --promote --yes`; then edit pricing's body only and run `bynk deploy --env split --percentage 10 --worker splitprobe-pricing --dry-run --format json` | after the promote, `bynk.deploy.lock` records `pins` on orders' own Worker record; the dry run carries a `bynk.split.pin_baked` **warning** naming `splitprobe-orders`; exit 0 |
| C12 | `bynk deploy --env split --worker splitprobe-orders --yes` (ordinary, clears the pin), then the same dry run | no `pin_baked` warning; orders' live version carries no `BYNK_SPLIT_PINS`. Then an ordinary `bynk deploy --env split --worker splitprobe-pricing --yes` with 200 requests: all 200 (an old pin, if one were left, names a version outside the deployment and is ignored, P14) |
| C13 | clean up as L16, and `bynk.contracts.lock` and `bynk.deploy.lock` for `--env split` removed | the Scratch account holds no `splitprobe-*` Worker |

**Recording.** Each row's result goes beside the table in this section (pass, or the output that
differs), and the summary on #5318 and #5135. A row that fails is a finding for the lane that
built the slice it exercises: C1 and C2 are D11-1 and D11-2, C3 and C4 are D11(d), C6 and C7 are
D11-1 and D11-2, C9 is D11-2's `pin_stale` and resume path, C10 and C11 are D11-3. Nothing here
requires a deploy from anyone but the coordinator.

## 12. Decisions

A, B and C were ruled by the maintainer (recommended options) and are folded into §4, §5.2 and
§6. **D1–D10 were ruled on 7 December 2026: D1 option 1 (the recommended one), D2–D10 as
recommended.** Each states the ruling, the reasoning, and what was rejected.

### D1. Which Workers can split in v1 — **Ruled** (maintainer, 7 December 2026: option 1)

The probes changed this question. P1 and P2 show an agent-hosting Worker with an unchanged class
set **can** be uploaded and split, with each object pinned to one version; P5 and P6 show crons and
queue consumers run on **both** versions.

**Ruled, option 1:** allow agent Workers whose **class set, schema version, storage layout and
surface hash are all unchanged** (§6.1, §6.3), and refuse a change to any of them; allow a Worker
with an unchanged cron set **with a warning**; refuse queue consumers, event publishers, email,
containers, static assets and other bindings. The surface hash is new (slice 2b), and a stable
deployed before it records none, so a first split needs one ordinary deploy to record it
(`bynk.split.agent_surface_unknown`, the unknown-is-a-refusal rule). *Why:* P1 and P2 remove the
Cloudflare-side objection, and the remaining hazard is Bynk's own and checkable: a changed schema
or handler surface is exactly what a hash and the existing schema version can catch. *Why crons yes
and queues no:* a cron firing runs once on one version, like a request routed by percentage, and
carries no wire contract; a queue message crosses from a producer on one version to a consumer on
either, and Bynk records no payload shape for a plain queue, so the same check cannot be made.

**Rejected (option 2), the conservative one:** keep refusing every Worker that hosts an agent,
and refuse crons too, in v1, relaxing later. It needs no surface hash and ships sooner, and it
makes v1 useless to a project whose every context hosts an agent (the common Bynk shape).

*Also rejected:* **a flag per construct to accept the skew** (an assertion is for a fact the user knows
and Bynk cannot, like "these migrations are additive"; for an agent the user cannot know which
version an object reaches); **allow everything Cloudflare does not forbid** (inverts Decision C);
**allow agents with no surface hash** (two builds with different handlers meeting on one object is
exactly the unknown that revert refuses). *Open risks under option 1, not decisions:* a restarted object's version is
inferred, not observed (§2.3 item 5), and a changed class set was not probed (§13).

### D2. Wrangler, not REST — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** `wrangler versions upload`, `versions deploy` and `deployments status` through
`CloudflareApi`, as the push and rollback already are (ADR 1075 keeps them on wrangler), with the
version id read from `WRANGLER_OUTPUT_FILE_PATH` (NDJSON: each line parsed, filtered on `type`,
**measured**, P8). *Rejected:* the REST versions and deployments
API (a new write surface for a feature that wrangler covers; the listing stays on what it uses
today).

### D3. No ledger version bump; the account is the truth — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** §4.2. *Rejected:* **`version = 2` while a split is open**, as for moves (H11): it
would stop a teammate on an older bynk from deploying an unrelated Worker, and the hazard it
prevents (a dropped record) is covered by the account read; it can be added later without
breaking anything, since an older bynk would then refuse, which is only stricter. **Recording
nothing and reading the account every time** (a CI checkout would have no `--plan` view, and
the extension needs the offline one).

### D4. Percentages — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** one integer, 1–99, the same for every Worker in a run; `0` and `100` refused
(`--promote` is 100, `bynk revert` is 0); the same build with a new `N` adjusts; a different build
is `bynk.split.open`. **(Measured, P3)** Cloudflare accepts fractions and `100/0`, so this is
Bynk's own rule, chosen for one simple control and unambiguous verbs; there is no platform reason
for it, and it can be loosened later without breaking anything. *Rejected:* decimals (accepted by
Cloudflare, but one more thing for a UI and a ledger to carry for no stated need); per-Worker
percentages (the VS Code view has one control; add later); a 0% candidate (useful with the
`Cloudflare-Workers-Version-Overrides` header, which P9 shows works on `fetch`; a follow-on).

### D5. A plain deploy while a split is open — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** refuse (§8.4). *Rejected:* **replace** (ends a split with a full rollout without the
user choosing it, and loses the candidate on the account's side without the ledger's knowing);
**promote implicitly** (changes the meaning of the same command); **adjust implicitly** (a
different build is a different candidate).

### D6. Promote without a rebuild, through `versions deploy` — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** §8.1: the candidate already on the account, re-judged, no build tree. *Rejected:*
`wrangler deploy` of a fresh build (a different build to the one watched at 10%); promoting
without re-running the contract check (the set of versions that can meet changes when the stable
leaves).

### D7. Revert during a split — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** §8.2: back to the stable by `versions deploy`, only the split Workers in a plain
`bynk revert` while any split is open, the old project-wide behaviour behind `--all`. *Rejected:*
`wrangler rollback` (the stable is not "the previous deployment"); reverting every Worker as
today (an unsplit Worker would be rolled back by a command a user meant for the split ones).

### D8. A half-failed split stops and is resumable, never auto-undone — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** §5.4. *Rejected:* automatic roll-back of earlier Workers (an action that can itself
fail, mid-traffic); all-or-nothing by uploading every Worker first and routing after (an upload
of Worker `k` that fails after `1..k−1` have no candidate leaves nothing exposed, which is
attractive, and is a possible refinement: upload all candidates, then route in order. It does not
remove the half-way case in the *routing* step, which is the one that matters, and it holds
uploaded versions the user may never route).

### D9. Secrets while a split is open — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** a Bynk-level refusal (`bynk.split.secrets`) of a split run, or a plain deploy on a
split Worker, that would set, rotate or delete a secret, **before** wrangler is called, with a
message saying why. **(Measured, P7)** Cloudflare itself refuses a plain `secret put` while a split
is open, so the refusal protects nothing Cloudflare would let through; its job is a clear message
and an exit before any other step (an upload, a migration) has run. *Rejected / deferred:*
`versions secret put`, which succeeds and makes a **third** version outside the split
(`triggered_by: create_version_api`): neither serving version has the new secret, and a deployment
holds at most two versions, so using it would need a new deployment to carry it, which is a
different feature. It can be revisited as "set secrets as part of the candidate" once a version
captures its secrets (P7 did not measure whether the candidate inherits them).

### D10. CLI surface and exit codes — **Ruled** (maintainer, 7 December 2026: as recommended)

**Recommend** §5.1: two flags on `deploy`, `revert` extended; **no new exit codes**: `0` success,
`1` on any refusal or failure, as `deploy` and `revert` do (`ExitCode::FAILURE` in
`plan/run.rs`), with the reason in the `bynk.split.*` entry. A `--format json` plan is printed
before any step runs (as a deploy's is), and a client re-reads `bynk deploy --plan --format json`
afterwards for the new state; there is **no second document** on stdout, which keeps the
one-document rule of #2472. `bynk revert --format json` and `bynk deploy --promote --format json`
print the revert-shaped plan (`ok`, `workers[].checks[]`, ADR 1098) with `"action"` set to
`"promote"` or `"revert"`. *Rejected:* a new `bynk split` command (three verbs the issue already
put on `deploy` and `revert`); a streaming event feed (nothing in deploy has one today; the
extension polls the plan).

### D11. Contracts across versions in a split — **Ruled** (maintainer, 10 December 2026; bynk-lang/bynk#5284, option 2)

**Status.** The maintainer ruled on 10 December 2026 that option 1 ships first (refuse a split that
changes a contract, `bynk.split.contract_changed`) and that option 2 is the real fix, and then
**ruled D11 as proposed**, with the answers recorded under "Rulings on the open questions" below.
Nothing here is built.

**Staging.** D11-1 (the callee accepts, slice (a)) and D11-2 (the pins, (b)) are unblocked: the
coordinator ran probes P13 to P18 on Scratch on 10 December 2026 and their results are in the
table at the end of D11. The live L3 re-run still follows the last slice. A statement is marked
**(docs)** when it comes from the Cloudflare pages read on 10 December 2026, **(code)** when it
comes from the Bynk source named, **(measured)** only when a probe in §11.2 measured it, and
**(not measured)** when it is a design claim or a calculation that no probe has checked. The
probes that would settle the rest (P13 to P18) are listed at the end of D11.

**The problem.** A split serves two versions of each split Worker at once, so a caller `C` or `C'`
(candidate) can meet a callee `S` or `S'` in all four combinations (§6.2, P9). The callee refuses a
caller whose hash is not its own or recorded as accepted (**code**: `call.rs`). Of the four pairs:
`(C, S)` and `(C', S')` agree already. `(C, S')` fails unless `S'` accepts `C`'s older hash.
`(C', S)` fails and **cannot** be fixed on the callee, because `S` is already deployed and cannot
learn a hash it was not built with. So the fix has two halves: make `S'` accept the stable callers,
and stop `C'` ever reaching `S`.

#### (a) The candidate callee accepts the stable callers' compatible hashes

When a Worker is split, its candidate is **built** with the older contracts its live callers were
compiled against, for every service whose hash differs, exactly as `--accept-compatible-skew` does
today:

1. Before the build, `shapes_to_accept` runs over the callee's skews against its **stable callers**
   (each Worker's recorded `expects`, from the ledger, and the `foreign` callers' recorded
   contracts, I4). It keeps those the classifier (`contract_compat::check_call`) calls
   **compatible**. A breaking one, or one with no recorded shape, is refused as it is today
   (`bynk.split.contract_breaking`, `bynk.split.contract_unknown`).
2. The shapes are written to `bynk.contracts.lock` (`record_accepted`), the callee is rebuilt
   (`rebuild`) so the candidate carries them, and the manifest is read again, as the existing flag
   does. The candidate then uploads, as §5.2 step 3.
3. **Where it is recorded.** The lock is the **build's input** (the emitter reads `accepts` from it;
   **code**: `bynk_project::contracts_lock`), so the entries must be in `bynk.contracts.lock`; no
   new channel into the build is needed. The lock stores shape *texts*, not hashes. What the lock
   cannot say is *which entries this split added*, so the split's ledger entry gains one optional,
   defaulted field, `accepts = { "<context>" = { "<service>" = ["<hash>", …] } }`, listing only the
   entries the split **added** (not ones already there), by hash (the shape text is already filed in
   `contract_shapes`). That provenance is what makes the cleanup below exact. A ledger with no split
   still writes byte-identically (§4.2). **Order.** The provenance is written **before** the lock
   is: the split entry is first written (with `accepts`, `percentage = 0` and no `candidate` yet)
   immediately before `record_accepted`, and gains `candidate` at §5.2 step 3 after the upload. A
   run that stops between the two leaves a ledger entry that names exactly the entries the lock
   may or may not hold, so a resume or a revert acts on `accepts`, whether or not each entry
   reached the lock, and no entry can be mistaken for one that was already there. This needs the
   ledger to allow a split entry with no candidate; today's format has none (ruled: ruling 6).
4. **Cleanup at promote.** Nothing is removed. A caller that was not split (its build equals its
   stable, §5.3) keeps sending the old hash after the callee is promoted, and the promoted callee
   must keep accepting it until that caller is redeployed. This is what `--accept-compatible-skew`
   means already ("this callee then answers its live callers until they are redeployed"). The
   split's `accepts` field is dropped with the split entry, the lock entries stay and become
   ordinary accepted contracts, and the existing "accepts … that no live caller was compiled
   against" notice (`unused_accepted`) at a later deploy is what tells the user to remove one. The
   promoted callee already carries them (promote does not rebuild, D6), so no write to the lock is
   needed and a fresh CI checkout can promote.

   **The lock change must be committed.** Starting a split edits a file the user commits. The CLI
   says so: the text report prints `bynk.contracts.lock changed: <n> accepted contract(s) added for
   <worker>; commit it`, and the JSON document carries `lock_changed: { "file": …, "added": […] }`.
   If a CI checkout runs the start and never commits the change, the account is right (the
   promoted callee carries the accepts) but the source of truth is not: the callee's **next ordinary
   build** drops them while an unsplit caller still sends the old hash, and the skew gate then
   refuses with a message that does not mention the split. To avoid that confusing refusal the
   promote also reports `lock_changed` again if the lock on disk lacks the accepts the ledger
   recorded. A clean, committed lock is **not** required before a split starts (ruling 1); the report is what tells the user.
5. **Cleanup at revert.** The candidate is gone, so its build input should be too. `bynk revert`
   removes exactly the entries in the split's `accepts` from `bynk.contracts.lock`, leaving entries
   that were there before the split alone, so the lock returns to what it was. If the lock cannot be
   written, revert reports it after the account is already reverted and says which entries to
   remove; the entries are inert (the next build of that callee would accept hashes no live caller
   sends), never unsafe.

*Rejected for (a):* **ledger only, no lock write** (the build would need a new input for temporary
accepts, and a promote would have to copy them into the lock anyway, since an unsplit caller still
needs them; ruling 1, which keeps the lock); **accepting every hash** (turns a skew check into a no-op).

#### (b) A candidate caller pins its callee's candidate

**The pin rule.** A candidate caller `C'` pins its callee's candidate on **each edge whose contract
changed** (the hash `C'` expects differs from the hash the stable `S` provides) and whose callee
is split. An edge with identical hashes in both versions is not pinned: nothing needs it, and a
split that changes no contract stays byte-for-byte what it is today (no variable, no header).
(b), (c), (d) and the tests below all use this one rule. A candidate caller on a changed edge must
reach only `S'`:

1. **The mechanism.** On each call, `C'` sets `Cloudflare-Workers-Version-Overrides:
   <callee script name>="<S' version id>"` on the request it passes to `binding.fetch`
   (**docs**: Dictionary Structured Header, key the Worker's name, value the version id as a quoted
   string; set on a subrequest through a service binding). **(measured, P9)**: a caller-set override
   on a service-binding `fetch` pinned the callee, 30 of 30. The override only works for a version
   **in the callee's current deployment**; otherwise it is ignored and routing falls back to the
   percentages **(docs)**. So the callee must be routed before the caller (§5.2 already orders callee
   before caller), and an ignored override is the failure mode to measure (P15).
2. **How `C'` learns `S'`'s version id.** The id exists once the callee's candidate is uploaded
   (§5.2 step 3, recorded in the ledger as `splits.<callee>.candidate`) and the callee goes first
   (H8). `C'`'s `versions upload` therefore sets one more plain-text variable beside
   `BYNK_DEPLOY_FACTS` (same channel: `--var NAME:value`, P10), **`BYNK_SPLIT_PINS`**, a JSON object
   from each pinned callee's **script name** (the structured-header key Cloudflare matches) to its
   candidate's version id (as built in #5316; one header value carries every pin, P17). No rebuild
   is needed: the id is a variable at upload, not code. It is set **only when a candidate is uploaded**,
   so a stable version uploaded by an ordinary deploy never pins; a promote does not re-upload, so a
   **promoted caller keeps its pins** (the stale-pin case below; `pin_baked` warns at the callee's
   next split, as built in #5317).
3. **The emitter change.** `callServiceCore` (and the `Outcome` path that shares it) in
   `bynk-emit/runtime/src/boundary.ts` adds the header when `env.BYNK_SPLIT_PINS` names the callee's
   context, and does nothing otherwise, so every build without a pin is unchanged in behaviour (its
   emitted runtime changes, so the runtime goldens move). `bynk dev` sets no variable and sends no
   header.
4. **Does the signature cover it?** **No, and it need not (code).** `signingInput` is `scheme`,
   `caller`, `callee`, `method`, `path`, `contract`, `wire`, `timestamp` and `bodyDigest`
   (`boundary.ts:signingInput`); `X-Bynk-Caller`, `X-Bynk-Contract`, `X-Bynk-Wire` and `traceparent`
   travel beside it, and the last is already unsigned metadata. The override is read by Cloudflare's
   router, not by the callee, and can only choose between the two versions already in the
   deployment; a client can already send one to a Worker's public route **(measured, P9: 20 of 20)**.
   Whether the header reaches the callee's `request.headers` is not stated **(docs)** and not
   measured (P13); nothing here depends on it.
5. **Recording.** The caller's split entry gains `pins = { "<callee worker key>" = "<S' version id>" }`,
   optional and defaulted, so a resume, a revert and the plan can see what is baked into the
   candidate.
6. **The invariant it gives.** With (a) and (b), every pair that can meet passes the existing strict
   check: `(C, S)` as today; `(C, S')` by (a); `(C', S')` by identical hashes (both built from the
   same source) and pinned; `(C', S)` does not occur for a request that carries no version override of
   its own. **A client that sends its own override** (P9 measured a client override naming two Workers
   pinning both, 20 of 20) could name the caller's candidate and the callee's stable; whether the
   header Bynk sets on the subrequest replaces or is merged with one that arrived on the client's
   request is **measured** (P18): a caller that sets the header wins and the client's is gone from the
   subrequest, so the runtime **sets** it on its own fresh request and never forwards one; the
   invariant holds for a client that sends its own override.

*Rejected for (b):* **the candidate caller claims the stable hash** (option 3 of the issue): it
weakens what `X-Bynk-Contract` says (#1826) and is not undone by a promote that does not rebuild
(D6). **Signing the override**: nothing in the callee reads it.

#### (c) Every case

Notation: callee `S`/`S'`, caller `C`/`C'`, split percentage `N` (the same for every Worker in a
run, D4).

| Case | What happens | What D11 requires |
|---|---|---|
| **Callee-only split** (the callers' builds are unchanged, so they are skipped, §5.3) | Only `C` exists; it meets `S` and `S'` unpinned, `N`% to `S'` | (a) only. `S'` is built accepting each caller's hash; no pin, no variable |
| **Caller-only split, no contract difference** (the callee's provided hash equals what `C'` expects) | `C'` meets `S` at the same hash | Nothing: allowed, as a split that changes no contract is today |
| **Caller-only split, `C'` expects a different hash than the live `S` provides** | `(C', S)` would fail, and `S` cannot change | **Refused**: a new `bynk.split.contract_callee_fixed` ("split the callee in the same run, or deploy it first with `--accept-compatible-skew`") |
| **Both split, edge changed** | All four pairs meet in principle | (a) for `S'`, (b) for `C'` (pinned, per the pin rule), callee first |
| **Both split, edge unchanged** | All four pairs carry the same hash | Nothing: no accept, no pin, `S'` serves `N` |
| **A caller that binds two split callees** | `C'` pins each | `BYNK_SPLIT_PINS` has one entry per split callee, in one header value (**measured**, P17: two keys both hold) |
| **Foreign callers** (I4) | They are not split and cannot be pinned; they meet `S` and `S'` by percentage | Their recorded hashes are accepted by `S'` in (a); one with no recorded shape stays `contract_unknown` |
| **A group** (one script, several contexts) | A group splits as one script; calls between its members are not service-binding calls | Pins and accepts are per *service of the callee's contexts*; the header names the script. Contract skew between members is never counted (§6.5) |
| **Resume after a half-failed split (D8)** | Callee uploaded but not routed (`percentage = 0`), callee routed and caller untouched, or caller uploaded but not routed | The callee is always routed before the caller uploads, so a caller's pin names a version already in the deployment. A resume that finds the caller's candidate uploaded reads `BYNK_SPLIT_PINS` back from the version (as the facts are, P10) and refuses, `bynk.split.pin_stale`, if it names a callee candidate other than the recorded one. A callee routed with the caller untouched is a **safe** state: `(C, S')` is covered by (a) |
| **Adjust** (§7.2) | `N` changes; no upload | The version ids do not change, so pins and accepts stay correct. Only the shares of D11(d) change |
| **Promote without a rebuild (D6)** | The candidate becomes 100% | Callee first (deploy order). `C` still meets `S'` (accepted); `C'` pinned to `S'`, which is now the only version. After both are promoted the baked pin names the live callee: harmless. **A pin does not expire**: it is a variable of the promoted version. Cloudflare ignores an override for a version outside the current deployment **(docs)**, so after the callee's *next* ordinary deploy the stale pin is ignored. After a *later split* of the callee in which the old pin's version is the then-stable, the pin would send every call from that caller to the stable and starve the candidate of its traffic. The ledger therefore records `pins` on the promoted caller's `WorkerRecord`, and a later split of the callee warns, `bynk.split.pin_baked` (a warning, ruling 2; its message tells the user to redeploy the caller to clear the pin). Ruled: a warning, not a refusal (ruling 2) |
| **Revert** | Callers first (existing order, §8.2) | A callee reverted **while a pinned candidate caller is still split** would leave `C'` pinned to a version outside the deployment, so the override is ignored and `(C', S)` returns. **Refused**: `bynk revert --worker <callee>` while a candidate caller pins it names the caller to revert first (`bynk.revert.split_pinned`); the default project-wide order (callers first) is fine. The lock entries the split added are removed (a(5)) |
| **A different Worker deployed while a split is open (D5)** | `X` is not part of the split but calls a split callee `S/S'`, or is called by a split caller `C/C'` | `X`'s new `expects` hash must be identical to, or already accepted by, **both** `S` and `S'` (the candidate is built already and cannot gain an entry), else `bynk.split.contract_not_accepted`. `X` as a *callee* of a split caller is judged as today by `--accept-compatible-skew` against **both** `C` and `C'`'s recorded hashes |

#### (d) The traffic-share consequence, and what the docs must say

*(Calculated from the routing rule and **measured** in P16: 17.3% at N = 10%, 75.8% at 50%.)* With every pair of
the split at `N`%, on a **changed edge** (an unchanged edge is not pinned and `S'` serves `N`), the callee's candidate `S'` serves, of the calls that come from the project's own
callers, `N` (from candidate callers on a changed edge, which always pin) `+ (1 − N)·N` (from stable callers, which meet
`S'` at `N`) `= N(2 − N)`: about **19% at 10%** and **75% at 50%**, not `N`. A stable caller's
request can therefore be served by the candidate callee, so a defect in `S'` reaches requests that
began on the stable caller, and an error rate on the candidate **callee** is higher than `N`.

The docs (the gradual-deployments guide and the reference, §9) must say: the candidate callee's
share is **larger than its percentage** whenever a caller of it also splits; the percentage governs
each Worker's own routing, not the load a callee takes from its callers; a callee also reached
directly (a public route) is routed by `N` for that traffic; read the two error streams by
`version` in `bynk tail` (§8.3), on the callee as well as the caller; and a request that starts on
a stable caller may still run candidate callee code.

#### (e) Lifting option 1's `bynk.split.contract_changed`

Option 1 refuses any edge whose hash differs between versions that can meet. D11 replaces it
with the narrower conditions above, in this order for each edge:

1. **Breaking** pair, or **no recorded shape**: refused as today (`contract_breaking`,
   `contract_unknown`).
2. **Identical hashes** everywhere (no contract difference): allowed, no accept and no pin (the
   pin rule in (b): only a changed edge pins).
3. **Compatible but different**: allowed only when (i) the callee is being split in this run, or is
   already split, so `S'` exists to accept (a) and to be pinned (b). A candidate caller is never
   split without its callee being split first (§5.2 order, and the refusal when (i) fails), so the
   pin can always be set. When (i) fails the refusal is `bynk.split.contract_callee_fixed`. When the
   callee is **already split** but its candidate does not accept, and does not itself provide, the
   hash this caller expects (the callee's source changed after its split started, so `S'` was built
   earlier), the refusal is `bynk.split.contract_not_accepted`, the same code as in (c). When a
   foreign caller's hash cannot be accepted, `contract_unknown`.

`bynk.split.contract_changed` is **removed** (its `bynk explain` page redirects to the three codes
above, as a retired code does elsewhere). `contract_callee_fixed`, `pin_stale`, `pin_baked`,
`contract_not_accepted` and `bynk.revert.split_pinned` are new, each with its own `explain` page.

#### (f) Tests, and suggested slices

*Offline* (the recording fake, §11.1): the four-way check's table extended with a row per case in
(c), each asserting the **exact** wrangler arguments (`versions upload --var BYNK_SPLIT_PINS:…` on
a candidate caller on a changed edge only, none on a stable caller and none on an unchanged edge); the ledger round-trips `accepts` and `pins`, and a
ledger with no split is byte-identical; a golden for `boundary.ts` showing the header is added only
when the variable names the callee and never otherwise; an emitter test that a candidate callee
carries the stable callers' hashes in `accepted_contracts`; `bynk.contracts.lock` after start,
after promote (unchanged) and after revert (restored, an entry the split did not add untouched);
`pin_stale` from a read-back variable that disagrees with the ledger; `split_pinned` for a callee
revert; every refusal in (e).

*Live* (the coordinator, on Scratch; **L3 re-run, #5135**): L3 as written (two contexts, `Quote`
gains an `Option` field, 10%, 200 requests twice) must now pass: every response 200, no 409 in
`bynk tail --all`, and a share of the `v2` marker near `N(2 − N)` for the callee's version rather
than `N`. New rows: **L3a** a callee-only split (stable callers meet the candidate callee, no 409);
**L3b** `--worker <caller>` alone with a changed expectation is refused (`contract_callee_fixed`);
**L3c** both split with the candidate caller's calls all landing on the candidate callee (the
callee's `version` in `tail` for every request that has the caller's candidate); **L3d**
interrupt the caller's `versions deploy`, resume, and check the pin; **L3e** promote then deploy
the callee again and check the old pin is ignored (this is also P14); **L3f** revert of the callee
alone is refused while its caller is split.

*Suggested slices, if ruled* (each its own PR, with a pending file and the live check after the
last): **D11-0 probes** P13–P18 (below, the coordinator, no code). **D11-1 callee accepts (a)**: the
build with the accepted hashes, `accepts` in the ledger, the start and revert cleanup, the
callee-only and the stable-caller halves of (e); needs no runtime change. **D11-2 pins (b)**: the
`boundary.ts` header, `BYNK_SPLIT_PINS` at upload, `pins` in the ledger, the resume read-back, the
caller-only and both-split cases, and the removal of `contract_changed`. **D11-3 promote and
revert rules**: `pin_baked`, `split_pinned`, `contract_not_accepted`, and the `explain` pages.
**D11-4 docs** (§9, with (d)) and the live check's L3 re-run and L3a to L3f.

#### Rulings on the open questions (maintainer, 10 December 2026)

1. **Temporary accepts live in `bynk.contracts.lock`**, with provenance in the ledger's `accepts`,
   as proposed. A clean, committed lock is **not** required before a split starts. The
   `lock_changed` report at start, and again at promote when the lock on disk lacks the entries,
   stays.
2. **A stale baked pin is a warning** (`bynk.split.pin_baked`), whose message tells the user to
   redeploy the caller to clear it. Revisit if P14 shows Cloudflare does not ignore an override
   naming a version outside the deployment.
3. **The rule: anything that would cause a 409 or a wrong pairing at run time refuses; anything
   that only skews traffic warns.** Refusals: `bynk.split.contract_callee_fixed`,
   `bynk.split.contract_not_accepted`, `bynk.split.pin_stale`, `bynk.revert.split_pinned`.
   Warning: `bynk.split.pin_baked`.
4. **The plan JSON carries the callee candidate's effective share**: an additive field, labelled
   as calculated (N(2 − N) on a changed edge), so the extension can show it.
5. **The size of a plain-text variable**: no ruling needed; P17 settles it.
6. **The split entry is written before the lock**, with `accepts` and no `candidate`. `candidate`
   is optional and defaulted, so there is **no ledger version bump** (consistent with D3).

#### Probes D11 needed (the coordinator, §11.2's kit; run on Scratch on 10 December 2026, wrangler 4.173.1)

| # | Probe | Settles | Result |
|---|---|---|---|
| P13 | Does the override header reach the callee's `request.headers`? (log it) | Whether the callee could ever see or log it; nothing in D11 depends on it | The override header reaches the callee's `request.headers`, verbatim. Nothing in D11 depends on it. |
| P14 | An override naming a version **outside** the deployment, after a promote, a revert and a redeploy, on a service-binding `fetch`: ignored, as the page says? | The stale baked pin (c, promote), and L3e | **Ignored**, with HTTP 200, when the version is outside the callee's deployment: 20/20 after a promote, 20/20 after a revert-style deploy, 15/15 and 15/15 after a fresh `wrangler deploy`; routed by percentage during a split. A stale baked pin errors nowhere; `pin_baked` stays a warning. |
| P15 | **Propagation.** Right after the callee's `versions deploy`, route the caller's candidate and send traffic: does any request reach the stable callee? The page says a location "ignores an override if its deployment does not yet include the requested version" | Whether a short window of `(C', S)` 409s exists, and so whether Bynk must wait between routing the callee and the caller | **No pinned call reached the stable callee**: 617 candidate-caller requests in 7 runs (2,700 in all), 0 non-200, both when the callee was routed first and back to back with load running (tightest gap about 3 s). No wait between routing the callee and the caller is required. |
| P16 | The callee candidate's share and the stable caller's share under pins at 10% and 50% | (d) | The callee candidate's share was 17.3% at N = 10% (predicted 19.0%) and 75.8% at 50% (predicted 75.0%); pinned calls went 100% to the candidate. (d) is confirmed. |
| P17 | Two override keys in one header; a second plain-text variable's size | The caller of two split callees; `BYNK_SPLIT_PINS` | Two keys in one header (`a="…", b="…"`, with or without a space) both hold; a callee with no key stays routed by percentage. The text-binding limit is **5,120 bytes per variable** (Cloudflare error 10054), no total limit seen across 14 × 5,000-byte variables. |
| P18 | A client request carrying an override that names the caller's candidate and the callee's stable: does the header the caller sets on the subrequest replace the client's, merge with it, or lose to it? | The invariant in (b)6 for a client that sends overrides | When the caller **sets** the header (`headers.set` or a fresh `Headers`) its value wins and the client's is gone from the subrequest; with `append` a duplicate key resolves to the last value; a caller that forwards the incoming headers passes the client's override through. So `callServiceCore` sets it on its own fresh request and never forwards one. |

Nothing here is a claim about behaviour no probe has seen: the pin working on a `fetch` is P9, the
rest is **(docs)**, **(code)** or marked **(not measured)**.

## 13. Questions still open after the probes

Resolved by the probes (7 December 2026), and by the maintainer's rulings on D1–D10 the same day: `versions upload` accepts an unchanged `exports` map
(P1); objects, new ones included, are pinned per object (P2); percentages are not limited to
integers by Cloudflare (P3); crons and queue consumers run on both versions (P5, P6); `wrangler
deploy` replaces a split and `secret put` is refused during one (P7); the output shapes (P8); all
four version pairs meet over RPC and `fetch` (P9); the facts variable round-trips (P10).

**Still unmeasured, each a probe for the coordinator or a risk a slice carries:**

1. **P11, a changed class set.** Does `versions upload` refuse a bundle that adds or removes an
   `[exports.*]` class, as the docs say? v1 refuses it on the docs (`bynk.split.classes_changed`).
2. **P12, routes and custom domains.** Does `versions upload` leave them alone as it does crons?
   (No zone on Scratch.) v1 refuses a changed trigger set on the assumption it does. Slices 3a and 3b-1 record the stable's cron set, routes and custom domains in the facts (`Facts::crons`, `routes`, `custom_domains`; the routes and domains come from the group's manifest entry, not the emitted config) and compare them as sorted sets. A changed set is `bynk.split.unsupported_surface`, and an unrecorded one `bynk.split.trigger_set_unknown`.
3. **True eviction.** A restarted object's version (P2 did not prove an eviction happened).
4. **Overrides on RPC.** Only `fetch` was tested (P9), and Bynk's calls are `fetch` (§2.2), so this matters only to a Worker's own RPC use. **D11's probes** (P13 to P18, at the end of D11) are the open items for contracts across versions.
5. **The facts variable's size limit.** 3996 characters round-tripped; the limit was not probed
   (`MAX_FACTS_BYTES` is 4000, and slice 2b adds `agent_shapes`, so the record grows).
6. **Whether a candidate inherits its secrets**, which decides whether D9's deferred alternative can
   ever work.
7. **The Bynk-specific agent surface. Settled by slice 2b (#5129).** The hash is one FNV-1a
   (`contract_hash`) per agent class, in `bynk-check/src/agent_surface.rs`, written to
   `bynk-contracts.json` as `agent_shapes` (`<context>.<Agent>` → hash) and copied into
   `Facts::agent_shapes`. The test is what decides whether one build can safely read or write
   state the other wrote, or call the methods the other serves, because an object can move between
   versions (when `p` is lowered, or on revert).

   **In:** the class name; the key type; the `store` fields as the schema lock records them (kind,
   structural type, refinements, per-path nodes with defaulted flags, `replaces` names), with each
   field's initialiser (a never-written field reads each build's own default, so an object moving between builds would see its value change) and storage annotations (`@indexed`, `@ttl`, `@retain`, `@bounded`: `STORAGE_LAYOUT` is one
   global number and does not cover them, and an index a build stops maintaining goes stale on a
   revert); every invariant and transition (they decide which states a build accepts, as
   refinements do); every `migrate from N`, its `old` record type **and its body**, rendered from
   the AST so comments and layout are not in it; every `on call` handler's name, parameter names
   and wire shapes, and return shape (the same walk contract hashes use).

   **Out:** handler bodies; `given` lists; agent-level and handler-level
   annotations (`@busyAfter`, `@cache`); the key's name; doc comments and trivia; handler order;
   the schema `version`/`floor` (already `Facts::agents`, checked by `bynk.split.agent_schema`).

   **Size (item 5).** About 43 bytes an agent: 8 agents in one Worker with typical `provides`,
   `expects`, ids and build grew the record from 533 to 879 bytes (+346) against the 4000 cap. A
   Worker with agents but no `on call` service now gets a `bynk-contracts.json`, which it did not
   before. If a record would exceed the cap only because of `agent_shapes`, `Facts::encode` writes
   it without them, so the version stays revertible; slice 3 reads the missing hash as
   `bynk.split.agent_surface_unknown`.
8. **Secrets at apply time (slice 4).** Slice 3b-1 plans `bynk.split.secrets` by reading the Worker's secret *names* (`GET …/secrets`, names only) and refusing a run that would set one: a secret the user supplied, a declared or mint-if-missing key (an actor's signing key or pepper, a foreign caller's secret, a managed edge key) the Worker lacks, or a list that cannot be read (failing closed). It never derives a refusal from declared names alone, so a Worker whose secrets are all present stays splittable. The account can change between the plan and the apply, so slice 4 must read the list again immediately before the upload and refuse in the same way.
9. **Candidate contract shapes at upload (slice 4).** `--promote` judges the candidate pair by the contract shapes the ledger files by hash (`contract_shapes`), since the candidate's own build is not on disk at promote time. Slice 4 must file the candidate's `provides_shapes` and `expects_shapes` into the ledger at the upload step (as a push does with `record_shapes`), or a promote reads a differing hash as `bynk.split.contract_unknown`.

### The rulings, one line each

All ruled on 7 December 2026 by the maintainer: D1 option 1, D2–D10 as recommended.

| # | Ruling | Rejected alternative |
|---|---|---|
| D1 | Allow agent Workers with an unchanged class set, schema, layout and surface hash (new hash, slice 2b); allow crons with a warning; refuse queue consumers, event publishers, email, containers, static assets and other bindings | Refuse every agent Worker and every cron in v1 (ships sooner, useless to agent-heavy projects) |
| D2 | `versions upload`, `versions deploy`, `deployments status` through wrangler, as push and rollback are | The REST versions and deployments API |
| D3 | No ledger version bump; `splits` is additive and the account is the truth | `version = 2` while a split is open, as for moves |
| D4 | One integer 1–99 for every Worker (Bynk's rule, not Cloudflare's); `--promote` is 100, `revert` is 0 | Decimals, per-Worker percentages or a 0% candidate |
| D5 | A plain `bynk deploy` is refused while a split is open | Replace the split (what Cloudflare does), or promote implicitly |
| D6 | Promote needs no rebuild, goes through `versions deploy`, and re-runs the checks | `wrangler deploy` of a fresh build |
| D7 | Revert during a split goes back to the stable by `versions deploy`; a plain revert touches only split Workers (`--all` for the old behaviour) | `wrangler rollback`, and reverting every Worker as before |
| D8 | A half-failed split stops, is recorded and resumes; never auto-undone | Automatic roll-back, or upload everything first and route after |
| D9 | Refuse secret changes on a split Worker in Bynk, before calling wrangler (Cloudflare refuses anyway) | `versions secret put`, which makes a third version outside the split |
| D10 | Two flags on `deploy`, `revert` extended, no new exit codes, no second JSON document | A new `bynk split` command, or a streaming event feed |
| D11 | **Ruled (10 December 2026), staged.** The candidate callee is built accepting the stable callers' compatible hashes, and a candidate caller pins its split callee's candidate through the version-override header | Option 3 of #5284 (the candidate caller claims the stable hash); signing the override; a ledger-only accept record (ruling 1) |
