---
title: Run your tests
---
**Goal:** run a project's `suite` and `integration` blocks, read pass/fail, and —
in your editor — click straight from a failing expectation to the line that failed.

Once you've [written some tests](/book/guides/testing/write-tests/), run them with `bynk test`:

```sh
bynk test            # from the project root
```

`bynk test` compiles the project (every generated `tests/*.test.ts` module
included), then runs the aggregated runner under Node — type-checking as it goes,
so a type error stops you with the usual diagnostics. It also checks every event
against the committed `bynk.schema.lock`, without writing it, so a breaking event
change fails the run with `bynk.event.non_additive_schema_change` (see
[the schema registry](/book/concepts/events/understand-events/#checking-against-the-lock-without-writing-it)),
and a breaking change to an agent's stored state fails it with
`bynk.agent.non_additive_state_change` (see
[Change stored state safely](/book/guides/agents-and-state/stateful-agent/#change-stored-state-safely)).
It exits non-zero if any case fails. A project with no tests prints
`warning: no tests found` and exits 0; add `--require-tests` to fail instead, so CI
cannot pass a project that never wrote a test. To run only some tests, repeat `--case "<name>"` for
each case or pass `--suite <name>` for a suite; a name that matches nothing fails the run
instead of passing with nothing run (see
[Selecting tests](/reference/tooling/bynk-cli/#selecting-tests)). You need `node` and `tsc` (or `tsx`) on your `PATH`; check with
[`bynk doctor --only test`](/reference/tooling/editor-and-tooling/doctor/).

```text
commerce.money:
  ✓ accepts positive
  ✗ deliberate failure
    expect total == 900
    expected: total == 900
    actual:   950 == 900
    at tests/commerce/money.bynk:8:12

1 passed, 1 failed.
```

A failed `expect` reports the predicate and — for a top-level comparison — its
**expected-vs-actual** operands, plus the **`path:line:col`** of the line that
failed, for both unit and integration tests.

## Generative failures: seeds, shrinking, and `--seed`

A [`property`](/reference/testing/) runs its `for all` body over many
generated inputs. When one fails, the report tells you how many cases ran, the
run's root **seed**, and a **shrunk** counterexample — the smallest inputs that
still fail — with a copy-paste line to reproduce it:

```text
commerce.money › more discount, never a higher price
  property failed after 41 cases (seed 0x5f3a)
  shrunk counterexample:  p = 100, a = 10, b = 20
  expect discount(p, b) <= discount(p, a)
  reproduce: bynk test commerce/money.bynk --seed 0x5f3a
```

Each run draws a **fresh random seed**, printed only on failure. Thread it back
with `bynk test --seed <hex>` (e.g. `--seed 0x5f3a`) to make the run reproduce
byte-for-byte — the same generated inputs, the same shrink, every time. This is
what the reproduce line pastes for you, so a flaky-looking property becomes a
deterministic one you can debug.

Shrinking has a budget of 400 body runs. A whole-number input is shrunk by binary search,
so it reaches a local minimum (no single step down in any input still fails) well inside the
budget. When the budget ends first, the report says so, `shrunk counterexample (shrinking
stopped at its budget):`, and the inputs shown still fail but may not be the smallest.

A `where` filter can leave a property with fewer cases than it asked for. If **no** draw
satisfies it, the property has checked nothing, so it fails instead of passing:

```text
shop.money › impossible
  property "impossible" ran no cases: no draw satisfied the `where` in 2,550 attempts (seed 0x5f3a)
  widen the `where`, or pin a witness in a `case`
```

If some draws do, the property passes (a rare filter must not make a run flaky by seed),
and the run says how many cases it got:

```text
  ✓ rare
    passed after 5 of 100 cases; the `where` rejected 2,545 draws
```

A `where` that can no longer be met usually means a refinement changed after the property was
written, so a short run is worth a look.

In VS Code the Testing view shows the seed and the counterexample as part of a
failed property, and offers **Re-run with this seed** on it. **Pin this seed**
keeps the seed for that one test, so running the test again repeats the failure;
a pin is held back, and shown as stale, once the suite's property tests change (one
added, removed or reordered), because the seed could then draw a different stream.

When an agent's `invariant` or `transition` refused the commit, the Testing view adds
a line naming it, such as `Violated invariant Wallet.nonneg`, and clicking the line
opens that declaration. A failed history also gets one line for each step the agent
refused, such as `Step 2 (Spend) was refused by invariant Wallet.nonneg`, because a
refused step is recorded as data and would otherwise not show which declaration
refused it. A line the driver could not place opens the failed test instead. Each refused step also gets a line such as
`Step 2 called Wallet.spend` that opens the handler the step called, when the
language server can place it.

## Machine-readable results: `--format json`

For CI and tooling, `--format json` emits a single, stable JSON **document**
instead of the human lines:

```sh
bynk test --format json
```

```jsonc
{
  "passed": 10,
  "failed": 1,
  "suites": [
    {
      "name": "commerce.money",
      "kind": "unit",
      "cases": [
        {"name": "accepts positive", "outcome": "pass"},
        {"name": "deliberate failure", "outcome": "fail",
         "message": "expect total == 900\n  expected: total == 900\n  actual:   950 == 900\n  at tests/commerce/money.bynk:8:12",
         "location": {"path": "tests/commerce/money.bynk", "line": 8, "col": 12}}
      ]
    }
  ]
}
```

Each suite carries a `kind` (`"unit"` or `"integration"`) and a clean `name`; a
failing case carries a `message` and a structured `location` for click-through.
The exit code is unchanged — `0` only if the project compiled and every case
passed.

There are three shapes a consumer should handle, distinguished by `error`:

- **a normal run** — `suites` present, no `error` (it may still have `failed >
  0`);
- **a compile failure** — no `suites`; `error.kind` is `"compile"` and
  `error.diagnostics` carries the `path:line:col: severity[category]: message`
  lines (the same shape the editor's problem-matcher reads);
- **a crashed run** — the `suites` observed before the crash, plus `error.kind`
  `"runtime"` with the captured `stderr`.

The exit code always follows the runner's own process status, so a crash is
never reported as success.

For a consumer that wants results while the run is going, `--format ndjson` writes the
same information as one JSON event per line, each case when it finishes and with how
long it took (see
[Streaming results](/reference/tooling/bynk-cli/#streaming-results)). The VS Code Test Explorer
uses it, so a long project fills in case by case, and the Testing view shows each
case's duration.

## Would the tests notice? `--mutate`

Coverage shows which lines ran, not whether a test would fail if they were wrong.
`bynk test --mutate` changes the code one small way at a time (`a < b` becomes
`a <= b`, `&&` becomes `||`, an `if` condition becomes `true`, `+` becomes `-`, one `AND` conjunct dropped from a SQL `WHERE`), runs the suites that exercise it, and lists the
changes that no suite caught:

```text
mutation: 3 mutants, 1 killed, 1 survived, 1 not covered by any suite, 0 invalid (score 50%)
  SURVIVED  src/demo/limits.bynk:4:5  demo.limits.within  `<` → `<=`
```

That survivor means nothing in the suites tries `within(5, 5)`: add a case at the
boundary and the mutant is killed. Some survivors change nothing a test could see;
exclude those in [`[test.mutate]`](/reference/tooling/manifest/#testmutate), which can name a whole
file, a declaration or one rule clause (`payments.fakeCharge.requires`). A mutation that only
*weakens* an `ensures`, `invariant` or `transition` is not made at all, since no test could
fail it. Your files are never touched, and the unmutated suites must pass first.

On a large project, keep a CI run proportional to the diff and spread it over the
machine's cores: `bynk test --mutate --changed origin/main --mutate-jobs 4` mutates
only the declarations in files that differ from `origin/main`, four at a time. The
report is the same whatever the job count. `--mutate-fast` skips the `tsc` run of each mutant and
checks again with it the results that could be wrong, for a run that is faster by a third or more
(it can report a mutant `tsc` would reject as killed rather than invalid; the reference says when). See
[Mutation testing](/reference/tooling/bynk-cli/#mutation-testing) for the flags, the exit code and
the JSON shape.

## Coverage: `--coverage`

`--coverage` runs the suite as normal, then reports **statement/line coverage
attributed to your `.bynk` source** — not the generated TypeScript:

```sh
bynk test --coverage
```

```text
✓ 12 passed  (rate-limiter)

Coverage
  src/limiter.bynk    ▓▓▓▓▓▓··   86%   (42/49 lines)
  src/decide.bynk     ▓▓▓▓▓▓▓▓  100%   (11/11 lines)
  src/entry.bynk      ▓▓▓▓▓···   71%   (20/28 lines)  uncovered: 34-38, 51
  ─────────────────────────────────────────────────
  total                          84%   (73/88 lines)
```

Coverage is collected out-of-band by the runtime (V8's `NODE_V8_COVERAGE`) and
remapped through the same source maps the debugger trusts, so the generated
`.ts`/`.js` layer is invisible: a covered line is a **`.bynk`** line. Generated
glue with no source origin (codec wrappers, capability-injection) is
out-of-scope — never counted as uncovered user code — and the measured set
excludes your `tests/` tree and the workers scaffold an integration suite stands
up, so what you see is the source you are actually testing. The standard
library's own sources (what `consumes bynk.cloudflare`, say, brings in) run too,
but they are not lines your project can cover, so they are neither listed nor
counted in the total.

**`system` cases are not measured.** A `system` case runs your Workers in the same
process but through the platform's doubles, outside what coverage attributes, so a
line that only a `system` case reaches (a route tested only at `system`, an actor's
predicate) reads as uncovered. When a run includes `system` cases, the table ends
with a note saying so, and how many ran:

```text
  note: 1 `system` case ran: lines reached only through a `system` case's Workers are not counted, so a route tested only at `system` shows as uncovered here
```

A run with no `system` case prints no note. Read the rows of such a run as the
coverage of your `unit` and `integration` cases.

`--coverage` needs the `tsc → node` run: it is **incompatible with `--inspect`
and `--no-run`**, and requires `tsc` and `node` on your `PATH` (the `tsx`
fallback is not supported for coverage). Any of those combinations fails with an
actionable message rather than silently producing wrong numbers. This increment
reports **line/statement** coverage; per-branch coverage is a planned follow-up.

With `--format json`, the same numbers arrive as a `coverage` block instead of
the table — for a CI artefact:

```jsonc
{
  "passed": 12,
  "failed": 0,
  "suites": [ /* … */ ],
  "coverage": {
    "covered": 73,
    "lines": 88,
    "percent": 84,
    "files": [
      {"path": "src/limiter.bynk", "covered": 42, "lines": 49, "percent": 86,
       "uncovered": [], "covered_lines": [3, 4, 5 /* … */]},
      {"path": "src/entry.bynk", "covered": 20, "lines": 28, "percent": 71,
       "uncovered": [34, 35, 36, 37, 38, 51], "covered_lines": [2, 3 /* … */]}
    ]
  }
}
```

The block is present only for a `--coverage` run that attributed lines (or that ran
`system` cases, below); a normal run omits it, so an existing consumer's document is byte-for-byte unchanged.
Every `path` is a project-relative `.bynk` file, whether you name the project
as `.` or by its absolute path. `uncovered` lists the 1-based source lines that
never ran, and `covered_lines` lists the ones that did, so the two together are
every executable line. (`covered` is the count.)

When the run included `system` cases the block ends with an `unmeasured` object, the
count and the same sentence as the table's note:

```jsonc
"unmeasured": {
  "system_cases": 1,
  "note": "1 `system` case ran: lines reached only through a `system` case's Workers are not counted, so a route tested only at `system` shows as uncovered here"
}
```

It is absent when no `system` case ran, so a run of unit cases keeps the block above
exactly. A run whose only measurable code runs inside the Workers still carries the
block, with no files, so the note explains the empty table.

## In the editor: the Test Explorer

The [VS Code extension](/reference/tooling/editor-and-tooling/editor-support/) consumes that
JSON surface directly. Open the **Testing** view (the beaker icon): the tree
populates by **discovery** — `bynk test --no-run --format json` lists your
suites and cases without running them, so each test links to its `.bynk` line
before you run anything (use the Refresh control to re-discover after edits).
Run from the tree, or invoke **Bynk: Run Tests** from the command palette;
results then show inline, a failing expectation links to its `.bynk` line, and a
compile failure lands in the Problems panel exactly as
[`bynk check`](/reference/tooling/bynk-cli/) does. The extension resolves `bynk` the
same way the other tasks do — the `bynk.bynkPath` setting, else `bynk` on
`PATH`.

A [doc example](/reference/testing/#doc-examples-run) marked `bynk test` is a
case named `doc example <file>:<line>`, in the suite of the unit it documents. It
links to its fence in the `.bynk` source, and carries a `doc-example` tag, so the
Testing view's filter (**Filter by tag**) shows the doc examples together, or
leaves them out.

**Run with Coverage** in the Testing view runs `bynk test --coverage --format
json`. VS Code's **Test Coverage** view then lists each `.bynk` file's line
percentage, and the editor gutter marks the lines that ran and the lines that
didn't. On one test case it measures that case alone, and the run is named for the
case; on a suite, several cases or a file it measures the whole project, and says
so. A case's report is not a slice of the whole project's report: the two can
disagree about a line that ran, for a reason unrelated to what the tests cover
([#2270](https://github.com/bynk-lang/bynk/issues/2270)). Where coverage can't run
(only `tsx` on `PATH`), the run reports the driver's reason and offers **Run
Doctor**.

The Run profile's **Watch** toggle reruns the watched tests when a `.bynk` file or
`bynk.toml` changes, after a short quiet period, cancelling a run still in flight.

## Related

- [Write tests and stub collaborators](/book/guides/testing/write-tests/) — the `suite` block, `expect`, and `stub`.
- [Test tiers](/book/guides/testing/integration/) — the `as <tier>` dial and a `system` flow over the real wire.
- Reference: [CLI (`bynk`)](/reference/tooling/bynk-cli/) — every `bynk test` flag and exit code.
