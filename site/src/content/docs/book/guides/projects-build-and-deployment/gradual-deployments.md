---
title: Roll out a release gradually
---
**Goal:** send a share of a Worker's traffic to a new build, watch it, then either
make it the only version or put the old one back, and understand when Bynk refuses
to start.

A *gradual deployment* (a **split**) serves two versions of one Worker at the same
time: the **stable**, which is live now, and the **candidate**, the new build. Bynk
uploads the candidate without making it live, then asks Cloudflare to route a
percentage of requests to it. Nothing is rebuilt to promote it, and `bynk revert`
puts the stable back.

The command lines below are an illustrative sequence, not captured output.

## What a split is, and what it is not

- It is Cloudflare's own mechanism. Bynk drives it with `wrangler versions upload` and
  `wrangler versions deploy`, and judges first whether the two versions are safe to
  run together. See Cloudflare's
  [gradual deployments](https://developers.cloudflare.com/workers/configuration/versions-and-deployments/gradual-deployments/)
  and [versions and deployments](https://developers.cloudflare.com/workers/configuration/versions-and-deployments/)
  pages for what Cloudflare does with the percentages.
- Cloudflare allows two versions in a deployment at most, so one split is open per
  Worker at a time.
- By default each request is routed to a version independently, so a client can see
  either version on consecutive requests. Cloudflare documents
  [version overrides](https://developers.cloudflare.com/workers/versions-and-deployments/version-overrides/)
  for pinning a request; Bynk does not use them.
- A Durable Object (an agent instance) is assigned to one version, and Bynk only splits
  a Worker whose agents have not changed shape (see below).
- It is not a way to ship a change that two versions cannot run beside each other. A
  Bynk split is refused, before anything is uploaded, for any change it cannot show to
  be safe.

The ledger records an open split in `bynk.deploy.lock`, but the account is the truth:
every step reads the Worker's deployments first, and a ledger that disagrees with the
account is a refusal, never a guess.

## The sequence

```bash
bynk deploy --percentage 10 --dry-run   # every check, nothing uploaded
bynk deploy --percentage 10             # upload the candidate, route 10% to it
bynk tail --format json                 # watch both versions
bynk deploy --percentage 50             # route more, with no new upload
bynk deploy --promote                   # the candidate becomes the only version
```

**`--percentage N`** takes a whole number from 1 to 99. The first run uploads the
build as a candidate, records it, routes `N`% of requests to it and reads the
deployments back to confirm. The same build with another number **adjusts** the split
without uploading again. A different build while a split is open is refused
(`bynk.split.open`): promote it, revert it, or run `--percentage` again for the same
build.

A project of several Workers splits them in dependency order, callee first. A group is
one script, so it splits, promotes and reverts as one. Nothing is rolled back if a
later Worker stops the run: `bynk.split.partial` lists which Workers are split, which
were uploaded and not routed, and which were not touched, and running the same command
again carries on from there.

**Watching it.** Each `bynk tail --format json` event carries the `version` that
handled it, so the stable's and the candidate's errors can be told apart. Every
invocation also writes an `invocation` event, whether or not it logged, so counting
them by `version` shows the split's actual share. A
`bynk deploy --plan --format json` lists the open splits under `splits`, with the
state of each.

**`--promote`** makes the candidate the Worker's only version at 100%. It uploads
nothing: the candidate is the version already on the account. It runs the contract,
migration and resource checks again with the stable leaving, since the set of versions
that can meet changed.
`--context` or `--worker` promotes one Worker; without a selector it promotes every
open split in the environment.

**`--dry-run`** (alias `--plan`) runs every check and shows what each Worker would do,
as `would_start`, `would_adjust` or `would_promote` in the JSON `splits`.

## What Bynk refuses

Every refusal carries a registered code, so `bynk explain bynk.split.contract_breaking`
says why and what to do. They are applied before anything is uploaded, `--dry-run`
included, and `--yes` clears none of them. An answer Bynk cannot get is a refusal, as for
`bynk revert`.

| Code | Refused when | What to do |
|---|---|---|
| `bynk.split.unsupported_surface` | the Worker deploys anything outside the audited set (HTTP routes, `on call` services, Service Bindings, KV, R2, D1 and rate-limit bindings, agents whose shape is unchanged, an unchanged cron set): for example a queue consumer or producer (event subscribers and dead-letter consumers included), an event publisher, an agent using Bynk's own alarms, an email handler, a container, static assets, or a Hyperdrive, Vectorize, AI Search, mTLS or stored-secret binding; or a changed set of routes, custom domains or crons | Deploy it as an ordinary release, alone. |
| `bynk.split.agent_schema`, `bynk.split.agent_surface_changed`, `bynk.split.classes_changed` | an agent's schema version, storage layout, class set or surface (state shape, `migrate` chain, handler names and signatures) differs from the stable's | Make the change in two releases, deployed ordinarily. |
| `bynk.split.agent_surface_unknown`, `bynk.split.trigger_set_unknown`, `bynk.split.facts_missing` | the stable or the candidate records no agent surface, no trigger set, or no deploy facts | One ordinary `bynk deploy` records them; then split. |
| `bynk.split.contract_callee_fixed`, `bynk.split.contract_not_accepted`, `bynk.split.contract_breaking`, `bynk.split.contract_unknown` | a service's contract differs between two versions that can meet across a service binding and nothing covers the pair (a candidate caller whose callee is not split, or whose callee's candidate was built against another contract), is breaking between them, or has no recorded shape | See *A split and a changed contract* below. |
| `bynk.split.migrations_pending` | the candidate has D1 migrations not yet applied to a database the stable also uses | Assert that they are additive for the stable with `--accept-schema-ahead BINDING`, naming each binding. |
| `bynk.split.resource_changed` | a binding's id (KV, D1, rate-limit namespace) differs from the stable's, or the run would create one | Deploy it as an ordinary release. |
| `bynk.split.secrets` | the run would set, rotate or delete a secret on a Worker that has or is about to have a split | Promote or revert first, then change the secret. |
| `bynk.split.membership_changed` | a group's candidate has other members than the stable | Deploy it as an ordinary release. |
| `bynk.split.move_open` | an agent move touches the Worker | Finish or cancel the move first. |
| `bynk.split.no_stable` | the Worker is not on the account | Run an ordinary `bynk deploy`. |
| `bynk.split.open` | a split is open for the Worker and the build or request is not the same candidate; or a plain deploy would replace it | `--promote` it, `bynk revert` it, or `--percentage` again for the same build. |
| `bynk.split.unrecorded`, `bynk.split.ledger_stale` | the account has a split the ledger does not record, or the ledger records one the account does not have | `bynk revert` or `bynk deploy --promote` settles it from the account. |
| `bynk.split.none` | `--promote` finds no routed split | Start one with `--percentage`. |
| `bynk.split.unconfirmed` | after routing, the Worker's newest deployment is not the stable and the candidate at the asked shares | Run the same command again, or `bynk revert`. |
| `bynk.revert.split_pinned`, `bynk.split.pin_stale`, `bynk.split.pins_too_large` | a candidate caller was uploaded pinned to a callee candidate that is another version now, its pins do not fit a variable (5,120 bytes), or a callee is reverted while a candidate caller is pinned to it | `bynk revert` the caller and split it again; split fewer callees in one run; revert the caller first. |
| `bynk.split.credentials_missing`, `bynk.split.wrangler_old` | `CLOUDFLARE_API_TOKEN` or `CLOUDFLARE_ACCOUNT_ID` is not set (a split reads the account even for `--dry-run`), or wrangler is too old | Set both, or upgrade. |

Four warnings do not refuse: `bynk.split.cron_both_versions`, because a cron with an
unchanged schedule runs on whichever version the percentages pick, so a job that must
run on one build alone should not be split; `bynk.split.accept_schema_ahead_unused`,
for an `--accept-schema-ahead` binding that no Worker of the run declares (a typo asserts
nothing); `bynk.split.pin_baked`, for a promoted caller whose old pin would starve a split
callee's candidate (below); and `bynk.split.lock_unreadable`, when a promote cannot read
`bynk.contracts.lock` to say whether it lacks what the split added. The rule between a refusal
and a warning is the same throughout: anything that would cause a contract mismatch or a wrong
pairing at run time refuses, and anything that only skews traffic warns.

`--percentage` and `--promote` cannot go with `--move-agent`, `--accept-fresh-agent`,
`--cancel-move`, `--prune`, `--secrets-file`, `--secret`, `--force`, `--confirm-delete` or
`--confirm-jurisdiction`: each changes something a split cannot carry.

## A split and a changed contract

Two Workers that call each other can meet in any combination of versions, because a
service-binding call cannot be pinned: a caller's candidate may call the callee's stable, and the
stable caller may call the callee's candidate. A callee accepts the contract a caller sends only
when it is a hash that callee version provides, or one recorded in `bynk.contracts.lock` when it
was built.

**Splitting a callee alone works.** When you split a callee whose contract changed compatibly (a
new optional field, say), Bynk builds its **candidate** accepting the contracts its stable callers
were compiled against, so a stable caller that meets the candidate is answered. Split the callee
alone, with `--worker` (or `--context`):

```bash
bynk deploy --percentage 10 --worker shop-orders
```

The run adds those older contracts to `bynk.contracts.lock` and says so:
`bynk.contracts.lock changed: 1 accepted contract(s) added for shop-orders; commit it`. **Commit
it.** The plan's JSON carries the same as `lock_changed`. The ledger's split entry records exactly
which contracts the split added, so:

- a **promote** leaves the lock alone, because a caller that was not split still sends the old
  contract and the promoted callee must keep answering it until that caller is redeployed (the
  promote says so if the lock in your checkout lacks them);
- a **revert** removes exactly what the split added, and nothing that was there before; when that
  leaves the file with nothing in it, the file is deleted rather than left empty (commit the deletion); A split
  that stopped before it uploaded anything leaves only its ledger entry (what it adds to the lock)
  and the lock entries: `bynk revert` drops both and changes nothing on the account, and
  `bynk deploy --percentage` again carries it on.

**Splitting the caller too.** A project-wide `bynk deploy --percentage` that changes a contract
splits both Workers, callee first. The caller's candidate is **pinned** to the callee's candidate:
Bynk uploads it with a `BYNK_SPLIT_PINS` variable naming the callee's candidate, and the emitted
runtime sets Cloudflare's `Cloudflare-Workers-Version-Overrides` header on the call, so the candidate
caller never reaches the callee's stable, which cannot answer it. Only an edge whose contract
changed is pinned; a split that changes no contract sets nothing. The ledger's split entry records
the pins.

**The callee takes more than its share.** Because the stable callers meet the candidate callee by
percentage **and** the candidate callers are pinned to it, the candidate callee serves more than
`--percentage` of the project's own calls: about `N(2 − N/100)` percent, with `N` the percentage (19% at 10%, 75% at 50%; measured at
17.3% and 75.8%). A request that starts on a stable caller can still run the candidate callee's
code. Read the error streams by `version` in `bynk tail` on the callee as well as on the caller. A
callee that is also reached directly (a public route) is routed by the percentage for that traffic.

**A promoted caller keeps its pins.** A promote routes the candidate to 100% without uploading it
again, so the promoted caller still carries `BYNK_SPLIT_PINS`, and the ledger records it on the
Worker. While the callee is promoted, or redeployed, that is harmless (a version outside the
deployment is ignored). But a later split of the callee, whose stable is the version the old pin
names, would send every call from that caller to the callee's stable and starve the candidate of its
share, so Bynk warns (`bynk.split.pin_baked`) and says to redeploy the caller first, which builds a
version with no pin. It only skews traffic, so it does not refuse.

**The plan says the share.** For a callee a candidate caller is pinned to, the plan's JSON carries
`effective_share` on its entry: the `N(2 − N/100)` share (in percent), labelled `calculated`.

**Reverting a pinned callee.** `bynk revert --worker <callee>` is refused
(`bynk.revert.split_pinned`) while a candidate caller is split and pinned to its candidate: the
override would name a version the callee no longer serves, so the caller's calls would reach the
stable, which cannot answer them. Revert the caller first, or revert them together (a whole-project
revert steps callers first).

**A caller deployed while the callee is split.** The candidate callee was built accepting what its
stable callers expected when the split began. A caller deployed since, expecting another contract, is
refused (`bynk.split.contract_not_accepted`): revert the callee's split and split it again so the
candidate is built accepting the caller. A different Worker deployed with `--context` while a split is
open is held to both versions of the callee, and is reported as
`bynk.deploy.contract_skew`, not as `bynk.split.contract_not_accepted`.

**A worked example.** `shop-orders` (the callee) gives its `price` response a new optional field,
and `shop-web` (the caller) is built against it:

```bash
bynk deploy --percentage 10 --dry-run --format json   # splits (callee first), lock_changed, effective_share
bynk deploy --percentage 10 --yes                    # uploads and routes both; prints the lock change
git add bynk.contracts.lock bynk.deploy.lock && git commit -m "Split shop-orders and shop-web"
bynk tail --all --format json                        # events carry `version`: read both Workers, by version
bynk deploy --percentage 50 --yes                    # adjust: no upload, the pins are unchanged
bynk deploy --promote --yes                          # callee first; leaves bynk.contracts.lock alone
git add bynk.deploy.lock && git commit -m "Promote the split"
```

The plan's `effective_share` says what to expect of the callee: `(100 − M)·N/100 + M`, for the
callee routed `N`% and its pinned caller routed `M`%. With both at 10% the callee's candidate takes
about 19% of the project's own calls, not 10%, and a defect in it reaches requests that began on
the stable caller, so watch the callee's stream by `version` as closely as the caller's. Putting it
back is `bynk revert`, which steps callers first and removes exactly the lock entries the split
added; commit that change too.

**What is still refused.**
- `bynk.split.contract_callee_fixed`: a candidate caller whose callee is not split. Split the callee
  in the same run, or ship the contract change with an **ordinary `bynk deploy`** (with
  `--accept-compatible-skew` when callers still on the old contract lag behind).
- `bynk.split.contract_not_accepted`: a candidate caller built against a contract the callee's
  candidate neither provides nor accepts, because the callee changed after its split began. Revert
  the callee's split and split both again.
- `bynk.split.pin_stale`: a candidate caller pinned to a callee candidate that is another version
  now (a callee that was promoted is not another version: its candidate is its only version, so the
  pin still holds). `bynk revert` the caller and split it again.
- `bynk.split.contract_breaking` for a change that is breaking, such as a new required response
  field, and `bynk.split.contract_unknown` when the shapes are not on record.

## Putting it back

```bash
bynk revert --dry-run
bynk revert
```

On a Worker with an open split, `bynk revert` makes the stable the only version at 100%
by `versions deploy` of the stable, and removes the split from `bynk.deploy.lock`. The
checks are `bynk revert`'s own, with the candidate as the live version and the stable as the
target. See [Roll back a deployment](/book/guides/projects-build-and-deployment/roll-back-a-deployment/).

With a split open in the environment, a plain `bynk revert` touches **only the Workers that
have one**, and says which it skipped. `--all` reverts every Worker: a split one goes back to
its stable, the others to their previous deployment. `--context` and `--worker` name one Worker,
split or not.

If the ledger and the account disagree about a split and a revert refuses, `bynk lock forget-split`
removes that Worker's record so that the next revert reads the split from the account's history.

After a **promotion**, the first `bynk revert` goes back to the stable that the promotion
replaced, without `--to`.

## An ordinary deploy while a split is open

A plain `bynk deploy` of a Worker with an open split is refused (`bynk.split.open`) and
changes nothing, since a plain deploy would replace the split with 100% of the new build.
That is the sudden rollout a split exists to avoid, and it would end the split in the
account without you choosing to. `--plan` still shows the open splits.

If the same deploy would also set a secret on that Worker (`--secret NAME` for a name it
declares or reads by name, or `--secrets-file` or `--force` for a Worker that has secrets), it is refused with
`bynk.split.secrets` as well, listed after `bynk.split.open`: Cloudflare refuses a secret change
while a split is open, so the message names the secret and not only the split. A secret that only
another Worker declares or reads does not count against this one. Promote or
revert the split first, then deploy with the secret. `--plan` shows both as warnings.

Other Workers deploy as usual: `bynk deploy --context B` for a Worker that is not split
goes ahead, with its contracts checked against both versions of any split Worker it calls.

## Reference

The flags are in the [`bynk deploy` and `bynk revert` reference](/reference/tooling/bynk-cli/).
The diagnostics are under `bynk.split.*` in the [diagnostic index](/reference/diagnostics/).
