---
title: Deploy to Cloudflare
---

Deploy a Bynk project to Cloudflare Workers with one command — every context,
in the right order:

```sh
bynk deploy
```

The first deploy checks Node and Wrangler, compiles the project, shows what it
will create, checks your Wrangler authentication, asks for confirmation, then
provisions each context's resources and deploys its Worker.

Sign in first. If your project only has services and agents, `wrangler login` is enough:

```sh
npx wrangler login
```

A project that also declares account resources, such as a KV namespace, an R2 bucket, a D1
database or a queue, needs an API token too, because there are two halves to a deploy:

- **The push** runs through Wrangler, so `wrangler login` (or
  `CLOUDFLARE_API_TOKEN`) is enough for it.
- **The account's resources** are created, checked and deleted through
  Cloudflare's API, which needs both `CLOUDFLARE_API_TOKEN` and
  `CLOUDFLARE_ACCOUNT_ID`. A `wrangler login` session is not enough, and the
  token needs the permission of each kind it touches; the sections below name
  them. Today that is KV, R2, D1, Vectorize and queues, along with Hyperdrive
  and the linked kinds.

  A deploy that needs them and lacks one stops before the confirmation, with
  nothing created, and names the missing variable and the permission. A
  redeploy whose namespaces, buckets and databases are all recorded needs
  neither, unless the project has a Vectorize index or a queue, which are
  checked on every deploy. `bynk doctor`
  shows a `cloudflare api` row for a project that declares account resources.

A Worker takes its name from its context, so `context reviews` deploys a Worker called
`reviews`. If your account already has one of that name, the deploy replaces its code. Bynk
warns you before it asks for confirmation when `bynk.deploy.lock` has no record of deploying it.
If the Worker isn't this project's, answer no and rename the context. A dry run doesn't make this check.

Use `--yes` in an automated, non-interactive invocation:

```sh
bynk deploy --yes
```

To deploy from GitHub Actions, see [Deploy from CI](/book/guides/projects-build-and-deployment/deploy-from-ci/).

## Per-environment values

A constant can take its value from `bynk.toml` at build time, so the same
source builds with different settings per environment:

```bynk,fragment
const Origin: String = env(APP_ORIGIN)
const MaxLines: Int = env(MAX_LINES, 100)
```

Set the values under `[vars]` in `bynk.toml` (and `[env.<name>.vars]` for one
environment); the build resolves each constant to a literal, falling back to the
default given to `env`. A required variable with no value, a value of the wrong
kind, and a `bynk.toml` variable no constant reads are all build errors. Keep
secrets out of `[vars]`: `bynk.toml` is committed, so use `Secrets` instead.

`bynk deploy --env staging` builds with `[env.staging.vars]`, and the plan lists
each constant with its value and where it came from. A named environment that
takes `default`'s value is called out as `shared with default: …` (also in
`--format json`, as `shared_with_default`): an `env(…)` constant left to `[vars]`
or its default, and a `Service @worker` or `Email @to` / `@allowedRecipients`
equal to `default`'s, so you see a staging Worker about to use production's value
before anything is pushed. Add `--strict-environments` to refuse that. See
[Constants](/reference/constants/) for the full rules.

## Review a plan

`--dry-run` (or its `--plan` alias) changes nothing on Cloudflare or in the
project. With `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` set, it reads
the account to see whether a resource it would create is already there, and
plans that one as `reuse`; without them it works offline:

```sh
bynk deploy --dry-run
bynk deploy --dry-run --format json
```

Arguments after `--` go straight to `wrangler deploy`, for example:

```sh
bynk deploy -- --minify
```

## From VS Code

