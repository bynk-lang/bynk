# Gradual deployments: split, promote and revert with Bynk's safety checks

- **Status:** Settling (7 December 2026). Spine bynk-lang/bynk#3789 (the issue is the spine; it
  carries the `track` role for this doc). The maintainer accepted Decisions A, B and C as
  recommended and, on 7 December 2026, ruled that this is wanted **before v1**, replacing the
  2 December "after v1" ruling ([ruling](https://github.com/bynk-lang/bynk/issues/3789)). The
  VS Code extension's gradual-rollout work (bynk-lang/vscode-bynk#222, part 2) waits on it.
  Decisions D1–D10 below are new and open for review.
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
- Output: `WRANGLER_OUTPUT_FILE_PATH` receives `{"type": "version-upload", "worker_name", "version_id"}`
  for an upload; `versions list`, `versions view`, `deployments list` and `deployments status` take
  `--json`; `versions upload`, `versions deploy` and `rollback` do not. Exit codes are undocumented.

### 2.2 What the docs do not say (and so what the design must not assume)

| Silence | Consequence in this design |
|---|---|
| Whether percentages may be fractional | Integers only, 1 to 99 (D4). |
| What `wrangler deploy` does to an open split | Assumed to replace it with the new version at 100% (it "sets its deployment to 100%"). A plain `bynk deploy` is therefore refused while a split is open (D5), never allowed to do it by accident. P7 measures it. |
| Whether a secret change alters an open split | `secret put` "creates a new version of the Worker and deploys it immediately" ([wrangler `secret`](https://developers.cloudflare.com/workers/wrangler/commands/workers/)), so it replaces the split. A run that would set a secret on a split Worker is refused (D9); `versions secret put` exists but is not used. |
| Which version consumes a **queue** or runs a **cron** during a split | Both pages are silent ([queues](https://developers.cloudflare.com/queues/), [cron triggers](https://developers.cloudflare.com/workers/configuration/cron-triggers/)). A Worker with either is **refused** in v1 (D1). P5 and P6 measure it. |
| Which version a **service-binding** call reaches | The docs say only that "the two Workers may be at different points in their own gradual deployment"; version overrides "only apply to `fetch()`-based service binding calls" and not to RPC. So caller and callee may meet in **any** of four version pairs, and all four are checked (§6.2). |
| Whether `wrangler tail` or Workers Logs name the version | Only Logpush's `ScriptVersion` is documented. Bynk's #5049 reads `scriptVersion.id` from the tail message, which works today; if a message lacks it the event simply has no `version`. |
| Whether `versions upload` accepts a bundle with an unchanged `exports` map | See §2.3. This is the largest open fact. |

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
   3 it most likely means *lifecycle changes in* `exports`, but the sentence is broader.
5. **Silent:** which version a *newly created* or *restarted* object gets while a split is open
   (the docs cover only the hibernation case: "Starts on the new version on the next request").
6. The docs tell you to keep Worker and object code "forward and backward compatible for as long
   as any version might still be running".

**What this means for Bynk.** Bynk's emitter writes a live `[exports.<Class>]` entry for every agent
class (`bynk-emit/src/emitter/wrangler.rs`, the `[exports.<Class>]` loop). Two readings of item 4:

- *Narrow:* `versions upload` accepts an `exports` map whose entries are all unchanged (`created`
  for a class that already exists). Then an agent-hosting Worker can be uploaded as a version, and
  the question is only whether it is *safe* to run two builds of an agent against shared state.
- *Broad:* `versions upload` rejects any bundle with `exports`. Then **no Worker that hosts an agent
  can be split**, whatever Bynk checks.

Either way the safe design is the same and it is what D1 recommends: **v1 refuses a split of any
Worker that hosts an agent**, and the live check (P1, P2) tells us whether a later slice can relax
that. The reasons are Bynk's own and hold even in the narrow reading:

- An agent's stored state carries a schema version (`__v`); a candidate that advances it leaves
  stable instances faulting on `NewerSchema`, and an instance pinned to the candidate may already
  have migrated records forward (`bynk migrate`, ADR 0545). Revert refuses exactly this
  (`bynk.revert.agent_schema_older`).
- Even with an unchanged schema version, a Worker reaches its agents through generated stubs whose
  method set is part of the build. Two builds with different handlers meeting on one instance is a
  wire-contract skew that Bynk records no hash for: `Facts` holds `agents` (schema versions) and
  `classes`, not an agent surface hash. An unknown is a refusal.
- Item 5: a new object's version is undocumented, so even a perfectly compatible candidate leaves
  one case unspecified.

So Bynk **can** control which Workers split, in which order, by how much, and what is checked
first. It **cannot** control which version a given request, object, queue message or cron
reaches, whether a client keeps the same version between requests (that needs the
`Cloudflare-Workers-Version-Key` header, [version affinity](https://developers.cloudflare.com/workers/versions-and-deployments/gradual-deployments/version-affinity/),
which is the client's or an upstream Worker's to set), or when an object moves to the other
version. The guide says so (§9), and names the per-request escape hatch for testing a candidate
before any traffic reaches it: `Cloudflare-Workers-Version-Overrides: <worker>="<version-id>"`.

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
build = "…"               # the candidate's build identity (#5049)
trace_sample = 1000       # the candidate's sampling rate in ppm (#5052), absent when none
```

`contracts` and `expects` are what other Workers' deploys check against while the split is open
(§6.2); the stable's are the Worker's ordinary `WorkerRecord` entries, which a split leaves
untouched. At promotion the candidate's move into `WorkerRecord` and the split entry is removed;
at revert the split entry is removed and `WorkerRecord` is as it was.

### 4.2 It extends the lock without a version bump

It does, because of how the ledger is read and written today (`ledger.rs`):

- `DeployLock` and `Environment` do **not** use `deny_unknown_fields`, and every field added since
  v1 (`build`, `trace_sample` in #5049/#5052, `consumes` in #4683) is `#[serde(default,
  skip_serializing_if = …)]`, so an older ledger reads and a ledger with no split writes
  **byte-identical** to today's.
- `splits` is a new `BTreeMap` field of `Environment`, defaulted and omitted when empty. The
  serialiser destructures `DeployLock`, so a field that is not written fails to compile.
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
4. **Route.** `wrangler versions deploy <stable>@<100-p>% <candidate>@<p>% --name <script> -y`.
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
Bindings, and the KV, R2, D1 and rate-limit bindings. A Worker with **any** of the following is
refused with `bynk.split.unsupported_surface`, naming the construct:

| Construct | Why | Evidence |
|---|---|---|
| An **agent** (Durable Object class) | One version per object, assigned per object; schema and stub skew (§2.3); `versions upload` may reject `exports`; a new object's version is undocumented | §2.3; P1, P2 |
| A **queue consumer**, including an event subscriber and a dead-letter consumer | Which version consumes is undocumented; message-shape skew; a consumer is attached by script name (`WorkerRecord::consumes`) | §2.2; P6 |
| A **cron trigger** | Which version runs it is undocumented; `versions upload` does not apply triggers | §2.2; P5 |
| An **email handler**, a **container**, a **static-assets** binding, a **Hyperdrive / Vectorize / AI Search / mTLS / stored-secret** binding | Not audited under two versions; an asset or container image is versioned with the code and a request may mix versions | For static assets the gradual-deployments page itself warns of version skew: "during a gradual rollout, different versions of your application will have different asset filenames", so one version's HTML can reference another's files ([gradual deployments](https://developers.cloudflare.com/workers/configuration/versions-and-deployments/gradual-deployments/)); the others have no evidence either way |
| A **changed trigger set**: any route, custom domain or cron differing from the stable's | `versions upload` does not apply them, so the candidate could not own them | §2.1; P4 |

The list is closed and named in the code as the audited set; everything else is "unsupported until
audited", so a new construct is refused by default. Relaxing a row is its own slice, gated on its
live-check result (§10, follow-ons).

### 6.2 Contracts: every pair that can meet

The issue asks for `contract_compat::check_call` against live callers. With a split on **either
side** the question is wider than "new callee against old callers": a caller's candidate may call a
callee's stable, and the call is RPC, which cannot carry a version override (§2.2). So for every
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

### 6.3 The remaining refusals

| Code | Refused when | Assertion |
|---|---|---|
| `bynk.split.no_stable` | the Worker is not on the account, or has no single-version deployment | none: run an ordinary deploy |
| `bynk.split.open` | a split is already open for the Worker and the build or request is not the same candidate (§7.2) | none: promote or revert |
| `bynk.split.unrecorded` / `bynk.split.ledger_stale` | the account has a split the ledger does not record, or records one the account does not have (§7.3) | none |
| `bynk.split.facts_missing` | the stable or candidate has no readable deploy facts (a version from before facts, or too large) | none: redeploy normally |
| `bynk.split.agent_schema` | the candidate's agent schema version or storage layout differs from the stable's, for any class either declares. Listed under the surface rule too: this is the more specific message when the only change is a schema advance | none in v1 (D1) |
| `bynk.split.classes_changed` | the class set differs (a lifecycle change, which `versions upload` cannot carry, §2.3) | none: ordinary deploy, alone |
| `bynk.split.migrations_pending` | the candidate has D1 migrations not yet applied to a database the stable also uses | `--accept-schema-ahead <BINDING>` (§6.4) |
| `bynk.split.resource_changed` | the candidate's pushed id for a binding (KV, D1, rate-limit namespace, Hyperdrive) differs from the stable's, or the plan would create one | none |
| `bynk.split.secrets` | the run would set, rotate or delete a secret on a split Worker (D9) | none |
| `bynk.split.membership_changed` | a group's candidate has other members than the stable (a context moved in or out) | none: ordinary deploy |
| `bynk.split.move_open` | an agent move touches the Worker, or `--percentage` is combined with a move flag | none |
| `bynk.split.wrangler_old` | wrangler below `WRANGLER_MIN` (the run would otherwise fall back to a path that does not exist for splits) | upgrade |
| `bynk.split.credentials_missing` | no `CLOUDFLARE_API_TOKEN`/`CLOUDFLARE_ACCOUNT_ID`; the reads in §5.2 need them (reuses `bynk.cloudflare.credentials_missing`'s document under JSON, ADR 1098) | set them |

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

- **Secrets and edge keys.** Secrets belong to the Worker, not the version, but a `secret put`
  deploys at once (H6). A run whose secret plan is not empty is refused (`bynk.split.secrets`),
  and while a split is open an ordinary deploy that would set one on that Worker is refused for
  the same reason (D9). A rotation (`--force`) goes through promote or revert first.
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
item 2); nothing in Bynk depends on that, since v1 refuses agents.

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
4. `wrangler versions deploy <candidate>@100% -y --name <script>`. **Not** `wrangler deploy`: a
   deploy would rebuild, re-apply routes and rewrite the version.
5. Read the deployments: the newest is the candidate at 100%, else `bynk.split.unconfirmed`.
6. Ledger: the candidate's `contracts`, `expects`, `build` and `trace_sample` replace the Worker's `WorkerRecord`
   entries; the split entry is removed. One atomic write.

Order is the deploy order (callee first). With the four-way check holding, any order is safe for
the contracts; callee first keeps the existing rule that a callee is never behind its callers.
`--promote --context C` promotes one Worker; with no selector it promotes every open split in the
environment. A partial run is the §5.4 case in reverse and resumes the same way.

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
creates a real split until slice 4. Slices 1 and 2 can merge in either order after 0; slice 3 needs both (it uses slice 1's `Environment::splits` and plan array and slice 2's `CloudflareApi` methods and `Recording` answers); 4 needs 3; 5 and 6 need 4; 7 closes.

| # | Slice | Done when |
|---|---|---|
| 0 | **ADRs and the pre-build probes.** ADRs 1 and 2 above, and the coordinator's live-check part 1 (§11.2) on the Scratch account, with its results folded into §2 and the splittable rule | the ADRs merged; §11.2's table filled in on the spine; §2.3's reading of `exports` settled to narrow or broad |
| 1 | **Ledger shape and the plan's `splits`.** `Environment::splits`, its optional fields, read/write, the `splits` array in `deploy --plan` (short and JSON), the `would_*` states for a flag the plan has not wired yet are not emitted; `deploy_plan_json.rs` fixtures with a recorded split. **The extension can build its view against this.** | a ledger with no split writes byte-identical to today's (`snapshot_tests.rs`); a recorded split round-trips and shows in short and JSON; an older-format ledger reads; `lock_version()` is still `1`; the plan for a project with no split is byte-identical |
| 2 | **The account seam.** `CloudflareApi::versions_upload`, `versions_deploy`, `deployments_status`; `Op` lines for each; `Recording` and the on-disk fake wrangler answer them; parsing of the output file and of `deployments status --json` into `Deployment` | `fake.rs` tests pin each argument line; a malformed answer is an error, never "no split"; no behaviour calls them yet |
| 3 | **The splittable rule and the refusals, as a plan.** `--percentage` and `--promote` parse; the §6 checks run against the ledger, the facts and a fake account, as entries; `--dry-run` and `--format json` show every refusal and every `would_*` state; a non-dry run is refused with `bynk.split.not_yet` | one test per `bynk.split.*` code in §6.3 (schema advance, breaking contract, unapplied migration, agent, consumer, cron, changed triggers, secrets, membership, move open); the four-way contract check passes its table of 8 cases; `bynk explain` covers each code |
| 4 | **Apply: start, adjust, resume.** §5: steps 1–5 per Worker, dependency order, groups, the record at step 3 and 5, `bynk.split.partial`, `bynk.split.unconfirmed`, reconciliation (§7.3), adjusting (§7.2); `bynk.split.not_yet` removed | `apply_tests.rs` fixtures with a ledger watch pin each write; a kill at each step resumes by repeating that step (never skipping it) and never re-uploads after step 3; a failure at Worker `k` leaves 1..k−1 split, `k` as far as it got, the rest untouched; an end-to-end run against the fake wrangler (as `move_e2e_tests.rs` does) |
| 5 | **Promote.** §8.1, including the re-run checks, the ledger move, and `locate`'s change that reads a Bynk-made `versions deploy` as the live code's upload | `--promote` end to end against the fake account; a promote that a changed peer now makes unsafe is refused; the first `bynk revert` after a promote goes back to the stable |
| 6 | **Revert and the plain deploy while split.** §8.2 and §8.4: `bynk revert` on a split Worker, `--all`, `bynk.split.open` for a plain deploy, the revert JSON's split vocabulary | `revert.rs` tests for each row of §8.2; a plain deploy against an open split changes nothing and exits non-zero; a project-wide revert with a split reverts only the split Workers |
| 7 | **Docs, explain, release.** §9 in full | docs-consistency and explain-coverage pass; the guide's worked sequence is the live check's script (§11.3); every slice's pending file sets its `level` and `changelog`, and no slice edits a version |
| — | **Live check part 2** (§11.3), run by the coordinator after slice 6 | every row passes on the Scratch account |

**Follow-ons, not in v1, each its own proposal and gated on a live-check result:** allow a Worker
with crons (P5), with a queue consumer (P6), with agents whose schema and agent surface are
unchanged (P1, P2, P3; needs an agent surface hash in `Facts`), per-Worker percentages, and a
0% candidate for header-only testing.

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

A two-context HTTP project, `splitprobe`, with `shop.pricing` (callee, `on call Quote`) and
`shop.orders` (caller, an HTTP route that calls it and returns `pricing_version` and
`orders_version`), no agents, queues, crons or assets. Scratch account, `CLOUDFLARE_API_TOKEN` and
`CLOUDFLARE_ACCOUNT_ID` set, `--env split` so nothing touches `default`. Version `v1` is first
deployed with `bynk deploy --env split --yes`; the edit for `v2` adds an `Option` field to `Quote`'s
response (compatible in both directions: a caller that expects it can be served by a callee that
does not send it, and the reverse) and changes the route's body marker.

| # | Command | Expected |
|---|---|---|
| L1 | `bynk deploy --env split --percentage 10 --dry-run --format json` | exit 0; `splits` has two entries, state `would_start`, callee first; `refusals` empty |
| L2 | `bynk deploy --env split --percentage 10 --yes` | exit 0; order pricing then orders; `bynk.deploy.lock` has two `splits` entries at `percentage = 10`; `wrangler deployments status --name splitprobe-…` shows each Worker's two versions at 90/10 |
| L3 | 200 requests to the route | between ~5% and ~15% carry the `v2` marker (random per request; assert a wide band, not 10%); every response is 200; no 409 from the contract |
| L4 | `bynk tail --env split --format json` during L3 | events carry `version`; both ids appear |
| L5 | `bynk deploy --env split --percentage 50 --yes` | exit 0, no upload (the call log shows only `versions deploy`), ledger `percentage = 50` |
| L6 | `bynk deploy --env split --yes` (plain, build unchanged or changed) | exit non-zero, `bynk.split.open`, ledger and account unchanged |
| L7 | change `Quote` to a breaking shape, `bynk deploy --env split --percentage 10 --dry-run` | refused, `bynk.split.contract_breaking`; nothing uploaded; revert the edit |
| L8 | `bynk deploy --env split --promote --yes` | exit 0; each Worker at one version at 100%; `splits` empty; ledger's `WorkerRecord` has the candidate's contracts; 200 requests all `v2` |
| L9 | edit to `v3`, `--percentage 10 --yes`, then `bynk revert --env split --yes` | exit 0; each Worker back to the version before the split at 100%; the ledger has no `splits`; 200 requests all `v2` |
| L10 | edit to `v3`, `--percentage 10 --yes`, kill `bynk` during the second Worker's `versions deploy` | non-zero exit on the next run's read; re-run the same command: completes, no second upload for the first Worker |
| L11 | with `v3` at 10%, add a queue consumer to `shop.orders`, `--percentage 10 --dry-run --format json` | `bynk.split.unsupported_surface` naming the consumer. Remove it |
| L12 | clean up | `wrangler delete` each `splitprobe-*` Worker (the coordinator, by hand), `bynk.deploy.lock` for `--env split` removed |

L3's assertion is deliberately a band: per-request routing is random (§2.1).

## 12. Decisions

A, B and C were ruled by the maintainer (recommended options) and are folded into §4, §5.2 and
§6. D1–D10 are open; each states a recommendation and what was rejected.

### D1. Which Workers can split in v1 — **[DECISION]**

**Recommend** §6.1: a closed, audited surface (HTTP, `on call`, service bindings, KV, R2, D1,
rate limit); a Worker with agents, queue consumers, crons, email, containers, static assets, or
other bindings is refused. Relaxed one row at a time, on evidence.
*Rejected:* **allow agent Workers whose schema is unchanged** (the narrow reading of §2.3 is
unproven, a new object's version is undocumented, and Bynk records no agent surface hash, so
"unchanged" cannot be shown); **a flag per construct to accept the skew** (an assertion is for a
fact the user knows and Bynk cannot, like "these migrations are additive"; for an agent the user
cannot know which version an object reaches, so there is no truthful assertion); **allow everything
Cloudflare does not forbid** (inverts Decision C). *Cost, stated plainly:* a project whose every
context hosts an agent cannot use v1 at all; the live check (P1, P2) says whether that is worth a
follow-on first.

### D2. Wrangler, not REST — **[DECISION]**

**Recommend** `wrangler versions upload`, `versions deploy` and `deployments status` through
`CloudflareApi`, as the push and rollback already are (ADR 1075 keeps them on wrangler), with the
version id read from `WRANGLER_OUTPUT_FILE_PATH`. *Rejected:* the REST versions and deployments
API (a new write surface for a feature that wrangler covers; the listing stays on what it uses
today).

### D3. No ledger version bump; the account is the truth — **[DECISION]**

**Recommend** §4.2. *Rejected:* **`version = 2` while a split is open**, as for moves (H11): it
would stop a teammate on an older bynk from deploying an unrelated Worker, and the hazard it
prevents (a dropped record) is covered by the account read; it can be added later without
breaking anything, since an older bynk would then refuse, which is only stricter. **Recording
nothing and reading the account every time** (a CI checkout would have no `--plan` view, and
the extension needs the offline one).

### D4. Percentages — **[DECISION]**

**Recommend** one integer, 1–99, the same for every Worker in a run; `0` and `100` refused
(`--promote` is 100, `bynk revert` is 0); the same build with a new `N` adjusts; a different build
is `bynk.split.open`. *Rejected:* decimals (undocumented, P3 measures); per-Worker percentages
(the VS Code view has one control; add later); a 0% candidate (useful with the
`Cloudflare-Workers-Version-Overrides` header; a follow-on).

### D5. A plain deploy while a split is open — **[DECISION]**

**Recommend** refuse (§8.4). *Rejected:* **replace** (ends a split with a full rollout without the
user choosing it, and loses the candidate on the account's side without the ledger's knowing);
**promote implicitly** (changes the meaning of the same command); **adjust implicitly** (a
different build is a different candidate).

### D6. Promote without a rebuild, through `versions deploy` — **[DECISION]**

**Recommend** §8.1: the candidate already on the account, re-judged, no build tree. *Rejected:*
`wrangler deploy` of a fresh build (a different build to the one watched at 10%); promoting
without re-running the contract check (the set of versions that can meet changes when the stable
leaves).

### D7. Revert during a split — **[DECISION]**

**Recommend** §8.2: back to the stable by `versions deploy`, only the split Workers in a plain
`bynk revert` while any split is open, the old project-wide behaviour behind `--all`. *Rejected:*
`wrangler rollback` (the stable is not "the previous deployment"); reverting every Worker as
today (an unsplit Worker would be rolled back by a command a user meant for the split ones).

### D8. A half-failed split stops and is resumable, never auto-undone — **[DECISION]**

**Recommend** §5.4. *Rejected:* automatic roll-back of earlier Workers (an action that can itself
fail, mid-traffic); all-or-nothing by uploading every Worker first and routing after (an upload
of Worker `k` that fails after `1..k−1` have no candidate leaves nothing exposed, which is
attractive, and is a possible refinement: upload all candidates, then route in order. It does not
remove the half-way case in the *routing* step, which is the one that matters, and it holds
uploaded versions the user may never route).

### D9. Secrets while a split is open — **[DECISION]**

**Recommend** refuse (`bynk.split.secrets`) a split run or a plain deploy on a split Worker that
would set, rotate or delete a secret, since `secret put` deploys at once (H6). *Rejected:*
`versions secret put` (creates a version of unknown relation to the candidate; needs its own
live check); ignoring it.

### D10. CLI surface and exit codes — **[DECISION]**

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

## 13. Open questions the live check can still change

These are not decisions: they are facts. Each has a probe in §11.2.

1. Does `versions upload` accept `exports`? (P1) Settles whether agent Workers could ever split.
2. Which version does a new Durable Object get in a split? (P2)
3. Are percentages integers? (P3)
4. Which version runs a cron, and which consumes a queue? (P5, P6)
5. Does `secret put` or `wrangler deploy` replace a split, and what trigger do they record? (P7)
6. Do all four (caller version, callee version) pairs occur over RPC? (P9)
