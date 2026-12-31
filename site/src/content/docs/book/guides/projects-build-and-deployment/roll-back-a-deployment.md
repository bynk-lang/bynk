---
title: Roll back a deployment
---
**Goal:** make a Worker's previous deployment live again after a bad release,
without a rebuild, and understand when Bynk refuses to.

## Why a platform rollback is not enough

Cloudflare can make an earlier Worker version live again. It knows nothing of
what your project did around that version: a D1 migration only moves forward, an
agent's stored records carry the schema version of the build that wrote them, and
contexts call each other under contract hashes. `bynk revert` reads those facts
and either rolls back or tells you why not.

Every `bynk deploy` records a compact summary on the Worker version it pushes, in
a plain-text variable named `BYNK_DEPLOY_FACTS`: the migration files per database,
each agent's schema version, the contract hashes it provides and expects, the Durable
Object classes, the resource ids it binds, an identity of the sources it was built from (`build`, which [`bynk test --deployed`](/reference/tooling/bynk-cli/#right-after-a-deploy) checks answers against) and the rate at which it records request traces, if it does (`trace_sample`), and the Git commit it was built from (`commit`). It holds no secret. A version
deployed before this existed has no record, so it cannot be reverted: redeploy its
tag instead (`git checkout <tag> && bynk deploy`).

## Revert

```bash
bynk revert --dry-run          # every check, nothing changed
bynk revert                    # confirm, then roll back
```

With no `--to`, the target is what was live just before the release you are
leaving: the deployment immediately before the live code's own upload, secrets
included. A secret you rotated before that release is therefore kept. Reverting
twice goes back past that upload, never to the release you just left. Contexts
revert callers first.

A plain `bynk revert` reverts **every** Worker the lock records for the environment,
each to its own previous deployment, whatever the last release touched. While a Worker is [split](/book/guides/projects-build-and-deployment/gradual-deployments/),
a plain `bynk revert` reverts only the split Workers (each to its stable) and says which
others it left alone; `--all` reverts every Worker, the split ones to their stable and the
rest to their previous deployment. `--all` does not go with `--context`, `--worker` or `--to`. If the last
release changed one context, revert just that one with `--context`; the plan says
so when it applies. `--to <version>` names one Worker's version and needs `--context` (or `--worker`).

**A Worker group goes back as one.** The contexts of a [`[deploy.workers.<key>]`](/reference/tooling/manifest/#worker-groups)
group are one Cloudflare script, so reverting it puts every member back to the
previous version together, in one step, and a member cannot be reverted alone:
naming one with `--context` is refused, with the Worker that holds it, and you
revert the group with `--worker <key>`. A call between two members of a group never
counts as contract skew, since both sides always move together.

A dry run reads Cloudflare, so it needs `CLOUDFLARE_API_TOKEN` and
`CLOUDFLARE_ACCOUNT_ID`; the token needs read access to D1 as well as Workers.

## What it refuses

Each refusal names its reason and carries a registered diagnostic code, so `bynk explain bynk.revert.database_schema_ahead` says why and what to do, and the `--format json` plan has it as `code` on the refused check. Any check that cannot be answered is a refusal. A deploy or secret change made after the plan also stops the revert before it rolls anything back.

| Check (code) | Refused when | What to do |
|---|---|---|
| `facts` (`bynk.revert.facts_missing`) | the live or target version records no deploy facts | Redeploy the previous tag. |
| `d1` (`bynk.revert.database_schema_ahead`) | the live version applied migrations the target was not built against | Migrations are forward-only, so the old code may not run on the new schema. If every one is additive, assert it with `--accept-schema-ahead <binding>`. Otherwise redeploy forward. |
| `agent` (`bynk.revert.agent_schema_older`) | the target writes an older schema version than the live one and stored instances exist, are not known to be absent, or the target is below the class's floor | The older code would fault with `NewerSchema` on newer records. Deploy a fix forward. The listing of stored objects lags a write by minutes, so within 30 minutes of the live deploy an empty listing counts as unknown. |
| `layout` (`bynk.revert.layout_older`) | the target writes an older storage layout than the live one (a layout is how an agent's state is placed in storage, recorded in each version's deploy facts) and stored instances exist, or are not known to be absent | The older code cannot read records in the newer layout: a build with the layout check faults them as `NewerLayout`, and one without it would orphan their entries. Deploy a fix forward. A build that stores each collection entry under its own key writes layout 2, so rolling back past it over stored data is refused. |
| `classes` (`bynk.revert.class_changed`) | a Durable Object class was added, removed or renamed between the two versions | Cloudflare cannot roll back across a class migration. |
| `contracts` (`bynk.revert.contract_skew`) | the target's contracts no longer match another live Worker, judged as if every selected Worker were reverted together | Revert the whole project, or redeploy forward. See [Contract skew](/book/guides/projects-build-and-deployment/contract-skew/). |
| `ids` (`bynk.revert.id_unrecorded`) | the target binds a KV namespace, database, limiter or Hyperdrive config the lock no longer records | A namespace was re-provisioned, or a config replaced, since. Redeploy forward. |
| `secrets` (`bynk.revert.secret_changed`) | a secret changed after the target was live | A rollback may restore the *old* value of a secret that was rotated since, which peers no longer accept. After a `bynk migrate sweep`, whose two changes touch only its own temporary key, pass `--accept-secret-changes`. |
| `members` (`bynk.revert.membership_changed`) | a group's target version held other contexts than the live one (a context moved into or out of the group since, or the version is from before groups) | A group is one script, so a rollback would take a member's code out of the Worker. Redeploy forward. |
| `move` (`bynk.revert.move_open`) | the Worker is a source or receiver of an [agent move](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#moving-a-context-that-hosts-agents) under way; it is refused before the account is read, and the other Workers are judged as usual | Finish the move with `bynk deploy`, or cancel it with `bynk deploy --cancel-move <context>` while no commit can have landed. |
| `move` (`bynk.revert.move_version`) | the target is a version from the middle of an agent move (its receive, commit or cancel phase), or the live version is one and `bynk.deploy.lock` has no move under way: a source after its move finished, a receiver after a cancel (rolling it back would cut off the callers rebound to it), or a move recorded by another checkout | Deploy forward, or undo the move by moving the context back with `--move-agent`. A receiver's go-live version is after the move and is judged as usual. No `--accept-*` flag clears this refusal. |
| `history` (`bynk.revert.history_unplaceable`) | the Worker's history cannot be placed (a Worker first added in the bad release has nothing before it, the live upload is out of the listed history, a gradual deployment whose stable cannot be told from the history) | Refused for that Worker only; the plan still judges the others. |

`--yes` only skips the confirmation. It never overrides a refusal.

> **Never roll back a moved source by hand.** `bynk revert` refuses across an agent move,
> and `wrangler rollback` does not. Cloudflare accepts rolling a moved context's old script
> back to its version from before the move: that version then reads and writes the
> receiver's data, under the same namespace id, and an empty orphan namespace is created on
> the old script. To undo a move, move the context back with
> `bynk deploy --move-agent <context>`, which takes the data with it.

## What it does to `bynk.deploy.lock`

A revert replaces each reverted Worker's recorded contracts with the target's.
Ids, queues and tombstones are untouched.

A Worker that is [split](/book/guides/projects-build-and-deployment/gradual-deployments/) goes back to its stable, and its `splits` entry is
removed from the lock, since the split no longer exists. A split the account no longer
has (it was promoted or put back outside Bynk) is reverted like any other Worker, going back
to its previous deployment, and its record is removed, with a note. To clear such a record without
rolling back, use [`bynk lock forget-split`](/reference/tooling/bynk-cli/#bynk-lock-forget-split). A split whose record the account contradicts, naming
another pair of versions, is refused, and
[`bynk lock forget-split`](/reference/tooling/bynk-cli/#bynk-lock-forget-split) removes the record so
that the next revert reads the split from the account's history. If that changes the file, the command says so;
commit it. Assets need nothing: they belong to the Worker version.

## After a revert

A rollback makes an older version live, so the Worker's latest *uploaded* version is
no longer the deployed one. Cloudflare then refuses a plain `wrangler secret put`
until a version is deployed. Use `wrangler versions secret put` followed by a
version deployment, or deploy first.

A version made live outside Bynk (`wrangler versions deploy`, the dashboard) is
recorded by Cloudflare like a rollback. If it never had an upload deployment,
`bynk revert` cannot find one and refuses. If it was ever deployed by upload,
`bynk revert` treats the live deployment as a rollback to that version and goes back
to what preceded that upload, which may not be what you meant. In either case, name
the version to go back to with `--to`.

## What it does not do

It never changes stored data, deletes a version, or removes a resource. Cloudflare
keeps a bounded number of versions, so a very old target may not be there. `--prune`
is unchanged: it deletes only orphaned KV namespaces and queues, never data or a Worker.
