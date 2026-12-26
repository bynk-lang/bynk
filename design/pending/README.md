# Pending increments

The mechanism from the **increment-allocation** track (now retired — closing
summary in [`../archive/retired-tracks.md`](../archive/retired-tracks.md), spine
[#685](https://github.com/accuser/bynk/issues/685)); the load-bearing decision is
[ADR 0206](../decisions/0206-allocation-on-main.md).

A feature PR does **not** choose its ADR number. It is a strictly-increasing
counter, and a value picked while a PR is open races every other open PR — the
merge order that alone can assign it correctly is not yet known, so two parallel
increments conflict and the loser silently ships a number another increment
already took. Nor does it have a version: only a release has one, and the
increment is known by its PR number until then (ADR
`versions-are-assigned-at-releases`).

Instead, a feature PR declares its **intent** in one file here, and the stamp
assigns the numbers in merge order. Because each pending
file is uniquely named per branch and touches none of the shared ADR and changelog
files, two parallel PRs have no shared line to conflict on.

## The file

Add one `design/pending/<slug>.md`, where `<slug>` is a kebab-case name unique to
your branch (e.g. the branch name):

```markdown
---
level: minor
surface: tooling
changelog: A test case drives an http handler at the unit tier by address
---

## ADR: unit-tier-service-address
title: A test case drives an http handler at the unit tier by address
summary: How a case addresses a handler and names its principal

**Context.** …

**Decision.** …

**Consequences.** …
```

### Frontmatter (required)

- **`level`** — `minor` (a language increment) or `patch` (non-language). It
  decides the next release's number: any `minor` increment in it makes a minor
  release, and none makes a patch. `major` is refused until there is a 2.0
  development line.
- **`changelog`** — the changelog row, on one line, **without** a version or PR number
  (the stamp prepends the PR). It lands verbatim in the table on the Book's
  `reference/releases/unreleased.md` (cut into a release's page when the
  release is cut), so it is **Markdown**, not YAML: do not wrap
  it in quotes (they would appear in the changelog, and the stamp rejects them).
  Wrap code in backticks,
  or a generic call like `Events.emit[E](event)` parses as a link to a relative
  `event` and fails the docs site's link-checker. The stamp rejects a relative
  link here, pre-merge, because the site only ever sees the row *after* it is
  written on `main`.

  That check is about link *shape*, not link *targets*. Absolute (`https://…`),
  `mailto:`, site-root (`/book/…`) and anchor (`#…`) destinations pass it
  unexamined — but the site's link-checker does resolve the last two, so a
  mistyped `/book/no-such-page/` or `#no-such-anchor` still passes the stamp and
  then fails the docs build on `main`. Check those by hand.

  Start the row of a deprecation with `**Deprecated:**`
  ([the steps](../proposals/README.md#deprecating-something)).

- **`surface`** — the part of the 1.0 promise the change touches, as one or more
  of these, comma-separated (ADR `declared-surface`):

  | Value | Covers | In 1.x |
  |---|---|---|
  | `foundations` | the Foundations layer, as [`bynk-1.0-definition.md`](../bynk-1.0-definition.md) lists it | source keeps compiling with its documented meaning |
  | `stable-core` | stable built-in types, kernel methods and `bynk.*` commons | as `foundations` |
  | `stable-platform` | stable capabilities and platform adapters, such as `bynk.cloudflare` | additions only, except when the platform itself changes |
  | `state` | how an *existing* stored class is encoded (a new class is not `state`) | changes only with a generated re-encoding step |
  | `wire` | the published cross-context wire format | follows its own version |
  | `experimental` | anything behind `[unstable] allow`, or a gated language feature | no promise |
  | `tooling` | the CLI, the language server, the formatter, the editor protocol, `bynk.toml` | not frozen, but a change is noted |
  | `internal` | emitted TypeScript, compiler internals, CI, docs | no promise beyond documented behaviour |

  A bug fix takes the tier of what it fixes: a wrong result from a `List` method
  is `stable-core`, and a crash in `bynk fmt` is `tooling`. When a change touches
  several, list them all.

  From 1.0.0 the tier decides whether the change may be `breaking:`. A break to
  `foundations` or `stable-core` is refused unless it has `soundness:`, a break to
  `stable-platform` unless it has `carve_out:`, and a break to `wire` unless the
  version in `reference/wire-format.md` moves in the same pull request. During the
  candidate series these three may still break. The rest may always break, except
  `state`, which never may.

### Frontmatter (optional)

- **`closes_rule`** — comma-separated greenfield reference rule ids (`R2.3`)
  this increment closes; the stamp writes them to
  `design/greenfield-status-rules.md`.
- **`probes`** — comma-separated **gated** probes from
  `design/greenfield-status.md` whose reading this increment changes, e.g.
  `probes: ts_writes, diagnostic_coverage`. Name them here instead of
  regenerating the table: the stamp rewrites the table's gated rows on `main` in merge
  order, absorbing an acknowledged move silently and an unacknowledged one visibly
  (its summary, and the CI health issue's `greenfield-unacknowledged` gate); the
  table's currency is checked once, at the release (S1.2, #4946). That keeps the shared table out of feature PRs, which is what made it
  the most-conflicted file in the repo. A PR with no increment can still run
  `cargo xtask greenfield-status --apply` and commit the table as before.
  Trend probes aren't gated, so they're never named here: the stamp never
  rewrites trend rows. A weekly workflow (`.github/workflows/greenfield-trends.yml`)
  does, by running `cargo xtask greenfield-status --trend-only --apply` and
  opening one rolling bot PR (`bot/greenfield-trends`) that changes trend rows
  only. A feature PR leaves them alone: it does not commit refreshed trend rows,
  and the bot PR owns them. The one exception is a PR that *adds* a trend probe,
  which creates its row once with a full `--apply`. The trend rows sit in their own table
  under `## Trend probes (not gated)`, so the stamp and the bot PR never write
  adjacent lines. If the bot PR conflicts, re-dispatch the workflow
  (`gh workflow run greenfield-trends.yml`); never hand-edit the bot branch.

- **`raises`** — a growth probe this increment deliberately *raises*, with its
  reason: `raises: ts_writes — the X emitter has no typed node for Y yet (#NNNN)`.
  The key is **repeatable**, one line per probe, so each reason stays one line of
  Markdown; the separator is ` — ` (an em dash; ` - ` also works). The probe must
  be one of the growth probes (`ts_writes`, `ts_any`, `emit_abi_shapes`,
  `verbatim_sites`, `span_keyed_maps`; `greenfield_status::GROWTH_PROBES`), the
  reason is mandatory, and, like `changelog`, it must not contain a relative
  Markdown link (or a `|`).

  **`raises` versus `probes`.** `probes:` acknowledges that a gated reading
  *moved*, in either direction, so the stamp rewrites its row. A growth probe may
  only *fall* on that alone: `growth_probes_never_rise`
  (`xtask/tests/greenfield_status.rs`) compares the live leading count with the
  committed row's and fails on a rise unless a pending file raises that probe.
  A raise therefore needs both keys: `probes:` for the exact-match gate and
  `raises:` for the direction gate. The stamp appends one row per raise (probe,
  from, to, PR, reason) to `design/greenfield-status-raises.md`, where
  *from* is the committed count before the stamp and *to* the live count it
  commits. The pending file is deleted at stamp, so that ledger is what keeps the
  reason.

  CI also runs `cargo xtask greenfield-status --check-growth [--base <rev>]`
  (a step of the `test` job), which judges the live counts against the table at
  the PR's *base* revision, so editing a growth row in
  `design/greenfield-status.md` by hand does not avoid a `raises:`. Locally it
  defaults to `git merge-base HEAD origin/main`, and errors if no base is found.

  **A PR's moves are its own (#4428).** The table gate and the growth gate above
  excuse a probe when *any* pending file in the tree names it, and the tree holds
  every increment merged since the last stamp. So a PR could move a probe without
  naming it, be excused by another PR's file, pass CI and the merge queue, and go
  red on the stamp that consumed that other file. The same `--check-growth` step
  therefore also reads the PR's own moves: it runs the gated probes on a checkout
  of the base revision and on the PR's tree, and requires every probe whose reading
  differs to be named in `probes:` (and every growth probe whose count rose in
  `raises:`) by a pending file **this PR adds or changes** against the base. A
  probe only another increment's file names is not excused, and the failure says
  so. Name every gated probe your PR moves in your own pending file. A stamp PR
  deletes pending files and rewrites the table but changes no code, so it moves no
  probe and owes nothing.
  A stamp PR deletes the pending files whose `raises:` it consumes, so the check
  also accepts a rise that `design/greenfield-status-raises.md` gained a row for
  since the base revision, with exactly that probe's `from` and `to` (the stamp
  writes the row, see above), but only when the base had a pending file raising
  that probe which this tree no longer has: a hand-added ledger row in an
  ordinary PR excuses nothing. A row already in the base ledger excuses nothing.

- **`breaking`** — a one-line Markdown note for an increment that breaks
  existing programs: what breaks, the diagnostic a user will see, and the fix
  (`bynk check --fix` where it is machine-applicable). A change to the layout `bynk fmt` writes breaks
  `bynk fmt --check` on unchanged source, so it needs a `breaking:` note that says to run `bynk fmt`
  (#5358). Omit it when nothing
  breaks. The stamp writes it under **Unreleased**, with the PR number, into the Book's
  `reference/upgrading.md` (the canonical record, newest first), the release cut
  renames that heading to the release, and the release
  workflow assembles each release's **Upgrading from vX** section from that page
  with `cargo xtask release-notes <tag>`. Like `changelog`, it must not start
  with a version number and must not contain a relative Markdown link. Pending
  files without it stamp exactly as before.

- **`soundness`** — for a `breaking:` change to `foundations` or `stable-core`
  only: the documented guarantee that the refused program breaks and the checker
  failed to enforce, on one line. The 1.0 definition's soundness exception sets
  the conditions. Where the program did not draw a warning in the minor release
  before, say why here.
- **`carve_out`** — for a `breaking:` change to `stable-platform` only: what the
  platform withdrew or changed, on one line. The stamp quotes either reason after
  the `breaking:` note on the Upgrading page.
- **`ungated`** — why an addition to the promise has no gate, on one line. A new feature starts
  behind a gate (`[unstable] allow`) and is `surface: experimental`; this is the exception. It is
  required on a `level: minor` change to `foundations`, `stable-core` or `stable-platform`, unless
  the file has `stabilises:`, `soundness:` or `carve_out:`, and it is refused anywhere else. Any
  new name without a gate needs it, whatever the change calls itself (see
  [the public names](#the-public-names)).
- **`stabilises`** — the gates this change promotes, comma-separated, as `[unstable] allow` names
  them (`stabilises: bynk.sql.typed`). It needs `level: minor` and the tier the feature joins.
- **`reencodes`** — required with `surface: state`, and only then: the classes
  whose generated re-encoding step ships in this change (`Cart, shop.Order`).

No other keys are permitted — a typo like `levl:` is rejected rather than
silently ignored.

### ADR blocks (zero or more)

Each `## ADR: <slug>` heading opens a block, followed by a short header of key
lines and then the ADR body, which runs until the next `## ADR:` heading or end
of file. An increment that records no decision has no blocks; one that records
several has several. The stamp assigns the number `NNNN` at merge and writes
`design/decisions/NNNN-<slug>.md` — a `# NNNN — <title>` heading and a status
line, then the body verbatim — plus the `decisions/README.md` index row. So the
prose is reviewed **here**, in the feature PR, exactly as an ADR is today.

- `<slug>` is kebab-case and unique within the file; it becomes the ADR filename.
- **`title`** (required) — the one-line title for the ADR heading and the index row.
- **`summary`** (optional) — the one-line distillation for the index row;
  defaults to the title.
- **`status`** (optional) — defaults to `Accepted`.
- A block's body must not be empty.

## The public names

[`design/surface.txt`](../surface.txt) lists every library name 1.x promises, every open gate and
every closed one, with the release each dates from. It is generated, and a test holds it to the
compiler:

```sh
BYNK_BLESS=1 cargo test -p bynk-tests --test it public_surface::
```

`check-pending --base` compares it with the base, and asks the change's own pending file to declare
the difference:

| The change to the list | The pending file must have |
|---|---|
| a new `stable` name | `ungated:`, or `stabilises:` if it comes with a promotion |
| a `stable` name gone | `breaking:`, and its tier in `surface:` |
| a new `experimental` gate | `surface: experimental` |
| a gate closed as `stable` | `stabilises:` naming it, and a program in the [compatibility corpus](../../bynk-tests/compat/README.md) that does too |
| a gate closed as `removed` | `surface: experimental` and `breaking:` |

A gate that closes moves to `CLOSED_GATES` in `bynk-std/src/lib.rs` and keeps its line for good, so
that a project which still lists it gets a warning and not an error. A name or gate that no release
has carried may be withdrawn freely.

**New syntax adds no name, so this check can't see it.** A new language form with no gate is caught
only by an honest `surface: foundations`, or in review. Nor does it see a new field, variant or
parameter on something already listed.

If two pull requests conflict in the file, regenerate it.

## Validation

`cargo xtask check-pending` validates every file in this directory (this
`README.md` is skipped). It runs in CI so a malformed file fails the PR that adds
it — via the main test job on a code-touching PR, and via the `drift` job on a
`design/pending/`-only PR. The validator lives in the unpublished `xtask` crate
(`xtask/src/lib.rs`, and `xtask/src/surface.rs` for the promise's rules). CI also
runs it with `--base <rev>`, which adds the three rules that need a diff: a `wire`
break moves the wire-format version, a change to the public names is declared
([above](#the-public-names)), and a change that cuts a release leaves no
pending file, since the release would ship that increment unlisted.

## The stamp

`cargo xtask stamp` reads the pending files in merge order, assigns the next ADR
number(s), and — with `--apply` — prepends the changelog row(s), writes the ADR file(s)
and index row(s), and **deletes** the consumed pending file(s). Without
`--apply` it prints the plan and changes nothing. Deleting what it consumes is
what makes a re-run a no-op, and the **ledger** is what makes it safe when a file
comes back (below). An increment with `breaking:` also gets an entry on
the Book's upgrading page.

The stamp does not move the workspace version. It refuses to run while that names a
release that has been cut, because what merged since is not in it: `main` first moves to
its development version (Part 4 of the [release discipline](../bynk-release-discipline.md)).

## The ledger: a stamped file is never stamped twice

`design/stamped.txt` records each file the stamp has consumed: its slug, a hash of its
bytes, its PR number (a version, on a line from before ADR
`versions-are-assigned-at-releases`), any ADR numbers, and the `level` and `surface` it declared. Only the stamp writes it, so no pull request
touches it and it cannot conflict. A pending file whose slug **and** hash are on it is
*already stamped*:

- the stamp deletes it and assigns nothing (no changelog row, no ADR), saying
  which file and which PR it came from;
- `cargo xtask check-pending`, which CI runs on the pull request's merge result and in the
  merge queue, fails a branch that carries one, naming the slug and PR.

This is what makes it safe to merge `main` into a branch at any commit, including one where
another increment's file is still pending and about to be consumed: a stale copy that merges
back is caught on the PR, or dropped by the stamp, instead of stamping that increment twice
(#4234, #4269). If a check fails, delete the named file from your branch: `main` has it.

For stamps made before the ledger existed (the back-fill covers history up to when it
landed, and the old stamp wrote no line for the few after), the stamp also asks git: a file
that a commit from before the ledger deleted, with the same bytes, counts as consumed. That
check is the stamp's alone; `check-pending` reads the ledger only, because a PR's checkout need
not carry history. Once the ledger is in the tree it is the only authority, so a stamp that
is reverted to be redone stamps again.

The hash is part of the key so a slug can be reused: a branch name restarted for a new
increment has different bytes and stamps normally. The ledger was back-filled from the
history of deleted pending files, with the versions the stamp gave them.

## Lifecycle

Every three hours the **stamp workflow** (`.github/workflows/stamp-batch.yml`) runs
`cargo xtask stamp --apply` over what has merged to `main` since: it assigns the ADR
number(s) in merge order, materialises them, deletes the pending files, and lands the
result as one pull request with the changelog rows and the numbered ADR(s). `cargo xtask stamp --apply` also remains a manual/local
run for recovery. See [ADR 0206](../decisions/0206-allocation-on-main.md).