The [VS Code extension](/reference/tooling/vscode-bynk/) deploys plan-first.
**Bynk: Deploy…** asks for an environment (the ones recorded in
`bynk.deploy.lock`, or a new one) and, in a multi-context project, whether to
deploy everything or one context. It then runs `bynk deploy --dry-run --format
json` and shows the plan: the upload order, what each context creates, reuses or
sets, the secrets it needs, and any [orphans](#orphans).

The plan's **Deploy** button runs the same `bynk deploy` in a terminal. The
extension never passes `--yes`, so `bynk` asks you to confirm there before it
changes anything. It never offers `--prune` either: orphans are listed with the
command to run yourself. Secrets stay out of the editor too. **Choose secrets
file…** passes a `--secrets-file` path for `bynk` to read, and a secret the plan
marks as required can also come from the environment or the terminal prompt.

**Bynk: Show Deploy Plan** shows the same plan with no Deploy button.

## What gets provisioned

`bynk deploy` creates exactly what your code already commits each context to —
nothing speculative. If it isn't in the generated `wrangler.toml`, it isn't
`bynk deploy`'s to create.

| In your context | What `bynk deploy` does |
|---|---|
| `consumes bynk.cloudflare { Kv }` | Creates a KV namespace and records its id |
| `capability Sessions = Kv` | Creates a KV namespace of its own for that instance, and records its id |
| `capability Archives = R2` | Creates an R2 bucket of its own for that instance, by name, and records it |
| `capability Docs = Vectorize @dimensions(768) @metric("cosine")` | Creates the Vectorize index with that configuration if the account has none of its name, checks an existing one against it, and creates the `@indexed` metadata indexes before the push; it never recreates an index |
| `capability Renderer = Container @build("containers/render") @port(8080)` | Nothing of its own: `wrangler deploy` builds the image from the Dockerfile and creates the container application. `bynk deploy` plans it, needs Docker only when it must build, and can run a prebuilt image you name in `bynk.toml` instead |
| `capability Kb = AiSearch @instance("support-docs")` | Links to the AI Search instance of that name and records it; a missing instance fails the deploy, and the deploy never creates one |
| `capability Main = Postgres` | Makes a Hyperdrive config from the connection string in the environment variable `[deploy.hyperdrive.Main]` names (or adopts a config you name by id), and records its id |
| `capability PublishLimit = RateLimit …` | Allocates the limiter a `namespace_id` and records it; nothing is created on the account |
| An `agent` | Nothing to create — the config declares its Durable Object class, and Cloudflare registers it |
| `service … from queue("n")` | Creates the queue `n` before pushing |
| `capability Events = Queue @name("n")` | Creates the queue `n` before pushing, if it isn't there |
| `capability Signups = Analytics` | Nothing to create — names the dataset; the platform makes it on the first write |
| An `on cron` handler | Nothing to create — the schedule rides the config |
| `consumes` another context | Nothing to create — it sets the deploy order |
| An `actor` with `auth = Bearer/Signature` | Sets that secret, and refuses to deploy without it |
| An `actor` with `auth = SignedCookie` | Mints its signing key (32 random bytes) when it is unset, and sets it; see [Session keys](#session-keys) |

A context using all three of the first kinds plans like this:

```
kv create ops-hub
queue create job-intake
durable object JobLedger (sqlite; advisory — Cloudflare reconciles it)
deploy ops-hub
```

### Queues

Queues are created **by name** — the name you wrote in `from queue("n")`. Before
each deploy, `bynk deploy` asks Cloudflare whether the queue is there and creates
it only if it isn't. So a queue you deleted outside Bynk comes back on the next
deploy, and a `reuse` line never means "and if it's gone, too bad".

Since that check runs on every deploy, a project with a queue needs
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` on every deploy, the token with
"Queues: Edit", even when nothing is created; without them it stops before the
confirmation. If a create is refused because another deploy made the queue in
between, the deploy finds it in the account's queue list and carries on.

Queues are created *before* the Worker is pushed, and this step is doing real
work: `wrangler deploy` does **not** create a queue for you — it checks, and
fails with `Queue "n" does not exist. To create it, run: wrangler queues create n`.
Creating them is what makes a queue-consuming context deployable in one command.

A consumer's dead-letter queue (`delivery { deadLetter: "n" }`) is created the same
way, qualified with the environment like the consumer's own queue, and recorded in
`bynk.deploy.lock` only if Bynk created it. A queue name that is longer than 63
characters once `-<environment>` is added is refused by the plan, before anything is
created.

A queue a context sends to (`capability OrderEvents = Queue @name("n")`) is
created the same way. There is one difference: `bynk deploy` records a queue
that only producers name in `bynk.deploy.lock` **only if it created it**. A
queue that was already there may belong to a Worker outside the project, so it
never becomes an orphan that `--prune` could delete. Until it is recorded, the
plan shows such a queue as `queue create or reuse n`, since it can't tell which
the deploy will do. In a named environment the
producer's queue is qualified as a consumer's is (`n-staging`), so staging
never sends into the default environment's queue.

Right after a create, Cloudflare can take a few seconds to show it. A queue
`bynk deploy` has just created may be missing from the account's queue list,
and on a first deploy a new Worker's lookup can answer that it doesn't exist
yet. So the deploy waits, for up to 30 seconds, until the new queue or Worker
shows up, and then carries on: the push finds the queue, and a new Worker's
triggers (workers.dev, routes, crons) are applied in the same run. If it still
hasn't appeared, the deploy stops and says the platform is lagging; run
`bynk deploy` again to finish. What was created is already recorded, so nothing
is created twice.

When the deploy did have to wait, it says for how long, so a slow platform is
visible in the output:

```text
bynk: note: Cloudflare showed the queue `jobs` after 3 s
```

A queue or Worker that was there at once prints nothing.

A Worker is built once for every environment, so under `--env` the deploy also
tells each Worker that consumes a queue which environment it is in. Its queue
entry then takes a batch only for the queue deployed under that batch's exact
name: in `staging`, `jobs-staging` reaches the `jobs` consumer and
`jobs-high-staging` reaches the `jobs-high` consumer. A batch from a queue the
Worker doesn't consume there is never acknowledged unhandled: it is logged as
`queue <name> unrouted`, reported as a fault and retried. After its retries it
goes to the queue's dead-letter queue if the queue has one; otherwise
Cloudflare deletes it.

When a Worker you keep stops consuming a queue (you delete its `from queue("n")`
service), the deploy detaches the Worker from the queue before it pushes the new
version. Cloudflare refuses a version without the queue's handler while the queue
still lists the Worker as its consumer (`Queue handler is missing`, `11001`). The
plan says so, with or without `--prune`:

```text
consumer detach jobs from shop
redeploy shop
```

Only this Worker's own consumer is detached. Another Worker reading the same queue,
or an HTTP pull consumer, is left as it is. The queue itself stays, unless
`--prune` deletes it as an orphan. If a later step fails, the next deploy detaches
nothing more and carries on.

`bynk.deploy.lock` records which queues each Worker consumed at its last push. A
Worker last pushed by an older `bynk` has no such record, so its next deploy asks
Cloudflare instead, about each queue the lock records that the Worker no longer
consumes, and says what it detached:

```text
bynk: note: detached the Worker `shop` as a consumer of the queue `jobs`, which it no longer consumes, before pushing it (the ledger had no record of what it consumed, so the account was asked)
```

A Worker that consumes both `jobs` and `jobs-staging` can't be deployed with
`--env staging`. There, `jobs` is deployed as `jobs-staging`, which is the other
queue's name, so the plan refuses the environment rather than let one
consumer's messages reach the other. Rename one of the queues, or deploy to
another environment.

#### Event queues

Each service that subscribes to an event (`from Events(E)`) has its own queue,
and a dead-letter queue beside it. `bynk deploy` creates both before the push,
with a 14-day message retention (1 day on Workers Free, which allows no more),
and the plan shows them as event delivery's:

```text
event queue create bynk-dl-shop-ledger-onplaced-e91037e4 (event dead letters)
event queue create bynk-ev-shop-ledger-onplaced-e91037e4 (event delivery)
```

You never name these queues: their names are reserved, so one already on the
account is Bynk's and is adopted. Each environment has its own pair. An
orphaned event queue is deleted only by `bynk deploy --prune --force`, because
it may still hold events that haven't been delivered: deleting drops any
queued events, and Cloudflare doesn't refuse it.

Cloudflare deletes a queue's messages without warning, so before `--prune`
deletes any orphaned queue, an event queue or one you declared, Bynk reads that
queue's backlog for the last 30 minutes from Cloudflare's analytics. The figure
is an approximate per-minute average that lags behind the queue, so treat it as
a guard and not a count. A queue with any backlog is kept and the deploy fails,
naming the size; so is a queue whose backlog can't be read, which needs the API
token to carry "Account Analytics: Read". Wait for the queue to drain and
deploy again, or add `--prune-backlog` to delete it and lose what it holds.

`--dry-run` can't show a backlog: it makes no calls to Cloudflare's analytics,
and a queue's backlog is only worth reading at the moment `--prune` is about to
delete it, so the figure appears in the prune output and not in the plan.

On Workers Free, Cloudflare's Queues allowance of 10,000 operations a day caps
event delivery at about 3,300 deliveries a day. Past it, sends fail and
deliveries wait for 00:00 UTC. Free also keeps undelivered events for 1 day at
most (14 days on paid plans), so an event that waits longer is lost.
Production event workloads need Workers Paid. The plan and `bynk doctor` say
so for every project with subscribers, since Bynk doesn't read your account's
plan. When Workers Free refuses the 14-day retention, the deploy creates the
event queue with 1 day instead and says so:

```text
bynk: note: Workers Free keeps undelivered events for 1 day at most (14 days on paid plans)
```

A queue's retention is fixed when the queue is made: Bynk never changes it
afterwards. So a queue made on Workers Free keeps its 1 day after the account
moves to Workers Paid, and each later deploy says so. To get 14 days, let the
queue drain, delete it on Cloudflare, and deploy again: the deploy makes it
anew, with 14 days.

### Durable Objects

Each agent compiles to a Durable Object class. The generated `wrangler.toml` declares
every one of them in Cloudflare's `exports` map:

```toml
[exports.JobLedger]
type = "durable-object"
storage = "sqlite"
```

There's no `[[migrations]]` block and no migration tag. On every deploy,
Cloudflare compares the classes your config declares with the Durable Object
namespaces the Worker already has, and creates whichever are missing. So adding
an agent to a context you've already deployed just works: the next
`bynk deploy` registers it. (Events do not use a Durable Object: a publisher sends
to each subscriber's queue. A Worker deployed earlier that still hosts the events
fan-out class pushes a tombstone for it, and the plan says it is retiring a
stateless class.)

The plan's Durable Object lines are **advisory**, and worth understanding:

> **Understand — Cloudflare owns your Durable Object namespaces, not Bynk.** The
> plan lists the classes the push will *declare*, and never claims to know which
> namespaces already exist. `bynk.deploy.lock` deliberately keeps **no** record of
> them. A second record could disagree with the account (a class deleted outside
> Bynk, an account reset), and you'd be debugging Bynk's memory instead of your
> deployment.

Removing an agent is **loud**, twice over. `bynk deploy` refuses first, with
`bynk.agent.class_removed`, because the agent is still recorded in
`bynk.schema.lock`. If you take its entry out of the lock, Cloudflare refuses the
push instead, and the Worker you already deployed keeps serving:

```text
✘ [orphaned_provisioned_namespace] class 'Tally': class 'Tally' has a provisioned
  Durable Object namespace (…) but is neither in code nor in `exports`. This is
  an orphan; declare a `deleted` tombstone for the class to retire it.
```

Bynk never deletes or moves an agent's data unless you declare it:

- **`agent Basket replaces Cart`** emits a `renamed` tombstone
  (`[exports.Cart] state = "renamed" renamed_to = "Basket"`). Cloudflare moves
  `Cart`'s stored data to `Basket`. The plan shows
  `rename durable object Cart → Basket (moves its stored data)`.
- **`removed agent Wishlist`** emits a `deleted` tombstone. Cloudflare deletes the
  class and **all of its stored data, with no undo**. The plan shows
  `delete durable object shop.Wishlist (all stored data; irreversible)`.
  - **Confirming it.** `bynk deploy` won't push it until you confirm it by name:
    type the name at the prompt, or pass `--confirm-delete shop.Wishlist`
    (repeatable). `--yes` alone never deletes, and a `--confirm-delete` for a class
    nothing deletes is refused.
  - **Later deploys.** You confirm a deletion once. `bynk.deploy.lock` records the
    push that carried it, so a later deploy shows it as `already deleted by an
    earlier deploy` and asks nothing. A `--confirm-delete` left in a CI script for
    it is not refused.
- **A rename, once applied,** reads `already applied by an earlier deploy` in later
  plans, the same way: `bynk.deploy.lock` records the push that carried it.
- **Changing an agent's `@jurisdiction`** mints different Durable Object ids, which orphans
  every existing instance. The plan shows
  `change jurisdiction of durable object shop.Learner (none → eu; …; needs --confirm-jurisdiction shop.Learner)`,
  and the deploy won't push it until you confirm it by name, at the prompt or with
  `--confirm-jurisdiction shop.Learner` (repeatable). `--yes` alone never confirms it. Bynk
  records only the jurisdiction each class was last pushed under (`agent_jurisdictions` in
  `bynk.deploy.lock`), never a claim that a namespace exists: a stale entry at worst asks for a
  confirmation it did not need. See [data residency](/reference/agents/#jurisdiction).

Keep each declaration until a deploy prints Cloudflare's `stale_tombstone` notice
for it ("has no effect"), then delete it from your source. A renamed class gets a
new binding name (`BASKET`); if you hand-wrote a binding to the old one in your own
Wrangler config, update it.

**Rolling back.** Each agent's stored record carries the schema version of the
build that wrote it (`__v`). Redeploying an older build after a newer one has
written state makes those agents fault on load with `NewerSchema`, rather than
read a shape they don't know and write it back. Nothing is lost: deploy forward
again, or move the data by hand through your own handlers. See
[Change stored state safely](/book/guides/agents-and-state/stateful-agent/#change-stored-state-safely).

**Retiring migration steps.** [`bynk migrate sweep`](/reference/tooling/bynk-cli/#bynk-migrate-sweep)
wakes every stored agent instance in your deployed Workers, so the `migrate` steps
older instances needed can be deleted. For the length of a run, each Worker holds a
temporary secret, `BYNK_MIGRATE_KEY`, which signs the sweep's calls to its reserved
`/_bynk/migrate/` route. The sweep sets it first and deletes it when it finishes,
fails or is interrupted. Each set and delete creates a Worker version. Outside a run
the route answers `404`. If a sweep reports it couldn't delete the secret, delete it
yourself with the `wrangler secret delete` command it prints. After a sweep raises a
class's floor, roll back only to a build at or above it. See
[Retire old migration steps](/book/guides/agents-and-state/stateful-agent/#retire-old-migration-steps).

Each agent is a **SQLite-backed** Durable Object. That's the only backend the
Workers Free plan allows, and the one Cloudflare recommends on every plan. Your
agent code doesn't change, because a SQLite-backed Durable Object keeps the same
key-value storage API.

> **Breaking — Workers deployed by Bynk 0.309.10 or earlier.** Those versions
> created agents as **key-value-backed** Durable Objects. That only ever worked on
> the Workers Paid plan: the Free plan refuses a key-value-backed class
> (`code: 10097`), so a Free-plan account has no such Worker. Cloudflare can't
> change a class's backend in place, so redeploying such a Worker now fails. Delete the
> Worker (`wrangler delete`) and run `bynk deploy` again. **Deleting the Worker deletes its agents' stored state**,
> so if you need that state, read it out through your own handlers first and
> write it back after the redeploy. A Worker first deployed by 0.309.11 or later
> already has SQLite-backed agents and redeploys as it is: Cloudflare takes its
> classes over into `exports` with their state intact.
>
> This can't be undone either: once a Worker has deployed with `exports`,
> Cloudflare won't accept a `[[migrations]]` config for it again, so an older
> Bynk can't redeploy it.

## Secrets

`bynk deploy` sets your secrets before your code can serve a request, and
forgets them. A Worker that is already deployed gets them first, with
`wrangler secret put`, and then the push. A new Worker gets them in the same
upload as its code (`wrangler deploy --secrets-file`), so its first version
already has them. Values go from wherever you keep them straight to wrangler —
on stdin, or for a new Worker in a temporary file only you can read. That file
is deleted as soon as the upload ends, even if you press Ctrl-C or CI sends
`SIGTERM`: `bynk` waits for wrangler to stop before it exits. Only a `SIGKILL`
can leave the file behind, and the next `bynk deploy` deletes it. Values are
never written to `bynk.deploy.lock`, to generated config, or to the plan.

Each secret set prints its name, never its value:

```
bynk: set secret `AUTH_JWT_SECRET` on `api`
```

On a new Worker the line ends `, with its first version`. If your wrangler is
older than 4.74.0, which can't upload secrets with a new Worker, the deploy says
so and sets them just after the first push. For that moment the new Worker
answers `401` to any route that needs a secret.

Give secrets to `bynk deploy --secrets-file`, not to wrangler after `--`. A run
that includes a new Worker refuses `-- --secrets-file`, because that upload
already passes its own file.

Every line of the plan is marked with how Bynk came to know the name:

```
secret set AUTH_JWT_SECRET (declared)
secret set STRIPE_KEY (read)
secret set LEGACY_TOKEN (supplied)
deploy api
```

**Declared** — an actor's `auth` secret:

```bynk,fragment
actor User { auth = Bearer(secret = "AUTH_JWT_SECRET"), identity = UserId }
```

The name is right there in your source, so `bynk deploy` reads it out of your
compiled project. You supply the value; you never name it.

**Read** — a `bynk.Secrets` lookup:

```bynk,fragment
let key <- Secrets.get("STRIPE_KEY")
```

Bynk sees this name too, as long as you pass a literal.

**Supplied** — anything you name yourself with `--secrets-file` or `--secret`,
that Bynk didn't find on its own.

The difference between `declared` and `read` is **not** how much Bynk knows about
them — it saw both names in your source. It's what happens when the value is
missing, and that follows from their types:

| | If you don't supply a value |
|---|---|
| `declared` — an actor's `auth` secret | **The deploy fails**, naming it. Unset, the Worker 401s every request. |
| `read` — a `Secrets.get("…")` name | **A warning.** `get` returns `Option`, so your code already handles `None` — Bynk won't refuse to ship a program that's correct. |

> **Understand — a `read` line is a warning, not a promise.** `Secrets.get` takes
> an ordinary `String`, so `Secrets.get(pickAName())` is legal Bynk and no
> compiler pass can say what it will ask for. When Bynk sees one it tells you at
> compile time:
>
> ```
> warning: bynk.secrets.computed_name
>   `Secrets.get` is called with a computed name, so `bynk deploy` cannot know
>   which secret this context reads
> ```
>
> …and the plan admits it:
>
> ```
> secrets incomplete api (reads at least one name the compiler cannot see)
> ```
>
> The same line appears when the Worker composes an adapter whose provider is
> `given Secrets`: the adapter's TypeScript binding can read any name, and the
> compiler cannot see into it. A literal `Secrets.get("X")` in a `provides`
> body, or in a function `given Secrets`, is collected like one in a handler.
>
> **That line is the important one.** Without it, a short `read` list would be
> the most dangerous thing Bynk could show you: a list that's usually right gets
> trusted, and the one computed name it misses becomes a `None` in production
> that nobody thought to check for. So Bynk lists what it saw, and says plainly
> when that isn't everything.
>
> It would have been easy to forbid computed names instead — every `Secrets.get`
> in Bynk's own tree passes a literal, so the rule would cost nothing today. It
> isn't done because choosing a secret at runtime is a reasonable thing to want,
> and a language shouldn't take that away to make a deploy tool's list tidier.

### Supplying values

Names and values are separate questions. Names come from your actors (declared),
your `--secrets-file`'s keys, and each `--secret NAME`. Values are looked up per
name:

1. `--secrets-file` — a dotenv-style `NAME=value` file. Don't commit it.
2. The environment — checked for names Bynk already knows.
3. A prompt, if you're at a terminal.

```sh
bynk deploy --secrets-file .secrets.env          # names and values
STRIPE_KEY=sk_live_… bynk deploy --secret STRIPE_KEY   # value from the env
```

The environment is a **value** source only. `bynk deploy` never scans it for
names — deciding "these look like secrets" over your whole shell and uploading
them is not something a deploy tool should do to you.

In CI, where there is no terminal to prompt at, a missing value is a hard error
naming the secret. It is never a blank.

### Re-deploying

Cloudflare doesn't give secret values back, so `bynk deploy` can't compare yours
to what's up there — it can only see which names are **set**. So the default is
set-if-absent:

```
bynk: secret `AUTH_JWT_SECRET` is already set on `api`, skipping — use --force to overwrite
```

Pass `--force` when you've rotated a value. The default skips deliberately:
setting every secret on every deploy would cut a fresh Cloudflare secret version
each time, for nothing.

One consequence worth knowing: the plan never reads the Worker's secrets, so it
says `set` for everything, and the skip shows up when you actually run.

### Session keys

A [`SignedCookie`](/reference/actors/#signed-cookies) actor signs the session cookies it issues, so
it needs a key, and the key has to be long and random. You never choose one: when the variable named by
`secret` is unset, `bynk deploy` mints 32 random bytes (unpadded base64url), sets it on the Worker and
prints only its name, as for any secret. A plan lists it as `managed`.

- **Re-deploying keeps it.** A key the Worker already holds is left alone, so redeploying does not log
  anyone out.
- **`--force` replaces it, and ends every session signed under the old key.** Cloudflare never returns a
  secret's value, so `deploy` cannot keep a minted key as the `previous` one.
- **To rotate without a global logout,** supply the keys yourself (in `--secrets-file` or the
  environment): the new key as `secret`, and the old one, from your own record, as the actor's `previous`
  variable, which you set with `wrangler secret put`. Keep `previous` for one `ttl`, then remove it. A
  value you supply is checked here: it must be base64url of at least 32 bytes, so a weak key is refused
  at deploy rather than faulting the first login.
- **Contexts that share a key get one key.** A login service that issues the cookie and an API guarded
  by it list the same variable, and a cookie only verifies if both hold the same value. A first deploy
  mints one value and sets it on both. If one of them already holds a key and another does not, or a
  `--context` run reaches only some of them, `deploy` refuses and asks you to supply the value yourself
  (Cloudflare never returns a secret's value, so it cannot copy one across).
- **`bynk dev` uses a local key derived from the variable's name**, the same in every session (so two
  `bynk dev --context` sessions side by side accept each other's cookies) and different for each actor. It
  is for local development only; `deploy` never uses it. A `--var NAME:value` you pass after `--` is yours
  and is left alone.

### Edge keys

Each pair of contexts that talk to each other, a caller and the context it
calls or a publisher and a subscriber, shares a key of its own, which you never
write. The sender holds it as `BYNK_CALL_TO_<CALLEE>` and the receiver as
`BYNK_CALL_FROM_<CALLER>` (the context's name in capitals, a dot written `__`).
Every cross-context call and event delivery is signed with it, and a Worker
refuses one whose signature does not check out. Their paths (`/_bynk/call/…`,
`/_bynk/event/…`) answer on the Worker's public address too, so without the
signature anyone could call your `on call` services, claiming any context as the
caller. With it, a context can claim only its own name. The plan lists each key
on the context that holds it:

```
secret set BYNK_CALL_FROM_COMMERCE__ORDERS (managed)
deploy commerce-payment
secret set BYNK_CALL_TO_COMMERCE__PAYMENT (managed)
deploy commerce-orders
```

`bynk deploy` mints every key and never shows or stores the value. Both ends of
an edge must hold the same key, and Cloudflare won't give one back, so:

- A first deploy, a new edge, or an edge where either end lacks its key mints a
  fresh key and sets it on **both** ends. Calls along that edge can fail for the
  moment between one end taking the new key and the other.
- A redeploy where both ends hold the key leaves it alone. `--force` rotates the
  key of every edge the run deploys both ends of, and so does redeploying a
  Worker after it was deleted. So does an edge whose Workers changed under an
  [agent move](#moving-a-context-that-hosts-agents): `bynk.deploy.lock` records
  the Worker each end's key was set against, and a plain `bynk deploy` re-keys
  an edge whose recorded pair is not the one it now plans. A run that does not
  deploy both ends (`--context`) cannot, and its plan warns instead.
- **A rotation keeps the key it replaces working for 15 days.** The consumer holds
  an edge's key in one of two slots (`BYNK_CALL_FROM_<CALLER>` and
  `BYNK_CALL_FROM2_<CALLER>`). A rotation puts the new key in the slot the live
  one is not in, then marks the old slot with the instant it stops verifying
  (`BYNK_CALL_UNTIL_<CALLER>` or `BYNK_CALL_UNTIL2_<CALLER>`, whole seconds since
  the Unix epoch). The consumer is deployed before its producer, so no message is
  signed under a key the consumer cannot verify. A signed message waits in a queue
  for up to 14 days and is verified when it is delivered, so a message signed
  under the old key before the rotation is still admitted, and a `Producer`
  refinement does not lose it. The consumer checks the instant itself, so the old
  key stops working on schedule even if no later deploy runs; the next deploy
  past it deletes the old slot and its marker, and the plan says so. Cloudflare
  never returns a key's value, so the old key is never copied: it stays where it
  is. A second rotation inside the window is not planned: the edge is left as it is, and a warning says so, because replacing either key could overwrite the one a producer still signs with. Rotate again after the window ends, or revoke.
- **If the old key leaked, do not wait it out.** `bynk deploy --revoke-previous-edge-key
  <context>` (repeatable) re-keys every edge key on that context at once and
  deletes the old key, so it stops verifying immediately. A message still in a
  queue that was signed under it is then refused, not handled. It needs both
  Workers of each edge in the run, and a revoke that cannot be applied stops the
  deploy rather than leaving the key working.
- `--context NAME` can't mint a key for an edge whose other end it doesn't
  deploy. If such an edge lacks its key, the deploy stops before pushing
  anything and asks for a whole-project deploy.

If a deploy that is rotating keys stops partway, the two ends of an edge can
hold different keys, and a plain rerun keeps both. The deploy names those edges
when it stops. Rerun `bynk deploy --force` to set one key on both ends. Until you
do, calls along the edge keep working while the consumer still accepts the
previous key, which is 15 days after a rotation, and are refused at once after a
revoke.

You can't supply an edge key: one in `--secrets-file` is ignored, since spread
to every context it would break the edges it doesn't belong to. `bynk dev` and
`bynk test` use a fixed local key. A Worker you push with `wrangler deploy`
yourself needs its keys set too.

A key is a name the context is known by, so a context whose name can't be
written as one is refused at deploy: each dot-separated part must be lowercase
letters and digits, start with a letter, and use single underscores.

#### Foreign callers

A Worker that isn't Bynk can call a context's `on call` services once the context
declares it as a foreign caller:

```bynk,ignore
actor Ledger { auth = Foreign(secret = "LEDGER_CALL_KEY", worker = "ledger-svc") }

service status {
  on call(id: String) -> Effect[Result[String, String]] by who: Caller | Ledger { … }
}
```

The plan lists the secret on the context that declares it:

```
secret set LEDGER_CALL_KEY (managed)
```

The deploy mints the secret and sets it on your context. Your deploy never
writes to a Worker it doesn't own, so it then prints the command that hands
the secret to the other Worker's operator:

```
bynk: note: minted LEDGER_CALL_KEY for `Ledger`, a foreign caller of `shop.orders`. Its operator sets it on their Worker:

  printf '%s' '<value>' | npx wrangler secret put BYNK_CALL_TO_SHOP__ORDERS --name ledger-svc
```

The command names your project's own runner: `pnpm dlx wrangler …` under pnpm, `bunx wrangler …` under bun, `npx wrangler …` otherwise (Yarn classic has none, so it prints `npx`).

The deploy prints the value only this once. It can't read it back later, so if
you lose it, run `bynk deploy --force` to mint and print a new one; the
foreign Worker then needs the new value. To share a value you already hold,
supply it (`--secrets-file`, or `LEDGER_CALL_KEY` in the environment). The
deploy then sets yours and prints nothing. Only your end is yours to set, so
`--context` can mint these too. The foreign Worker signs each call as `Ledger`,
as the [wire format](/reference/wire-format/#foreign-callers) describes.
`bynk dev` gives the secret a fixed local value.

A TypeScript Worker calls through the typed client the build generates for the
context, `bynk-client.ts` ([TypeScript client](/reference/typescript-client/)).
Pin the contract that client was generated at in `bynk.foreign.toml`, beside
`bynk.toml`, and the deploy refuses a build that would break it
(`bynk.deploy.foreign_contract_skew`) until you regenerate the client and update
the pin. A foreign caller with no pin is reported, with the lines to add:

```
bynk: warning: 1 foreign caller has no pin in bynk.foreign.toml, so a contract change that breaks its client would not be refused. To pin, add:

  ["shop.orders".Ledger]
  status = "226b9939f85e69ea"
```

#### Upgrading from the shared call secret

A project deployed before edge keys used one secret, `BYNK_CALL_SECRET`, on
every Worker. Workers read their edge keys, not that secret, and refuse
calls from Workers still on it, and the other way round. So:

1. Redeploy the **whole project** once (`bynk deploy`, not `--context`). Every
   edge lacks its key, so the deploy mints and sets them all. Calls between a
   Worker already pushed and one not yet pushed fail until the run finishes.
2. Optionally delete the old secret from each Worker, which nothing reads:
   `wrangler secret delete BYNK_CALL_SECRET --name <worker>` for each Worker
   (the context's name with its dots as dashes, as the plan shows it).

### Several KV namespaces

Each [derived capability](/reference/capabilities/#derived-capabilities)
(`capability Sessions = Kv`) is a namespace of its own. The plan gives it a line
of its own, with its binding:

```
kv create shop-cart
kv create shop-cart-price-cache (KV_PRICE_CACHE)
kv create shop-cart-sessions (KV_SESSIONS)
deploy shop-cart
```

The first line is the bare `Kv`'s namespace, titled with the Worker's name. It
appears only if the context uses the bare `Kv`. An instance's namespace is
titled `<worker>-<capability>`. Both get an environment suffix under `--env`
(`shop-cart-staging`, `shop-cart-sessions-staging`). Each id is
recorded in `bynk.deploy.lock` under its Worker and its binding, and only ever
written into the generated `wrangler.toml` immediately before the push.

Creating and deleting a namespace goes through Cloudflare's API, so it needs
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token with "Workers KV
Storage: Edit". Before each redeploy reuses a recorded namespace, the deploy
lists the account's namespaces and creates again any that were deleted by hand.
Without the variables that check is skipped, the ledger is trusted, and the
plan says so in a note.

Titles are account-wide, so two of a project's namespaces must not share one:
Worker `shop` with `capability CartSessions` and Worker `shop-cart` with
`capability Sessions` would both be `shop-cart-sessions`. `bynk deploy` refuses
that before planning, `--dry-run` included, and names both namespaces.

### R2 buckets

Each [`R2` instance](/reference/bynk-capabilities/#object-storage-r2)
(`capability Archives = R2`) is a bucket of its own. There is no id to mint: the
name is the identity, so the plan says `create` until the ledger records the
bucket and `reuse` after:

```
r2 create shop-cart-archives (R2_ARCHIVES)
r2 create shop-cart-indexes (R2_INDEXES) in jurisdiction eu
deploy shop-cart
```

A bucket is named `<worker>-<capability>`, with an environment suffix under
`--env` (`shop-cart-archives-staging`), and created through Cloudflare's API,
in its `@jurisdiction` when it has one. That needs `CLOUDFLARE_API_TOKEN` and
`CLOUDFLARE_ACCOUNT_ID`, the token with "Workers R2 Storage: Edit", when a bucket
is created; a recorded bucket is reused without a call. If the create is refused
because the name is taken, the deploy asks the account for the bucket by name:
one this account holds is adopted, and one another account owns stays a
failure. R2 allows
3 to 63 lowercase letters, digits and hyphens, not starting or ending with a
hyphen. A derived name outside that is refused at plan time, naming the
instance, as is a name two instances would share. R2 bucket names are treated
as account-wide, so a name another environment's bucket already holds is also
refused. The ledger records each bucket's name and jurisdiction under its Worker
and binding, in `r2_instances`.

Removing or renaming the capability leaves an orphan, reported as
`orphan r2 shop-cart R2_ARCHIVES (shop-cart-archives; not deleted)`.
`--prune` never deletes a bucket: it holds data, and R2 refuses to delete a
non-empty one. Delete it yourself, then remove its entry from
`bynk.deploy.lock`. Changing `@jurisdiction` cannot move a bucket: the plan
says `recreate`, creates a new bucket, and leaves the old one and its objects
where they are, so deploy refuses without `--yes` until you have a plan for the
data. The old bucket stays in the ledger and is reported as an orphan
(`orphan r2 shop-cart R2_INDEXES (shop-cart-indexes, jurisdiction fedramp; not deleted)`)
until you remove its entry. `bynk dev -- --remote` binds the recorded buckets and refuses one no
deploy has created.

### Vectorize indexes

Each [`Vectorize` instance](/reference/bynk-capabilities/#vector-indexes-vectorize)
(`capability Docs = Vectorize @dimensions(768) @metric("cosine")`) is an index of
its own, which the deploy creates because it is state your project owns. The plan
says `create` the first time and `reuse` after:

```
vectorize create shop-cart-docs (VECTORIZE_DOCS, 768, cosine; metadata indexes category:string)
```

An index is named `<worker>-<capability>`, with an environment suffix under
`--env`, and made through Cloudflare's API in the dimensions and metric the
declaration states. Cloudflare takes 1 to 64 bytes of lowercase letters, digits,
hyphens and underscores, starting with a letter; a name the environment suffix
would push past that, or two instances would share, is an error naming the
instance.

Every deploy of a project with a `Vectorize` reads its indexes through Cloudflare's API, so
every such deploy needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token with
"Vectorize: Edit", even when nothing is created; without them it stops before the
confirmation.

An index's dimensions and metric cannot change once it exists, and recreating it
would delete every vector in it, so **the deploy never recreates one**. Every
deploy checks an existing index against the declaration; on a mismatch it fails
before pushing anything, naming both configurations, and changes nothing. Rename
the instance to get a new index, change the declaration back, or delete the
index by hand and reindex.

The `@indexed` metadata indexes are created straight after the index and before the
Worker that writes vectors is pushed, because a vector written before its
property's index existed is not covered by it until it is written again.
Cloudflare builds a metadata index asynchronously, so a deploy that created one
waits (for up to five minutes, printing a progress line) until every new one is
listed, and only then pushes the Worker. If one is still not listed by then, the
deploy fails without pushing: run it again once they are. A deploy that creates no
metadata index does not wait. Adding an
entry to `@indexed` later creates the new metadata index and prints a warning that
vectors already stored need an upsert to be filterable on it. Removing one is
reported and left in place, since a metadata index holds no data of its own but
removing it would silently break a query that filters on it.

To use an index that already exists (made by hand, or shared with another system),
name it for an environment in `bynk.toml`:

```toml
[deploy.vectorize.Docs]
index = { production = "docs-prod" }
```

Under `--env production` the plan says `vectorize adopt docs-prod (...)`. The index
must exist (the deploy never creates an adopted one) and must match the
declaration, which is checked the same way; a metadata index it lacks is reported
with the `wrangler` command that makes it, not created. An adopted index keeps its
own name, is recorded as adopted, and is never deleted, not even by `--prune`.
Other environments still create theirs.

`bynk dev` never uses an index the deploy made. A `Vectorize` has no local
simulation, so name an index of your own for it, per capability, in `bynk.toml`:

```toml
[dev.vectorize-index]
Docs = "docs-dev"
```

It binds that index, remotely, and checks it against the declaration on the first
call; a capability with no entry is unbound and a call to it fails, naming the entry
to add. See [the manifest reference](/reference/tooling/manifest/#binding-a-vectorize-index-under-bynk-dev).

A renamed or removed instance leaves its index recorded and reported as an orphan
(`orphan vectorize shop-cart VECTORIZE_DOCS (shop-cart-docs; deleted by --prune)`).
`--prune` deletes it behind the same confirmation as a KV namespace, naming the
index and saying its vectors go too. It is never deleted otherwise.

### Containers

Each [`Container` instance](/reference/bynk-capabilities/#containers-container)
(`capability Renderer = Container @build("containers/render") @port(8080)`) is a
Durable Object class backed by a Docker image. `bynk deploy` neither builds nor
pushes the image: it hands the Worker to `wrangler deploy`, which builds the image
from the Dockerfile `@build` names, pushes it to Cloudflare's registry and creates
or updates the container application. The plan says so, and names where the image
comes from and the instance type Bynk passes when the container starts:

```text
container __Container_Renderer (image: build from containers/render; instance standard-1; reconciled by Cloudflare)
```

The plan states no price. A running container costs money; see Cloudflare's
[Containers pricing](https://developers.cloudflare.com/containers/pricing/) and
[limits](https://developers.cloudflare.com/containers/platform/limits/) pages.

**Docker.** Building an image needs a running Docker daemon. A deploy with an image
to build checks for one before it authenticates or asks for confirmation, and if
there is none it stops, naming the container, the missing tool and the two ways
out: start Docker, or run a prebuilt image. `bynk deploy --dry-run` shows the plan
and builds nothing, so it never needs Docker; it does not call `wrangler deploy
--dry-run`, which builds a Dockerfile image. `bynk doctor` has a `docker` row under
`deploy`; it only warns when the project declares a container. In CI, a hosted
runner has Docker, so the deploy builds there. A setup that only runs `wrangler
versions upload` neither builds nor rolls out an image, so deploy with `bynk
deploy`.

**Wrangler.** A Worker with a container needs no more of wrangler than any other
Worker: the general minimum is past the first version that accepts the
`durable_object` scheduling policy the generated configuration uses (4.136.0).

**Adopting a prebuilt image.** A team that builds elsewhere, or deploys from a
machine without Docker, names an image per environment in `bynk.toml`, as the
Hyperdrive and Vectorize sections do:

```toml
[deploy.containers.Renderer]
image = { production = "registry.cloudflare.com/<ACCOUNT_ID>/renderer@sha256:<DIGEST>" }
```

The image has to be in Cloudflare's own registry and named by digest: Docker Hub,
Amazon ECR and Google's registry are not supported for this kind of container, and
a tag is not a digest. Under `--env production` the plan says `image: adopted
registry.cloudflare.com/…` and nothing is built; another environment still builds.
The deploy rewrites the generated `[containers.images.Renderer]` entry to that
`image` for the run, records the reference in `bynk.deploy.lock`, and shows a
changed or dropped adoption on the next plan (`was adopted …`). An entry that names
no container of the project is refused, as an entry that matches nothing would
build an image you meant to adopt.

**Reverting.** `bynk revert` of a Worker with a container says that the rollback
restores the image for *new* starts only: instances already running keep the image
they started with until they stop. This is read from Cloudflare's documentation and
has not been confirmed on a real account.

**Orphans.** A renamed capability is a new class and an orphaned one, so the push
fails loudly as it does for an agent. Nothing here tombstones a
container class.

### Rate limiters

Each [`RateLimit` instance](/reference/bynk-capabilities/#rate-limiting-ratelimit)
(`capability PublishLimit = RateLimit @limit(20) @period(60.seconds)`) needs a
`namespace_id`: a number, unique on the Cloudflare account, that names its
counters. Cloudflare doesn't mint one; you choose it, so `bynk deploy` allocates
it in the ledger and nothing is created on the account:

```
ratelimit allocate RATELIMIT_PUBLISH_LIMIT
deploy shop-cart
```

The first deploy derives a starting number from the environment, the Worker and
the binding, takes the first number from there up that no limiter in any
environment of `bynk.deploy.lock` holds (environments may share an account), and
records it, in `ratelimit_instances`, before the push. Starting from the Worker's
name keeps two Bynk projects on one account apart: each has its own ledger and
can't see the other's ids, but a Worker's name is unique on the account, so their
limiters start in different places. They would only meet by a hash collision in
a range of a billion. Later deploys reuse it
(`ratelimit reuse RATELIMIT_PUBLISH_LIMIT (namespace 1000)`), and under `--env`
the environment gets its own. In CI an unrecorded limiter is refused, as an
unrecorded KV namespace is: deploy locally first and commit the ledger, or a CI
run would allocate an id it can't keep and reset the counters next time.

Changing `@limit` or `@period` is an ordinary redeploy that keeps the id: they
are the binding's configuration, not an account resource. Removing the
capability forgets its row once the push succeeds. Nothing can tell whether a
Worker that `bynk deploy` doesn't manage, on the same account, already uses a
number; if one does, the two would share counters. Hand-chosen ids are usually
small, and allocated ones rarely are.

### Analytics Engine datasets

An `Analytics` instance (`capability Signups = Analytics`) writes to a dataset
named for its Worker and the capability, in snake case: `shop.cart`'s `Signups`
is `shop_cart_signups`. In a named environment the name gains `_<env>`, with
`-` as `_` (`shop_cart_signups_staging`), so staging never writes into the
default environment's dataset.

There is nothing to create: the platform makes a dataset on its first write,
and it has no id. So the ledger records nothing, the plan names the dataset
without an action (`dataset shop_cart_signups (ANALYTICS_SIGNUPS; created on
first write)`), and `--prune` never deletes one. If a dataset with the derived
name is already on the account, the Worker writes into it.

Two instances whose names meet are refused before the plan, since their events
would mix for good: `shop.cart`'s `Signups` and `shop`'s `CartSignups` are both
`shop_cart_signups`, and `shop`'s `SignupsStaging` is `shop`'s `Signups` under
`--env staging` (checked once the project has deployed to `staging`). Rename one
capability.

### D1 databases

Each [`D1` instance](/reference/bynk-capabilities/#sql-databases-d1)
(`capability Orders = D1`) is a database of its own, named `<worker>-<capability>`
with an environment suffix under `--env` (`shop-cart-orders-staging`).
Cloudflare mints its id, so the plan says `create` until the ledger records the
database and `reuse` after:

```
d1 create shop-cart-orders (D1_ORDERS)
deploy shop-cart
```

The first deploy creates the database through Cloudflare's API, records the
name and the `database_id` Cloudflare minted, in `d1_instances`, before the push
(an interrupted run never makes a second one), and writes both into the
generated `[[d1_databases]]` entry. Creating one needs `CLOUDFLARE_API_TOKEN` and
`CLOUDFLARE_ACCOUNT_ID`, the token with "D1: Edit"; a recorded database is reused
without a call. If the create is refused and a database of exactly that name is
already on the account, deploy adopts it, looking its id up by name. Under
`--env` the environment gets its own database and id. Migrations still run
through wrangler, so a `wrangler login` session covers them on a redeploy.

A `D1` with `@jurisdiction("eu")` is planned as
`d1 create shop-cart-orders (D1_ORDERS) in jurisdiction eu` and created with
that jurisdiction; the ledger records the jurisdiction beside the id. It is fixed at creation, so a
source that later adds or changes it for a database already in the ledger is refused with an
explanation, never recreated. A database already on the account but not in the ledger would be adopted,
and Bynk cannot read back the jurisdiction it was made with, so with `@jurisdiction` the plan notes
that it cannot be confirmed and the deploy refuses to adopt it; without the annotation it is adopted as
before.

Removing or renaming the capability leaves an orphan, reported as
`orphan d1 shop-cart D1_ORDERS (shop-cart-orders; not deleted)`. `--prune`
never deletes a database: it holds data. Delete it yourself, then remove its
entry from `bynk.deploy.lock`. `bynk dev -- --remote` binds the recorded
database and refuses one no deploy has created; plain `bynk dev` uses a local
database of wrangler's.

A database's schema comes from its
[migrations](/reference/bynk-capabilities/#schema-migrations),
`migrations/<database>/NNNN_<name>.sql` in the project. The plan lists the
files of each database that has any. It runs offline, so it can't say which
of them the database has already applied:

```
d1 reuse shop-cart-orders (D1_ORDERS)
d1 migrate shop-cart-orders (2 files; pending ones applied before the push)
deploy shop-cart
```

Deploy runs `wrangler d1 migrations apply D1_ORDERS --remote`, with `--env`
under one, after the database is bound and before the push, so new code never
meets an old schema. Wrangler applies each file the database hasn't recorded,
each in its own transaction, and records it in the database's
`d1_migrations` table. The ledger records nothing about migrations. If a
migration fails, wrangler rolls that file back, the earlier ones stay
applied, and deploy stops with wrangler's message before anything is pushed,
so the previous code keeps serving. Deploy's own confirmation covers the
apply, so wrangler doesn't ask again.

#### The idempotency database

A Worker that calls [`Idempotency`](/reference/bynk-capabilities/#the-idempotency-capability)
(`claim`, `dedup` or `remember`) gets a database with no declaration: `<worker>-idempotency`,
bound as `D1_IDEMPOTENCY`, which holds its claims and remembered values. It is provisioned, adopted and recorded like
any other, and the plan lists it:

```
d1 create shop-hooks-idempotency (D1_IDEMPOTENCY)
d1 migrate shop-hooks-idempotency (2 files; pending ones applied before the push)
deploy shop-hooks
```

The compiler owns its schema (a table of claimed keys and when each lapses, and one of
remembered keys, their JSON values and when each lapses): you write no SQL and add no
`migrations/` folder. A Worker that never calls `Idempotency` gets no database. A Worker that
used `dedup` and `remember` before this database existed gets one on its next deploy, and
starts with an empty cache: what its instances held in memory is not carried over.

### Postgres databases: Hyperdrive

Each [`Postgres` instance](/reference/bynk-capabilities/#postgres-databases-postgres)
(`capability Main = Postgres`) binds a Hyperdrive config, and `bynk deploy` makes
it. Tell it where the database's connection string is, in `bynk.toml`, by the
**name of an environment variable**:

```toml
[deploy.hyperdrive.Main]
connection_env = "MAIN_DATABASE_URL"
```

```sh
export MAIN_DATABASE_URL="postgres://user:password@db.example.com:5432/shop"
export CLOUDFLARE_API_TOKEN=…   # needs "Hyperdrive: Edit", and CLOUDFLARE_ACCOUNT_ID
bynk deploy
```

The key is the capability's name (`Main`). The string is a secret, so `bynk.toml`
never holds it, and a connection string written there is refused. Deploy reads the
variable, makes the config through Cloudflare's API (the account's
`hyperdrive/configs`, which takes the string as its parts, so
`postgres://user:password@host:port/database` must be a Postgres URL; a query
string such as `?sslmode=require` is ignored), records its id in the ledger and
writes the id into the generated `[[hyperdrive]]` entry, which a named environment
(`--env staging`) copies. The config is named `<worker>-<capability>`, with the
environment suffix under `--env` (`shop-orders-main-staging`), and each
environment makes its own:

```
hyperdrive create shop-orders-main (HYPERDRIVE_MAIN; from `MAIN_DATABASE_URL`)
deploy shop-orders
```

**Every deploy syncs the config.** When `connection_env` is set, deploy updates
the config from the variable each time, so rotating the password or moving the
database needs nothing but the new value in the variable. The update is
idempotent and keeps the config's id. The ledger records only the id and the name:
the ledger is committed, so nothing derived from the string, not even a digest,
is kept there. The plan says where the config is synced from, and never shows the
value:

```
hyperdrive sync shop-orders-main (HYPERDRIVE_MAIN; from `MAIN_DATABASE_URL`)
deploy shop-orders
```

**A missing variable fails the deploy**, `--dry-run` included, before the plan,
naming both:

```
bynk: error: the environment variable `MAIN_DATABASE_URL` is not set, and the `Postgres` capability behind `HYPERDRIVE_MAIN` of `shop-orders` reads its connection string from it (set it, or give environment `default` a `config_id` in `[deploy.hyperdrive]` to adopt a config that exists)
```

**Adopting a config that exists.** A team whose Hyperdrive config already exists
does not need its connection string at deploy. Name the config's id per environment
and nothing else is read:

```toml
[deploy.hyperdrive.Main]
connection_env = "MAIN_DATABASE_URL"          # used by environments with no config_id
config_id = { production = "0123456789abcdef0123456789abcdef" }
```

```
hyperdrive adopt 0123456789abcdef0123456789abcdef (HYPERDRIVE_MAIN)
```

Deploy checks the config is on the account, records it as adopted and binds it. It
never updates or deletes an adopted config. Use this too when you deploy from CI:
a config id minted in a CI run that cannot commit `bynk.deploy.lock` would be lost,
so CI refuses to make one (it names the binding and the two ways out).

Renaming the capability makes a new config and orphans the old one:

```
orphan hyperdrive shop-orders HYPERDRIVE_MAIN (shop-orders-main; deleted by --prune)
hyperdrive create shop-orders-primary (HYPERDRIVE_PRIMARY; from `MAIN_DATABASE_URL`)
```

A Hyperdrive config holds no data, so `--prune` deletes an orphan the deploy made
(an adopted one is only ever listed). `bynk dev -- --remote` binds the recorded
config and refuses one no deploy has made; plain `bynk dev` is
[configured separately](/book/guides/projects-build-and-deployment/run-locally/#a-local-postgres-database).

The connection string goes to Cloudflare over TLS and nowhere else. It is not in
the ledger, the plan or its JSON, `wrangler.toml`, `out/`, a log or an error
message: what Cloudflare answers is scrubbed of it before it is shown.

#### MySQL databases

A [`MySql` instance](/reference/bynk-capabilities/#mysql-databases-mysql)
(`capability Legacy = MySql`) deploys exactly as above, with a `mysql://` URL
(`mysql://user:password@db.example.com:3306/shop`, the port defaulting to 3306)
under `[deploy.hyperdrive.Legacy]`. The build writes `bynk-hyperdrive.json` beside
the Worker's `wrangler.toml`, which is how deploy knows the config is MySQL's and
what `@tls` the instance asked for. A connection string for the other database
(`postgres://` for a `MySql`) is refused, naming the scheme it wants.

`@tls("required")`, the default, is sent as the config's `sslmode` (`REQUIRED`).
`@tls("verify-ca")` and `@tls("verify-identity")` need a CA certificate your
account holds, which deploy does not upload, so they cannot be made from a
connection string: deploy stops, and names the commands that upload the CA and make
the config by hand, which you then adopt with `config_id`.

### Account secrets: Secrets Store

A `StoredSecret` instance
(`capability StripeKey = StoredSecret @store("payments") @secret("stripe-live")`)
reads a secret of a Cloudflare Secrets Store. The store and the secret belong
to the account, so deploy **links** them and never creates either. Before
anything is pushed, `bynk deploy` asks the account for the store named in
`@store`, checks that the secret named in `@secret` is in it, and records the
store's id in `bynk.deploy.lock`; a missing store or secret fails the deploy,
naming both, with the command that creates the secret:

```
bynk: error: `StripeKey` of `shop-billing` reads secret `stripe-live` of Secrets Store `payments`, which does not exist: create it with `wrangler secrets-store secret create <store-id> --name stripe-live --scopes workers --remote`
```

The plan shows the binding as linked, with no action:

```
stored secret SECRET_STRIPE_KEY stripe-live in store payments (linked; not created)
```

`--dry-run` stays offline and does not ask. The lookup uses Cloudflare's API,
so it needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token with
the "Secrets Store: Read" permission; a refusal says so. The store's name is used
as declared, without an environment suffix, and `--prune` never touches one.
The secret's value never reaches `bynk`, the plan, the ledger or generated
config: only its name and the store's id do.

**Per-Worker secrets or stored secrets?** [`bynk.Secrets`](/reference/bynk-capabilities/#the-portable-surface--bynk)
reads a secret set on one Worker, the portable kind that `bynk deploy` sets from
your environment (see [Secrets](#secrets)). A stored secret is account-wide:
shared across Workers, rotated once in the store, and Cloudflare-only. Use
`bynk.Secrets` unless several Workers must share one value or you rotate it
centrally.

### AI Search instances

An `AiSearch` instance
(`capability Kb = AiSearch @instance("support-docs")`) queries an AI Search
instance that someone configured: its data source, models and indexing are theirs,
so deploy **links** it and never creates it. Before anything is pushed,
`bynk deploy` asks the account for the instance named in `@instance` (in the
default namespace) and records the link in `bynk.deploy.lock`; a missing instance
fails the deploy, naming it:

```
bynk: error: `AI_SEARCH_KB` of `shop-ask` queries AI Search instance `support-docs`, which does not exist on this account. `bynk deploy` links to an instance and never creates one: create `support-docs` in the Cloudflare dashboard, with `wrangler` or with the REST API, or name the instance the account has
```

An instance the lookup shows as paused or disabled is a warning, not a failure.
For a paused instance the warning names its `status`. One whose status is
`paused_user` has its indexing stopped, and a search does not resume it (a
search against it still answered when checked), so resume it in the dashboard.
Any other status is named and nothing is claimed about it. The plan shows the
binding as a link to be made, with no action:

```
will link ai-search support-docs (AI_SEARCH_KB; not created; not checked in a dry run)
```

`--dry-run` stays offline and does not ask (plans are built offline), so the plan says "will
link" and has not verified that the instance exists or whether it is paused. The lookup uses Cloudflare's API, so
it needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token with the
"AI Search: Edit" and "AI Search: Run" permissions (Cloudflare's reference names
no read-only one); a refusal says so. The instance's name is used as declared in
every environment, without an environment suffix, so a staging deploy reads the
same instance as production, and `--prune` never touches one.

### mTLS certificates

An `MtlsCertificate` instance
(`capability Backend = MtlsCertificate @certificate("acme-client")`) presents a client
certificate to an origin that requires mutual TLS. The certificate is uploaded to the
account by whoever owns it, with its private key, so deploy **links** it and never
uploads it: the key never passes through Bynk. Before anything is pushed,
`bynk deploy` lists the account's mTLS certificates, matches the name in
`@certificate`, writes the certificate's id into the Worker's configuration and
records the link in `bynk.deploy.lock` (a name and an id, never key material). A
certificate that is not there fails the deploy, naming it and where to upload one:

```
bynk: error: `MTLS_BACKEND` of `shop-backend` presents mTLS certificate `acme-client`, which does not exist on this account. `bynk deploy` links to a certificate and never uploads one, so its private key never passes through Bynk: upload it with `wrangler mtls-certificate upload --cert … --key … --name acme-client`, the dashboard or the API, or name the certificate the account has
```

Every problem is reported together. A name that two client certificates carry fails the
deploy naming both ids. The account's list also holds CA certificates, which have no private
key for a Worker to present, so a name matches client certificates only, and a name carried
only by a CA is its own message. A certificate that has expired, or expires within 30 days, is
a warning and not a failure, since the Worker deploys fine and fails at the handshake once the
certificate has expired. The plan shows the binding as a link to be made, with no action:

```
will link mtls-certificate acme-client (MTLS_BACKEND; not created; not checked in a dry run)
```

`--dry-run` stays offline and does not ask, so the plan says "will link" and has not verified
that the certificate exists. The lookup uses Cloudflare's API, so it needs
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token with the "SSL and Certificates:
Read" permission; a refusal says so. The certificate's name is used as declared in every
environment, so a staging deploy presents the same certificate as production, and `--prune`
never touches a link.

### Sender domains: Email Sending

An `Email` instance with `@allowedSenders`
(`capability Mail = Email @allowedSenders(["orders@shop.example"])`) may send
only as those addresses, and Cloudflare sends only from a domain onboarded to
Email Sending. Onboarding is DNS and a dashboard step, so deploy **checks** it
and never configures it. Before anything is pushed, `bynk deploy` finds each
distinct sender domain's zone on the account and checks Email Sending is enabled
on the domain (or on a wildcard covering it); every domain that is not fails the
deploy, together, naming the domain:

```
bynk: error: `EMAIL_MAIL` of `shop-orders` may send as `orders@shop.example`: `shop.example` does not have Email Sending enabled on this account; onboard it under Email Service > Email Sending in the dashboard (`bynk deploy` checks a sender domain and never configures one)
```

`--dry-run` stays offline and does not ask. The lookup calls Cloudflare's API, so
it needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token able to
read the zone and its Email Sending settings; a refusal says so. Cloudflare's API
reports whether Email Sending is *enabled* on a domain, not whether its DNS
records have propagated, so a domain still propagating can pass the check and be
refused at run time as `SenderNotVerified`, which a handler can answer. An
instance without `@allowedSenders` asks nothing.

### Receiving mail: Email Routing

A context with a [`from email`](/book/guides/entry-points/receive-email/) service
gets its addresses in the Worker's `wrangler.toml`, as wrangler's top-level
`addresses`, lower-cased and sorted:

```toml
addresses = ["*@shop.example", "support@shop.example"]
```

`wrangler deploy` (4.113.0 or later; Bynk requires 4.162.0) reconciles the
account's Email Routing rules to that list, so an address a service claims has a
rule that delivers to the Worker, and one that is no longer listed loses its rule.
The list applies to every environment, so it is top-level and never copied into
an `[env.*]` table. A Worker with no email service has no `addresses` key, and
wrangler manages no routing rule for it. Two services in the project claiming one
address, even in different contexts, is a compile error
(`bynk.email.duplicate_address`), because Email Routing keeps one rule per address.

The plan lists each address as an advisory line (`email address
support@shop.example (Email Routing rule; advisory — wrangler reconciles it)`),
and `--format json` carries them as the context's `email_addresses`: wrangler,
not Bynk, owns the rules.

Wrangler deletes the rule of an address a Worker no longer lists, and mail to it
then bounces, so a removal is gated. Each push records the addresses it carried
in `bynk.deploy.lock`; the next plan shows an address that has gone as
`email address help@shop.example removed (…; needs --prune)` (and as
`removed_email_addresses` in JSON), and the deploy is **refused before anything is
pushed** unless `--prune` is given, with its usual confirmation (`--yes` answers
it; `--yes` alone does not). A first deploy has nothing recorded and asks
nothing, and neither does an added address. Dropping every `from email` service
removes every recorded address the same way.

Email Routing must be turned on for the domain; deploy does not check that.

#### Environments

Wrangler applies `addresses` at the top level only. `bynk deploy --env staging` would
therefore hand it production's list, which names rules production already holds:
interactively Wrangler asks before taking such a rule over, and non-interactively it
refuses after the Worker is already live. So a named environment claims **no address**
unless `bynk.toml` gives it its own:

```toml
[deploy.email."support@shop.example"]
address = { staging = "support@staging.shop.example" }
```

`bynk deploy --env staging` then writes `addresses = ["support@staging.shop.example"]`
and the staging Worker accepts mail to that address, delivering it to the same service.
An environment with no entry has its `addresses` left out, which Wrangler documents as
changing no Email Routing rule (an empty list would delete the Worker's rules); the plan
says `email: none (no mapping for `staging` in [deploy.email]; …)` rather than listing
production's addresses, and nothing is pruned. If the environment had a mapped
address and has lost it, that address's rule is still live (an omitted `addresses`
changes no rule) and still points at the Worker, which no longer accepts mail to it:
the plan names it (`email address … no longer accepted`) so you can remove the rule
in the dashboard, and `bynk.deploy.lock` keeps the record until you do. `default` is
unchanged, and cannot be mapped.

A key that names no `from email` address, an address Email Routing cannot match, or an
address two environments (or the source) would both claim, fails the deploy before
anything is pushed. A mapped address on another domain needs Email Routing turned on
there too. This follows Wrangler's documentation; it has not yet been observed against a live
account.

#### Forward destinations

A `Forward(to)` destination must be a **verified destination address** in the
account, or Cloudflare refuses the forward: the handler is answered
`Reject("forward refused")`, the sender's mail bounces, and the cause shows only in
the Worker's logs. So deploy resolves each *literal* destination, a string written
in the handler (`Forward("finance@shop.example")`), against the account's Email
Routing destination addresses and **warns** when one is missing or not yet
verified. It is a warning, not a failure: verifying is a human step, and a failing
deploy would block unrelated changes until someone had clicked a link.

```text
bynk: warning: `billing` (context `shop.support`) forwards to `finance@shop.example`, which is not verified yet. Cloudflare refuses a forward to an address that is not verified, so the sender's mail bounces ("forward refused"). The owner of `finance@shop.example` verifies it by clicking the link Cloudflare emailed to that address; its status is under Email Routing → Destination addresses.
```

To verify an address, open **Email Routing → Destination addresses** in the
dashboard and add it if it is not listed; Cloudflare emails a link to that address,
and its owner clicks the link. Deploy finds the literals from the checked program,
so a comment or an unrelated string that spells an address counts for nothing. A `Forward` in a helper `fn` of the context is attributed to the context's email handlers. A
destination computed at run time (`Forward(lookup(mail))`) cannot be known at
deploy, so the plan says so once per handler that does it and leaves the check to
you. Addresses are matched with the domain case-insensitive and the local part
exactly as Cloudflare stored it; a destination that differs only in the local part's
letter case is reported as missing, naming the stored spelling.

The lookup calls Cloudflare's API (`GET /accounts/{account_id}/email/routing/addresses`,
every page), so it needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the
token with the account-level **Email Routing Addresses: Read** permission (Write
also works). It is needed only for a project with an inbound email Worker that
forwards to a literal address. Without the permission, or without the credentials,
deploy prints one warning saying the check was skipped and carries on. `--dry-run`
shows the same warnings.

#### Dependencies

The Worker needs `postal-mime` installed beside it: the build's `package.json`
lists it, exactly pinned. `bynk deploy` (and `bynk dev`) install any listed
package that is missing into `.bynk/deploy`, before wrangler runs, with the
package manager you already use (pnpm, bun, Yarn classic or npm); a warm re-run
installs nothing and needs no network. `--no-install` (or `BYNK_NO_INSTALL=1`)
stops instead, naming the command to run, for CI that provisions `node_modules`
itself. `--dry-run` never installs: it reports what it would install, and with
which tool. See [Installing npm packages](/reference/tooling/bynk-cli/#installing-npm-packages).

### Workers outside the project

A [`Service` instance](/book/guides/effects-and-capabilities/call-a-foreign-worker/)
(`capability Billing = Service @worker("legacy-billing")`) binds a Worker that
is not Bynk's. Deploy never creates or changes it, so the plan shows the binding
with no action:

```
service SERVICE_BILLING legacy-billing (foreign Worker; not provisioned)
deploy shop-checkout
```

After authenticating, and before asking to confirm, `bynk deploy` asks the
account whether each such Worker exists (`wrangler deployments list --name`)
and warns, never refuses, when one does not. Cloudflare rejects an upload whose
Service Binding names a missing Worker, so deploy that Worker first.
`--dry-run` stays offline and does not ask. The Worker is not ordered against
the project's own, and under `--env` its name is used as declared, without an
environment suffix.

## Multi-context projects

A project with several contexts ships every one of them, in the order their
Service Bindings require. The plan shows that order before anything is touched:

```
kv create commerce-payment
deploy commerce-payment
deploy commerce-orders
order commerce-payment → commerce-orders
```

`commerce-payment` goes first because `commerce-orders` binds to it.

> **Understand — why the order is not just tidiness.** Cloudflare resolves a
> Service Binding when the Worker is **uploaded**, not when a request arrives.
> Deploying `commerce-orders` before `commerce-payment` exists doesn't merely
> leave a window where calls fail — the *upload itself is rejected*. So the
> order is a correctness requirement, and `bynk deploy` derives it from your
> `consumes` declarations rather than asking you to remember it.
>
> You never have to untangle a cycle to make this work: `consumes` cycles are
> already a compile error (`bynk.context.consumes_cycle`), so a project that
> compiles always has an order.

### Deploying one context

`--context` re-pushes a single context, which is what you want when iterating on
one service in a topology that is already live:

```sh
bynk deploy --context commerce.orders
```

It does **not** deploy that context's dependencies. If it binds to a context that
has never been deployed, `bynk deploy` says so and stops, rather than sending an
upload Cloudflare would reject:

```
bynk: error: `commerce-orders` binds to `commerce-payment`, which has never been
deployed — a Service Binding to a Worker that does not exist fails at upload.
  Deploy the whole project once (`bynk deploy`) to bring the topology up.
```

Bring a fresh topology up with a whole-project `bynk deploy` first; use
`--context` for iteration after that.

`--context` also refuses a push that would leave two live Workers disagreeing
about a contract (`bynk.deploy.contract_skew`). It refuses a context compiled
against a contract its live dependencies no longer provide. It also refuses a
context whose new build no longer provides what a live caller was compiled
against, naming each caller, the service and both hashes. Either way, deploy
the whole project so both sides move together. See
[Contract skew](/book/guides/projects-build-and-deployment/contract-skew/#better-deploy-refuses-first).

### When a deploy fails part-way

A multi-context deploy is **resumable, not transactional**. If the third context
fails after two succeeded, the two that landed stay deployed and recorded — there
is no automatic rollback — and the run stops rather than pushing on into a topology that
isn't what the plan described. Fix the problem and re-run `bynk deploy`: it
re-pushes in the same order, reusing the KV namespaces it already created. To go
back instead, see [Roll back a deployment](/book/guides/projects-build-and-deployment/roll-back-a-deployment/).

A half-deployed project is a real state, not a corrupt one, and the next plan
describes it honestly — contexts already live read `redeploy` rather than
`deploy`.

### While a Worker is split

A Worker that is being [rolled out gradually](/book/guides/projects-build-and-deployment/gradual-deployments/) has two versions serving at once, and a plain
`bynk deploy` would replace both with 100% of the new build. It is refused for that Worker with
`bynk.split.open`, which names the three ways out: `--promote` the candidate, `bynk revert` it, or
`--percentage` again for the same build. `--dry-run` shows the same text as a warning rather than a refusal.
The project's other Workers deploy as usual.

### Moving a context that hosts agents

An agent's state belongs to the Worker script that runs it. When `bynk.toml` puts a context
that hosts agents on a different script, by moving it into or out of a
[`[deploy.workers.<key>]`](/reference/tooling/manifest/#worker-groups) group or between
groups, `bynk deploy` refuses until you say what happens to that state
(`bynk.deploy.agent_move_refused`). There are two answers:

- `--move-agent <context>` moves the context **with** its state. The new script takes over the
  agents' Durable Object namespaces, ids and data included.
- `--accept-fresh-agent <context>` starts the context with fresh state on the new script and
  leaves the old data in the old one. Use it only when you mean to.

Change `bynk.toml` first, then read the plan before anything is pushed:

```sh
bynk deploy --move-agent shop.orders --dry-run
```

```
bynk: warning: moving context `shop.orders` keeps its agents' state, but from the commit on shop-orders until core goes live again, calls to the moving contexts fail: a window of roughly 2–8 seconds, including the time the new version takes to reach every location (measured).
orphan worker shop-orders (contexts shop.orders)
durable object Counter (sqlite; advisory — Cloudflare reconciles it)
deploy core
move set 1: `shop.orders` (Counter) from `shop-orders` to `core`
  1 receive: core (forwarding the moving contexts)
  2 commit: shop-orders
  3 go live: core
```

The plan groups the contexts that move together into a **move set**: every context that leaves
or joins the same scripts in this run. Check that the set holds what you expect, then run it
without `--dry-run`. `--move-agent` is never a blanket: name each context, and a name that
matches no move is refused (`bynk.deploy.move_agent_unused`). With `--format json` the plan
carries each set in a `moves` array (`moves`, `receive`, `rebind`, `commit`, `go_live`) and the
window as a `bynk.deploy.agent_move_window` entry of `warnings`.

**The phases.** A move set is pushed in three phases, each as one or more
`wrangler deploy` pushes:

1. **Receive.** Each receiving script is pushed expecting the classes. It does not run the
   moving contexts yet: it forwards their calls to the old script, which still serves them
   with their data. Then the callers of the moving contexts are rebound to the receiver.
2. **Commit.** Each source is pushed giving the classes up. Cloudflare reassigns their
   namespaces to the receiver, with the same ids and the data in them. `bynk deploy` then
   reads the account's namespace listing and goes on only once it shows each class on its
   receiver with the id it had before the move.
3. **Go live.** Each receiver is pushed with the moving contexts as members, serving their
   agents from the moved data.

The record of the move is kept in `bynk.deploy.lock` while it is under way (the file is
`version = 2` until the move finishes), so a run that stops part-way can finish it.

#### The error window

From the commit push until the receiver goes live (and the new version has reached every
location), calls to the moving contexts fail. The callers of a context whose old script the move
dissolves do not fail before that: during the receive
phase and the rebind they still reach the moving contexts, because the callers' call keys change at
the rebind and the old script has already been given the new key beside the one it holds (it is set
before the move opens, so the old script verifies a call signed with either, whether the caller
reaches it directly or through the receiver's forward). The old key is not retired: a move that is
cancelled leaves the callers on it. An old script that keeps running (a group that loses one member)
is left as it is, so its callers fail from the rebind on as well: expect the longer window there.
The window is roughly 2–8 seconds (three recent moves on a live
account ran 1.9 to 8.0 seconds, mean 5.1; most of the spread is the time the new version takes to
reach every location, so a slow account can run longer: do not treat 8 as a limit). It is the
same whatever the size of the set, because every push of a phase runs at once. It spans the
rest of the commit's `wrangler deploy` after its version goes live, the check on the account
that the commit landed, the go-live `wrangler deploy` (its build and upload as well as its
activation), and the time a new version takes to reach every location. A run that has just
checked the move's Workers, pushed the commit and confirmed it goes live without reading the
namespace listing and the Workers again, which trades a little safety for a shorter window: a
receiver someone else deploys during the commit push is not noticed at go-live. Any run that did not
push the commit itself (a resume) reads them first, as the gate before anything goes live. A call in the window gets the answer of the code
it reaches, an error from the forwarding or a missing binding, not Cloudflare's `1101`. In the
window, too, a cron of a moving context can miss a tick, its queue messages wait (they are
delivered once the receiver consumes them, not lost), and mail to its addresses is refused.

- **Retry.** Make the clients of a moving context retry with backoff on `5xx` responses and
  connection errors, and make the calls they retry idempotent.
- **Read the plan first.** Run `--dry-run` and read the move set before you move.
- **One window per set.** Two move sets in one deploy are two windows, one after the other.
  Keep sets small, and do not batch unrelated moves into one run to save a deploy.
- **Pick a quiet time.** Bynk does not drain or queue calls during the window.

#### What to do when a move stops

A move that stops part-way is safe to finish: run `bynk deploy` again. It resumes from the step
the record reached, without `--move-agent`, and **repeats** any push not recorded as landed,
never skips one. While a move is under way, never push or roll back one of its Workers by hand
(`wrangler deploy`, `wrangler rollback`). The one exception is the recovery from
`bynk.deploy.move_interleaved` below, a rollback to the exact deployment the error names as
recorded. Keep `bynk.toml` asking for the move until it finishes (a cancel does not need it to). The record lives in `bynk.deploy.lock`, so commit it, and pull it
before you run from another checkout.

| What the run printed | Where the move is | What to do |
|---|---|---|
| *bynk: the move … stopped at step …; run `bynk deploy` to resume it*, with exit status `130` after a Ctrl-C, or another non-zero status | Recorded at that step | Run `bynk deploy`. The line offers `--cancel-move` only while no commit can have landed. |
| `bynk.deploy.move_commit_unconfirmed` | The commit is pushed, but the namespace listing does not show it on the receiver yet | Run `bynk deploy` again: it pushes the commit again and goes live once the listing shows it. The receiver is never pushed live before that. |
| `bynk.deploy.move_transfer_lost` | The receiver no longer expects the class, so the commit was refused; the data is still on the source | Run `bynk deploy` again: it pushes the receiver's receive phase for the lost classes, then their commit. |
| `bynk.deploy.move_interleaved` | Something else deployed a Worker of the move since it recorded it | Make the deployment the error names as recorded live on that Worker again, with `wrangler rollback` to that deployment, then run `bynk deploy`. This rollback is safe: the record moves forward as each push of the move lands, so it never names a source's version from before its commit. Or deploy from the checkout whose `bynk.deploy.lock` holds the move. Before any commit can have landed you can cancel instead. |
| `bynk.deploy.move_open` | A move is under way and this run cannot finish it (the manifest changed, or a new move shares a script with it) | Put `bynk.toml` back as it was for the move, and run `bynk deploy` to finish it first. |
| A failed push (`bynk: error: …`) | The pushes recorded as landed stay landed | Fix the cause, then run `bynk deploy`. |

**Cancelling.** Until a commit can have landed, `bynk deploy --cancel-move <context>` cancels
the move set that moves the context: each receiver is pushed forwarding as before, with nothing
expected, and the record is closed. Once a commit can have landed, the only way out is forward:
finish the move. A cancel does not need `bynk.toml` to still ask for the move: if it no longer
puts the context on the receiver (you reverted it while the move was open), the cancel is built
from the record in `bynk.deploy.lock`, as if the manifest still did, and says so; `bynk.toml`
itself is not changed. It is refused when the context's agents have changed since the move was
recorded, since a cancel variant must match the move it cancels: put the manifest back, or
restore the agents. With no move under way
for the context, `--cancel-move` is refused as `bynk.deploy.cancel_move_unused` whatever
`bynk.toml` says: put the context's placement back as the live layout has it. Each receiver's
cancel push is a new version of it. A cancel pushes the receivers alone, so it leaves every edge
key as it is: a caller that was not yet rebound to a receiver keeps calling the source, and no key
is rotated or set for the receiver on its account. If you make the move later, that deploy keys the
edge then.

**Call keys after a move.** A move changes which Worker serves a context, so it changes the
Worker at one end of every edge into or out of the moved context. Those edges are re-keyed by
the move itself (the callers are rebound with the receiver's new key), and again by a move back:
`bynk.deploy.lock` records the Worker each edge key was set against, so the run sees that a
Worker's old key is stale even though the Worker still holds a key of that name. After any move,
forward, back, resumed or cancelled, every edge into the moved contexts authenticates with no
`--force`. When a move's re-key lands on a callee still inside a rotation's 15-day window (two
round trips within 15 days), the previous key is dropped at once, as `--revoke-previous-edge-key`
does, because neither slot holds the caller's key. A project whose ledger was written before this
record, and whose edge already answers 401 after an earlier move back, needs one
`bynk deploy --force` to repair it; one that moved a context forward on an older bynk should run a
plain `bynk deploy` once on this version before moving it back, so the ledger records the pair. The lock keeps those
entries on purpose, even for a Worker a move has dissolved: bynk never deletes an edge secret, so
the dissolved Worker still holds its key, and the entry is what shows a later move that brings both
ends back that the keys no longer match. A stale entry costs at most one extra re-key.

**Undoing a move** is a move back, `--move-agent` the other way, which takes the data with it.
A finished move's source stays live on its commit version until its next push, and
`bynk.deploy.lock` remembers the last 32 moves each environment finished or cancelled, so a
later move over that Worker goes ahead. A Worker live on a receive or commit version of a move
the ledger neither has under way nor remembers is refused as `bynk.deploy.move_interleaved`,
by `--dry-run` too: finish that move in the checkout whose `bynk.deploy.lock` holds it, or, if
it closed long ago, push the Worker once without the new move, then move again.
Never undo one with a rollback: see
[Roll back a deployment](/book/guides/projects-build-and-deployment/roll-back-a-deployment/).

**What is refused.** A named move is refused, with its `reason`, when Bynk cannot move it safely
(`bynk explain bynk.deploy.agent_move_refused`). The reasons are:

- from the plan: `chained`, `partial_selection`, `order`, `routes`, `tombstones`,
  `renamed_in_place`, `named_environment_stub` and `both`;
- once the account is read: `receiver_has_class`, `no_namespace`, `repeated_class` and
  `secrets_file`.

`bynk revert` refuses across a move, and a Worker that sets a secret during a move is refused
until the move is done (`bynk.deploy.move_open`).

## Environments

By default `bynk deploy` ships to a single, unqualified environment. Pass
`--env` to ship the same project to more than one — `staging` and `production`
provision, record, and reconcile entirely independently, even on the same
Cloudflare account:

```sh
bynk deploy --env staging
bynk deploy --env production
```

Omit `--env` and nothing changes from before — it is the same as
`--env default`.

> **Understand — why `bynk deploy` writes more than `--env` to Wrangler.**
> Cloudflare does not carry your bindings into a named environment
> automatically: KV namespaces, queues, and Service Bindings all have to be
> declared again under that environment, or Wrangler deploys with none of
> them. `bynk deploy` does this for you — it writes an environment-scoped
> section into the generated config, alongside the plain one, every time you
> deploy to something other than the default. You never write it yourself,
> and it never survives a rebuild you didn't ask `bynk deploy` to make.

Under a non-default environment, each Worker, Service Binding target and queue
name takes a `-<env>` suffix. So `staging` and `production` are separate
Workers on the same account, and never share a queue or bind to each other's
Workers. The plan names them as the deploy creates them, in text and in
`--format json` (`order`, each context's `worker` and `binds_to`, and its
queues):

```
queue create job-intake-staging
deploy commerce-orders-staging
order commerce-payment-staging → commerce-orders-staging
```

The plan and the deploy take these names from the same place: the
environment's section of the generated config states the Worker's `name`
(`commerce-orders-staging`) rather than leaving it to Wrangler's default, which
is the same name. Every message the deploy prints names Workers the same way,
and a command it suggests repeats your `--env`: under `--env staging`, the
`--context` refusal reads "`commerce-orders-staging` binds to
`commerce-payment-staging`, which has never been deployed" and suggests
`bynk deploy --env staging`.

In `--format json`, `orphans.workers` and `orphans.queues` hold these
account names too. With the [orphans](#orphans) example's removed `payment`
context and its `old-jobs` queue, under `--env staging` they are
`payment-staging` and `old-jobs-staging`. `orphans.kv` does not:
each entry's `worker` is the Worker's ledger key, its bare name, alongside the
`binding` (absent for the bare `Kv`), because that pair is what the ledger
records the namespace under.

KV's identity is the namespace id Cloudflare hands back, already kept apart per
environment in `bynk.deploy.lock`. A namespace's title takes the suffix too,
because Cloudflare refuses a second namespace with a title the account already
holds. So the bare `Kv`'s namespace is `shop-cart-staging` and a derived
instance's is `shop-cart-sessions-staging`. The default environment's titles
are unchanged (`shop-cart`, `shop-cart-sessions`). The title only matters when
the namespace is created: one whose id the lock file already records for the
environment is reused, whatever it was titled when it was made, and the plan
shows the title Bynk would give it.

Suffixes can still make two titles coincide: Worker `shop`'s bare namespace
under `--env staging` and its `capability Staging` in the default environment
are both `shop-staging`. `bynk deploy` refuses that before the plan,
`--dry-run` included, naming both namespaces and both environments. It
compares the namespaces this deploy would create against every environment
`bynk.deploy.lock` knows, both the namespaces recorded there and the ones that
environment's next deploy would create.

A namespace can also be created again during the deploy itself: one whose
recorded id has gone from the account, deleted outside Bynk, is re-created
under its current title. The plan can't see that, because it runs before
the deploy fetches the account's live ids. So `bynk deploy` makes the same
comparison at that point and stops with the same message before running
`wrangler kv namespace create`.

At that deploy-time check, and only there, another environment's recorded
namespace whose id has gone from the account no longer holds its title,
unless your source still declares it in that environment. The plan-time
check runs before the live ids are fetched, so it counts every namespace
the lock file records. If the plan refuses a title held by an orphan you
already deleted outside Bynk, clear that stale entry. Either run
`bynk deploy --prune` in the orphan's own environment (for example
`bynk deploy --env staging --prune`), which counts a namespace that is
already gone as deleted and drops it from `bynk.deploy.lock` after that
environment's deploy pushes cleanly. Or remove the entry from
`bynk.deploy.lock` by hand.

`--env` is the driver's own flag; putting `--env` or `--environment` after
`--` as well is rejected rather than silently resolved one way or the other:

```sh
bynk deploy --env staging -- --env production
# bynk: `--env staging` conflicts with `--env` after `--` — pass one or the other, not both
```

## Provisioning state

The first deploy writes `bynk.deploy.lock` beside `bynk.toml`. Commit it. It is
intentionally not written into the generated `wrangler.toml`, because each build
replaces that file. It holds no secrets. Every environment gets its own section
of the file, so `staging` and `production` never share a KV id, a deployed-state
flag, or a queue record. Per environment, it records three different things, and
it trusts them to three different degrees:

- **KV namespace ids** — the real state. Cloudflare generates the id, and this
  file is the only place it exists, so every developer and CI job deploys to the
  same namespaces. The bare `Kv`'s are kept by Worker, under `kv`; each derived
  instance's by Worker and binding, under `kv_instances`.
- **Which contexts have been deployed** — how `--context` knows whether the
  contexts you bind to are actually live. With each, the contract hashes it
  provides (`contracts`) and the ones it was compiled against (`expects`), so
  `--context` can refuse a push that would break a live caller or callee. Also the
  Cloudflare account it was pushed to (`account`), when `CLOUDFLARE_ACCOUNT_ID` was
  set, so [`bynk migrate sweep`](/reference/tooling/bynk-cli/#bynk-migrate-sweep)
  finds each environment on its own account. An account id is an identifier, not a
  secret.
- **Which queues have been created** — a note to itself, so the plan can say
  `create` or `reuse` without calling Cloudflare. Nothing depends on it being
  right: a queue is found by its name either way.

CI can deploy a project with a recorded namespace. It does not bootstrap a new
one: run the first deploy locally, commit `bynk.deploy.lock`, and then let CI
push subsequent builds. This avoids creating a namespace whose identity cannot
be committed back to the project.

That restriction is about ids, so it applies to KV alone, and to every KV
namespace: an unrecorded derived instance is refused in CI too. CI happily creates a
queue, because a queue's name comes from your source — the next run derives the
same name and finds the same queue, with or without the lock file.

After a first deploy, `bynk dev -- --remote` reads the same lock file to fill
every KV binding, the bare one and each instance's — pass the matching `--env` if you deployed to a named one
(`bynk dev --env staging -- --remote`). Normal local `bynk dev` remains
entirely local and needs no Cloudflare account.

## Orphans

Delete a context, or the last `on queue` handler that used it, and the ledger
still remembers what it provisioned — `bynk deploy` says so before doing
anything else:

```
orphan kv payment
orphan worker payment
orphan queue old-jobs
deploy commerce-orders
```

A removed context with a KV namespace shows up as **two** lines — the
namespace and the Worker are separate resources, tracked separately, and
reported separately. A derived instance is an orphan with its context, or on its
own when its context still deploys but no longer declares it. So is the bare
namespace, once a context stops using the bare `Kv` (`orphan kv api`). Renaming
`capability Carts = Kv` to `Baskets` is a new binding, so the plan creates
`KV_BASKETS` and reports the old one, naming its binding:

```
orphan kv shop-cart KV_CARTS
kv create shop-cart-baskets (KV_BASKETS)
redeploy shop-cart
```

The data is not moved. Copy it across before you prune the old namespace. This is a plain diff against your current source; it
never calls Cloudflare, so it works under `--dry-run` too.

Pass `--prune` to delete what's reported — KV namespaces, queues, Vectorize
indexes and the Hyperdrive configs a deploy made, never a Worker. It does not touch Worker versions or static assets: Cloudflare
owns those, and an asset lives as long as a version that serves it. Anything that
holds data (a D1 database, an R2 bucket) is only ever listed:

```sh
bynk deploy --prune
```

```
bynk: will delete KV namespace for `payment`
bynk: will delete KV namespace `shop-cart-carts` for `shop-cart`'s `KV_CARTS`
bynk: will delete queue `old-jobs`
Delete 3 resource(s)? [y/N]
```

That confirmation is separate from the one `--yes` already skips for
creation — a script that only meant to authorise provisioning must not also,
silently, authorise deletion. Pass `--yes` **and** `--prune` together to
prune non-interactively.

`--prune` is safe to re-run: deleting something already gone (a resource
someone else removed between your plan and your prune) is treated the same
as deleting it now — the ledger entry is stripped either way, so a
half-finished prune never gets stuck re-reporting the same orphan forever.

An orphaned Worker is reported but never deleted — `wrangler delete` also
removes routes, custom domains, and cron triggers, a larger blast radius than
a namespace or a queue. Clean one up by hand with `wrangler delete` if you're
sure it's unused.

A queue still consumed by a Worker can't be deleted: Cloudflare refuses with
`11005`. So before it asks, `--prune` reads each orphaned queue's consumers:

- A queue that only this project's own Workers consume (Workers the ledger records
  in this environment) is pruned. The confirmation names them, and they are
  detached first. A detached Worker stays deployed; it just stops consuming that
  queue:

  ```
  bynk: will delete queue `old-jobs` (detaching `shop-jobs`)
  ```
- A queue that any other consumer reads, whether a Worker outside the project or an
  HTTP pull consumer, is **not pruned**. Nothing is deleted for it, and it stays
  reported. Bynk names each foreign consumer with the command that detaches it:

  ```
  bynk: error: not pruned: the queue `old-jobs` is consumed by the Worker `billing` (not one of this project's Workers), so nothing was deleted for it: detach it by hand (`wrangler queues consumer remove old-jobs billing`) or keep the queue
  ```

  Detach it, or keep the queue. The other orphans in the run are still pruned, and
  the run then fails, so a script notices.

Tearing a project down by hand works the same way, in that order. Cloudflare
refuses to delete a Worker that still consumes a queue (`10064`) and refuses to
delete the queue while the Worker consumes it (`11005`). Remove the consumer first
(`wrangler queues consumer remove <queue> <worker>`, or
`DELETE /accounts/{account}/queues/{queue_id}/consumers/{consumer_id}`), then
delete the Worker and the queue.

Orphans are project-wide, not scoped to `--context`: `bynk deploy --context
orders --prune` can delete a queue orphaned by a *different*, unrelated
context — the report (and the confirmation naming exactly what will be
deleted) is what keeps this visible rather than surprising.

Separately: a KV namespace deleted outside Bynk (in the Cloudflare
dashboard, say) is noticed the next time you deploy and re-provisioned
automatically — the same self-healing a deleted queue already had.
