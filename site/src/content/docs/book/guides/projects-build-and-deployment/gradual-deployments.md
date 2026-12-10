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
handled it, so the stable's and the candidate's errors can be told apart. A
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
| `bynk.split.contract_changed`, `bynk.split.contract_breaking`, `bynk.split.contract_unknown` | a service's contract differs between two versions that can meet across a service binding (changed, even when the change is compatible), is breaking between them, or has no recorded shape | See *A split cannot change a contract* below. |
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
| `bynk.split.credentials_missing`, `bynk.split.wrangler_old` | `CLOUDFLARE_API_TOKEN` or `CLOUDFLARE_ACCOUNT_ID` is not set (a split reads the account even for `--dry-run`), or wrangler is too old | Set both, or upgrade. |

Two warnings do not refuse: `bynk.split.cron_both_versions`, because a cron with an
unchanged schedule runs on whichever version the percentages pick, so a job that must
run on one build alone should not be split; and `bynk.split.accept_schema_ahead_unused`,
for an `--accept-schema-ahead` binding that no Worker of the run declares (a typo asserts
nothing).

`--percentage` and `--promote` cannot go with `--move-agent`, `--accept-fresh-agent`,
`--cancel-move`, `--prune`, `--secrets-file`, `--secret`, `--force`, `--confirm-delete` or
`--confirm-jurisdiction`: each changes something a split cannot carry.

## A split cannot change a contract

Two Workers that call each other can meet in any combination of versions, because a
service-binding call cannot be pinned: a caller's candidate may call the callee's stable,
and the stable caller may call the callee's candidate. A callee accepts the contract a
caller sends only when it is a hash that callee version provides, or one that
`--accept-compatible-skew` recorded in `bynk.contracts.lock` when it was built; a split
adds nothing to that lock. So a pair of versions whose contract differs would fail every
call that crossed it, **even when Bynk classifies the change as compatible** in both
directions (a new optional field, say).

Bynk therefore refuses a split in which any service's contract differs between two
versions that can meet:

- `bynk.split.contract_changed` for a change that is compatible, which is the one to expect
  for an added optional field;
- `bynk.split.contract_breaking` for a change that is breaking, such as a new required
  response field;
- `bynk.split.contract_unknown` when the shapes are not on record, so a difference cannot be
  judged.

Ship the contract change with an **ordinary `bynk deploy`** (with
`--accept-compatible-skew` when callers still on the old contract lag behind), and split
changes that leave every contract the same. A pair that already meets at those hashes today (a callee deployed ahead of a lagging caller with `--accept-compatible-skew`) is not a new mismatch, so a split that leaves every contract the same goes ahead past it. A split that changes only a handler's body, or
the service's code behind an unchanged contract, is unaffected. Splitting a contract change
itself is tracked in [#5284](https://github.com/bynk-lang/bynk/issues/5284).

A `bynk deploy --context B` for a Worker that only calls a split one is not refused, so
long as its contracts match **both** versions of the Worker it calls.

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
declares, or `--secrets-file` or `--force` for a Worker that has secrets), it is refused with
`bynk.split.secrets` as well, listed after `bynk.split.open`: Cloudflare refuses a secret change
while a split is open, so the message names the secret and not only the split. A secret that only
another Worker declares does not count against this one. Promote or
revert the split first, then deploy with the secret. `--plan` shows both as warnings.

Other Workers deploy as usual: `bynk deploy --context B` for a Worker that is not split
goes ahead, with its contracts checked against both versions of any split Worker it calls.

## Reference

The flags are in the [`bynk deploy` and `bynk revert` reference](/reference/tooling/bynk-cli/).
The diagnostics are under `bynk.split.*` in the [diagnostic index](/reference/diagnostics/).
