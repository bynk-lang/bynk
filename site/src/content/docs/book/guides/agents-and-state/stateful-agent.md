---
title: Build a stateful agent and keep its state zeroable
---
**Goal:** declare an agent that owns state, reads it, and updates it — with state
that initialises cleanly for a never-seen key.

Agents live inside a `context`.

## Declare the agent

Give it a `key` (its identity), one or more `store` fields, and handlers:

```bynk
context counters

type CounterId = opaque String

agent Counter {
	key id: CounterId

	store count: Cell[Int]

	on call current() -> Effect[Int] {
		count
	}

	on call increment() -> Effect[Int] {
		let _ <- count.update((c) => c + 1)
		count
	}
}
```

- Read a `store` field by its bare name (`count`).
- Write it unconditionally with `:=` (the new value does **not** depend on the old
  one).
- When the new value *does* depend on the old one, use `count.update(fn)` — a
  read-modify-write — rather than `:=`. A `:=` whose right-hand side names its own
  field is rejected (see [below](#modify-a-cell-in-place)).
- Every `store` write is committed atomically when the handler returns; there is
  no `commit` step, and a faulting handler persists nothing.
- Handlers return `Effect[T]`; returning a plain value in tail position is lifted
  automatically.

## Modify a cell in place

A `:=` write replaces a cell's value with an expression that stands on its own:

```bynk,fragment
count := 0          // reset
limit := limit      // rejected: the right-hand side reads the cell being written
```

When the new value is computed *from the old one*, reach for `update(fn)` instead.
It takes a pure combiner `(T) -> T` and applies it to the current value:

```bynk,fragment
let _ <- count.update((c) => c + 1)   // increment
let _ <- count.update((c) => c * 2)   // double
```

Why a separate operation rather than `count := count + 1`? Because the latter
hides a *read* of the prior value inside what looks like a plain write. Making it
`update` keeps that prior-value dependency visible (and the combiner retry-safe).
A self-referencing `:=` is therefore rejected with
[`bynk.cell.self_reference`](/reference/diagnostics/), steering you to
`update`.

`update` mutates the cell; it does not return the new value. To read-modify-write
**and** return — as `increment` above does — await the `update`, then read the
bare name back (the read sees the staged write):

```bynk,fragment
let _ <- count.update((c) => c + 1)
count                                  // the committed new value
```

## Keep state zeroable

Every `store` field needs a starting value for the never-seen key that Bynk
initialises automatically. Either the type has a zero (`Int`→`0`, `Bool`→`false`,
`String`→`""`, `Option[T]`→`None`), or you supply an explicit initialiser with
`=`. A field whose type excludes its zero (for example a refined
`type Limit = Int where Positive`, which excludes `0`) and which has no
initialiser is rejected with
[`bynk.agents.non_zeroable_state_field`](/reference/diagnostics/bynk.agents.non_zeroable_state_field/).

When you need "not set yet", use `Option`:

```bynk,fragment
store reading: Cell[Option[Int]]   // starts as None — "never set"
```

When the type has no zero but you have a sensible default, give an initialiser:

```bynk,fragment
store limit: Cell[Limit] = 1
```

A store type argument names a type, so declare the refinement as its own type
(`type Limit = Int where Positive`) rather than writing it inline.

## Beyond `Cell`: maps, sets, caches, and logs

`Cell` holds a single value; the other four storage kinds hold collections and
expose **effectful methods** (awaited with `<-`) instead of `:=`.

A **`Map`** keys values; a **`Set`** holds membership:

```bynk,fragment
store members: Set[UserId]
store profiles: Map[UserId, Profile]

on call join(u: UserId, p: Profile) -> Effect[()] {
  let _ <- members.add(u)         // idempotent
  let _ <- profiles.put(u, p)
  ()
}

on call lookup(u: UserId) -> Effect[Option[Profile]] {
  let found <- profiles.get(u)
  found
}
```

A **`Cache`** is a TTL-bounded map: `@ttl` is required, and any time-consulting op
needs `given Clock` (which makes expiry testable with a mocked clock):

```bynk,fragment
store sessions: Cache[SessionId, Session] @ttl(30.minutes)

on call touch(id: SessionId, s: Session) -> Effect[()] given Clock {
  let _ <- sessions.put(id, s)    // expires 30 minutes after it is written
  ()
}
```

A **`Log`** is an append-only, time-indexed sequence. `append` stamps the current
time (so it needs `given Clock`), but the window reads take explicit `Instant`s and
so need no clock — they return a lazy [`Query`](/reference/types/#query):

```bynk,fragment
store events: Log[Event] @retain(7.days)

on call add(e: Event) -> Effect[()] given Clock {
  let _ <- events.append(e)
  ()
}

on call recent_count(since: Instant) -> Effect[Int] {
  let n <- events.since(since).count()
  n
}
```

`since(t)` **includes** an entry stamped exactly at `t`, `before(t)` **excludes** one,
and `between(from, to)` includes both ends (see
[the `Log` windows](/reference/agents/#storage-kinds-and-their-operations)). To move the stamps in a test,
[`advance Clock by`](/book/guides/testing/write-tests/#move-the-clock-with-advance-clock-by).

A map query yields values by default, but `map.entries` exposes each entry as a
[`MapEntry[K, V]`](/reference/types/#map-key-accessors) record — read the key
with `.key` and the value with `.value`, so a stored value need not carry a
denormalised copy of its own key (`map.keys` and `map.values` give the keys and
values alone):

```bynk,fragment
store items: Map[String, Stored]

on call all() -> Effect[List[TodoItem]] {
  items.entries.map((e) => TodoItem { id: e.key, seq: e.value.seq, title: e.value.title, done: e.value.done }).collect()
}
```

To route an equality filter through a maintained index, annotate the map with
[`@indexed`](/reference/agents/#indexed-routing).

### Keep an agent's state small

Each entry of every `Map`, `Set`, `Cache` and `Log`, and each `@indexed` posting, is
stored under its own key, and a handler writes only the entries it changed, so what
a handler writes follows what it touches, and so does what it reads: a keyed read or
write reads one entry, an `@indexed` equality filter reads the entries it names, and
a `Log` window reads its range. A scan (`keys`, `values`, `entries`), a filter that is
not an `@indexed` equality, a join or a group-by still reads the whole collection, so
keep the collections an agent scans small and bounded:

- key agents finely: one per customer, order or channel, not one per system;
- bound a `Log` with `@retain(...)`; a `Cache`'s `@ttl(...)` hides expired entries
  but does not delete them, so keep its key space bounded or `remove` keys you are
  done with;
- keep a large or unbounded table in D1 rather than in a `Map`.

The [reference](/reference/agents/#size-and-cost-of-an-agents-state) has the
detail.

## Change stored state safely

A deployed agent's `store` fields hold data your users wrote, so a build records
each agent's stored shape in `bynk.schema.lock` (commit it with your source) and
refuses a change that deployed data cannot be read through.

- **Adding a field** is safe. Instances stored before it existed read it as its
  zero or initialiser.
- **Adding a variant** to a sum held in a `store` field is safe: no stored value
  names it. Your `match` expressions still need an arm for it. Once a record with the
  new variant exists, deploy forward rather than rolling back.
- **Removing, retyping, or changing the storage kind of a field** is refused with
  `bynk.agent.non_additive_state_change`. So is **renaming** one, unless you say
  it was a rename with `replaces` (below): the old values would be left behind
  under the old name while the new field reads as zero. When exactly one field
  disappeared and one with the same shape appeared, the diagnostic names the
  likely rename.
- **Changing a refinement** builds, with a warning
  (`bynk.agent.refinement_changed`). Widening one is safe. Narrowing one makes any
  stored value that no longer fits fault on load, so migrate that data first.
- **Removing or renaming an agent** without saying so is refused with
  `bynk.agent.class_removed`. Declare what happens to its data instead:
  - `agent Basket replaces Cart { … }` renames the class. Its stored data moves to
    `Basket` when you deploy, and its schema history (and any `migrate` steps) moves
    with it.
  - `removed agent Wishlist`, at the top level of the context, deletes the class
    and **all of its stored data** when you deploy. The deploy asks you to confirm
    each deletion by name (`bynk deploy --confirm-delete shop.Wishlist`).

  Keep the declaration until a deploy prints Cloudflare's `stale_tombstone` notice
  for it, then delete it. To rename a class twice, deploy the first rename before
  writing the second.

**Rename a field with `replaces`.** A rename that keeps the value and the type needs no migration step. Say what the
field was called, after its type:

```bynk,fragment
agent Cart {
  key id: String
  store ownerName: Cell[String] replaces owner = ""

  on call owner() -> Effect[String] {
    ownerName
  }
}
```

A record stored under `owner` loads as `ownerName`, and the first commit writes
`ownerName` alone. The lock records the rename and the change counts as additive,
so there is no `CartV1` type to write and the schema changes by one version. It
works for every storage kind (`Map`, `Set`, `Cache` and `Log` move their entries
on the first load after the deploy). Keep the clause until the build warns with
`bynk.field.replaces_settled` (after `bynk migrate` has raised the class's floor
past every version that stored the old name): then no stored version needs it. The
rename guide covers the rest, including renaming a field inside a stored record:
[Rename a field safely](/book/guides/type-system/rename-a-field-safely/).

**Carry the data across with a migration step.** When the change is more than a rename, declare a **migration step** that carries
the stored data across: a retyped field, a removed one, a value computed from
others, or a rename that also changes the value. Here `owner` becomes `ownerName`
and is tidied on the way:

```bynk,fragment
type CartV1 = { owner: String }

agent Cart {
  key id: String
  store ownerName: Cell[String]

  migrate from 1 (old: CartV1) {
    ownerName := old.owner.trim()
  }

  on call owner() -> Effect[String] {
    ownerName
  }
}
```

- **`old` declares what you read.** `CartV1` is an ordinary record type naming the
  fields of version 1 that the step reads. The build checks it against the version
  `bynk.schema.lock` recorded, so it can't drift from what is stored.
- **The body assigns current fields.** Each `f := e` gives a current field its
  migrated value. Each field is assigned at most once, the order doesn't matter, and
  a bare field name reads the value carried over from the old record, never one
  assigned earlier in the step. A field you leave alone is carried over if its
  shape didn't change.
- **Only the step's output is validated.** If a field's refinement narrowed, read the
  stored value through `old` and assign a corrected value to the same field, for
  example `most := match Quantity.of(old.most) { Ok(q) => q, Err(_) => 10 }`. A field
  the step doesn't assign is still validated on load. A bare read of a field you
  assign faults with `RehydrationViolation` if the stored value doesn't fit the
  current type, so use `old.f` to repair it.
- **Every change must be accounted for.** A removed field must be read (`old.f`) or
  dropped with `drop f`. A retyped field must be assigned. A `Set`, `Log` or `Cache`
  field can't be read or assigned in a step, so a change to one is covered by
  `drop f`, which starts it afresh.
- **Steps are pure.** No capabilities, no effects, and no `key`. A step that throws
  while running, such as an `Int` division by zero, faults on load as
  `MigrationFailed`, and the stored record is left alone. The step's output still
  has to satisfy your types: a refinement it breaks faults on load like any other.
- **One step covers older versions too.** A step `from 2` also handles a record
  from version 1 if every change from 1 to 2 was additive. A field of `old` that
  such a record lacks takes the default declared on the old type
  (`note: String = "n/a"`), or its type's zero.

When the step checks and your tests pass, run `bynk build` and commit the
updated `bynk.schema.lock` with the change. `bynk check` and `bynk test` read the
lock without changing it, so a green `bynk test` alone leaves the lock at the old
shape and the next deploy has no record of the new one.

In the editor you don't have to write the step from scratch. On the
`bynk.agent.non_additive_state_change` diagnostic, the code action **Add migration
from version N** reads version N from `bynk.schema.lock` and writes the step for
you: the `CartV1` type below the agent, and a `migrate from N` step after its
`store` fields (or after the migrations already there). A field that didn't
change is left out, since it is carried over. A retyped or new field gets
`field := _` with a comment, a removed field is listed in a comment to read or
`drop`, and a `Set`, `Log` or `Cache` field that changed gets its `drop`. The
step isn't finished until you replace each `_` (it doesn't parse before) and read or
`drop` each removed field, because the action never invents a value. It checks once
you have.

A stored record is migrated when it next loads, and written back in the new shape
the next time a handler changes it. A version that no step covers and that can't be
read forward warns with `bynk.agent.version_without_path`; a record at that version
faults with `NoMigrationPath` if one is ever loaded.

If the agent has never been deployed, there is no data to protect: you can instead
delete its `[agents."<context>.<Agent>"]` entry from `bynk.schema.lock`, and the
next build records the new shape as a fresh start.

`bynk check` and `bynk test` check against the lock without changing it; a
build records each new shape.

Every record an agent stores carries that version, as a `__v` field written with
it. Two things follow:

- **Rolling back is loud.** If you redeploy an older build after a newer one has
  written state, an agent whose record is newer than the code faults on load
  (`NewerSchema`) instead of misreading it, and leaves it untouched. Redeploy
  forward again to recover.
- **Re-baselining resets the version to 1.** Delete a class's lock entry only if
  it was never deployed: a deployed instance's records would be newer than the
  fresh baseline, and would fault. (Local `bynk dev` state needs no care: `bynk dev`
  starts every session with empty storage.)

A field your agent no longer declares, renamed before the lock recorded it, is
logged once by name when an agent loads it; its value is kept.

## Test a migration

A migration step is code like any other, so a test should prove it, and a test can only
do that by starting from a record an earlier build wrote. `seed` writes that record into an
instance's storage before the case first touches it, in the shape the lock recorded for the
version you name:

```bynk,ignore
suite shop

case "a version-1 cart migrates its owner" {
  seed Cart("c1") at 1 {
    owner: "ann",
    total: 7,
    qty: Map.empty()
  }
  let who <- Cart("c1").owner()
  expect who == "ann"
}
```

The case seeds a version-1 record, then calls a handler. The call loads the record through
the same path a deployed instance uses, so the `migrate from 1` step runs, and the case asserts
what the migrated agent answers. Nothing in the test knows how the record is stored.

- **Write the fields the lock recorded for that version.** `at 1` is checked against the
  version-1 snapshot in `bynk.schema.lock`: a field that version did not store is
  `bynk.test.seed_unknown_field`, a field it stored and the seed leaves out is
  `bynk.test.seed_missing_field`, and a version the lock holds no snapshot of is
  `bynk.test.seed_unknown_version`. Each value is checked against the stored type.
- **Which fields can be seeded.** A typed seed writes `Cell` and `Map` fields, of any stored type
  built from `String`, `Int`, `Float` and `Bool` with `Option`, `Result`, lists, sets, maps, records
  and sums. Write the value as a literal of that type: `Some("ann")`, `[{ sku: "a", qty: 2 }]`,
  `Paid { amount: 7 }`, or a bare `Open` for a variant with no payload. A record is `{ field: value }`
  with every field named, by the name the lock records. A bare variant name means the variant of
  the field's stored sum, even if a local of that name is in scope. A `Set`, `Log` or `Cache`
  field, a `Duration`, `Instant`, `Bytes` or `Decimal` inside a value, and a `Cell` that holds a
  `Set` itself, are left out and start from their default; writing one is
  `bynk.test.seed_unsupported_kind` or `bynk.test.seed_unsupported_type`. The exception is a field
  the version's `migrate` step reads: the step decodes the old record before a default is
  merged in, so a field it reads that has no zero value cannot be left out, and a typed seed
  cannot write it either when it holds one of those. Seed the whole record with `raw` then.
- **Faults are tested with the raw form.** A record from a newer build, or a version below the
  readable range, is not a shape the lock describes. `seed Cart("n") raw "{\"__v\":99}"` writes
  the JSON as given, and `expect Cart("n").owner() faults` proves the load refuses it.
- **Seed first.** A `seed` of an instance an earlier statement of the case already called is
  `bynk.test.seed_after_use`.
- **Across contexts.** In a `system` suite, name the participant:
  `seed shop.carts.Cart("c1") at 1 { … }`, and read it back through the participant's own
  service.

## Retire old migration steps

A step can only be deleted once no stored instance can still hold the version it
reads. Records migrate lazily, so an instance nobody has loaded since an old
deploy still holds its old version. `bynk migrate` tells you where each class
stands, and wakes every stored instance so the old steps can go.

1. **See where you stand.** `bynk migrate status` is offline. For each agent class
   it prints the recorded version and **floor** (the oldest version any instance
   can still hold), each step and the versions it covers, any version with no
   path forward, and the environments the project deploys the class to.

   ```text
   $ bynk migrate status
   shop.Cart  version 3, floor 1
     migrate from 2  covers 1..=2; deletable once the floor passes 2
     deployed to: default, staging (a sweep of both can raise the floor)
   ```

   VS Code shows the same report as the **State Migrations** node in the Bynk
   sidebar, and runs the sweep from there.

2. **Sweep every environment.** `bynk migrate sweep` lists each deployed Worker's
   stored instances through Cloudflare's API and wakes each one. It loads,
   migrates, and commits at the current version. It needs both
   `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`; the token needs
   "Workers Scripts: Edit".

   ```text
   $ bynk migrate sweep
   shop (default): Cart  1204 with stored data, woke 1204 (0 failed); deployed at 3, oldest held now 3
   shop-staging (staging): Cart  12 with stored data, woke 12 (0 failed); deployed at 3, oldest held now 3
   floor: shop.Cart 1 → 3 (every recorded environment swept in this run)
   ```

   The floor rises only when one run completed every environment
   `bynk.deploy.lock` records the class's Worker in. It never rises past the
   version any environment's deployed Worker writes. A sweep narrowed with
   `--env`, or one where any instance failed to wake, migrates what it can and
   leaves the floor alone.

   **Environments on different Cloudflare accounts.** `bynk deploy` records the
   account in `bynk.deploy.lock` when `CLOUDFLARE_ACCOUNT_ID` is set, and the sweep
   uses the recorded account for each environment. To raise a floor, use a token that
   reaches every one of those accounts. A user API token can include several. If you
   only have a token per account, sweep each environment with `--env`: everything
   migrates, but the floor stays where it is.

   If the ledger doesn't record an environment's account, the sweep leaves the floor
   alone and says so. Name the account yourself, or deploy again with
   `CLOUDFLARE_ACCOUNT_ID` set and commit the ledger:

   ```text
   $ bynk migrate sweep --account default=<account id> --account staging=<account id>
   ```

   The floor also waits until **30 minutes after a deploy**. Cloudflare's listing
   can take about 10 minutes to show a newly stored instance. An instance the
   previous build stored just before a deploy might be missing from a sweep run
   straight afterwards, and the floor would rise past it. A sweep inside that
   window still migrates everything it finds, and says how long until a sweep can
   raise the floor. A sweep's own key changes don't count as deploys.

3. **Commit the lock and delete the steps.** The raised floor is written to
   `bynk.schema.lock`. Commit it. The next build warns about each step below the
   floor (`bynk.agent.migrate_below_floor`): delete them, and their old types.

After a floor rise, roll a Worker back only to a build at or above the floor: an
older build would store new instances at a version no step covers. Commit
`bynk.deploy.lock` too, because the sweep can only cover the environments it
records.

## Address an agent

Construct an agent with its key, then call a handler (binding the effectful
result with `<-`):

```bynk,fragment
let c = Counter(CounterId.unsafe("a"))
let n <- c.increment()
```

## Related

- Tutorial: [Add a stateful agent](/book/tutorials/stateful-agent/).
- Reference: [agents](/reference/agents/).
- Guide: [Rename a field safely](/book/guides/type-system/rename-a-field-safely/).
- Diagnostics: [`bynk.agents.non_zeroable_state_field`](/reference/diagnostics/bynk.agents.non_zeroable_state_field/).
