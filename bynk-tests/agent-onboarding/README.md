# Agent-onboarding benchmark

The benchmark for the agent-onboarding track
([`design/tracks/agent-onboarding.md`](../../design/tracks/agent-onboarding.md) §9,
issue #4990). It answers one question: can an agent with no knowledge of Bynk, given
only a released `bynk`, finish a typical task without wrong guesses and dead ends?

It is run by hand. It costs tokens and isn't deterministic, so there is no CI job
(track §5.1 Q7).

This directory has two parts, landed in two changes (the task set first):

| Part | Contents |
|---|---|
| Task set and search golden set | `tasks/`, `golden-queries.toml` |
| Harness (see [`harness/README.md`](harness/README.md)) | `harness/`: the agent brief, the friction-log template, the stdio MCP wrapper, the release-download script, and per-run setup |

**Baseline on 0.884.8: pending** (the sonnet runs were stopped by model safeguards on 3 December 2026; the maintainer will decide how to run it).

## The task set

Six tasks, each in `tasks/<name>/`:

- `prompt.md`: the request, in a user's words. This is all the agent is given about the task.
- `start/`: the project the agent starts in. Empty for a new-project task.
- `grading.md`: what "done" means, the traps to check by hand, and which needs
  (N1 to N6, track §2) the task exercises.

| Task | Start | What it tests | Needs |
|---|---|---|---|
| `uptime-status` | `uptime-monitor` | Probe task 1 (§2): timing, a list endpoint, a state-change warning, tests | N1 N2 N3 N4 N5 N6 |
| `polling-service` | nothing (`bynk new`) | Probe task 2 (§2): agent state, validation, an event, a second context, tests | N1 N3 N4 N5 |
| `markdown-strikethrough` | `markdown` | A larger existing project (about 450 lines, three units) | N2 N3 N4 N5 |
| `todo-priority` | `todo` | A change to stored state that is already deployed | N6 N3 N4 N5 |
| `event-window` | `event-log` | A route whose correct answer needs a handler test under a controlled clock | N5 N3 N4 N1 |
| `orders-cancel` | `orders` | A deliberately TypeScript-shaped request (`class`, `throw`, `null`) | N1 N3 N4 N5 |

### Keeping the answer out of `start/`

A `start/` project must not teach the language. Each one is an `examples/` project
at v0.884.8 with every `---` doc block and every `//` comment removed, its manifest
comments removed, and its README left out, as the 3 December probe did for
`uptime-monitor`. Each compiles and passes its own tests with `bynk` 0.884.8. When you
add or refresh a task, strip first and then run `bynk check` and `bynk test` in `start/`.

Each task's `grading.md` names its traps (for example, a field with no default on a
stored record). A green `bynk test` is not the bar: in the probe, agents passed while
one silently dropped corrupt records.

## `golden-queries.toml`

The search golden set (track §9). Each query is paired with the section id it should
return first, for S1 (#4995) to turn into a unit test over the bundle, so a ranking
weight can't regress a good answer.

- **Section ids** are `<page path>#<slug>`, as in track D1 (for example
  `reference/agents#rename-a-store-field`). The page path is the page's path under the
  Book and Reference trees, as in its URL without the host (`reference/types`,
  `book/tutorials/testing`). The slug is the site's anchor: an explicit `{#anchor}` wins,
  otherwise the heading text slugged as Starlight does (lower-cased, punctuation dropped,
  spaces to hyphens), with a `-1`, `-2` suffix for a heading repeated on a page.
- **The tool does not emit ids yet.** S1 adds them. These ids were derived by hand from
  the docs sources under `site/src/content/docs/` by D1's rule. S1 should check its
  implementation against this file first, and any disagreement is a finding to resolve,
  not to paper over. Two kinds of heading are worth a look: a heading with an explicit
  `{#anchor}` (for example `Cron and queue at \`system\`` is `cron-queue-system`) and one
  with punctuation (`The portable surface — \`bynk\`` is `the-portable-surface--bynk`, with a
  double hyphen where the dash was).
- **`baseline_rank`** records where the answer ranked on 0.884.8 (1 to 5, or 0 for "not
  in the top five"). Five queries are at 1 and guard what works. The rest are targets.
- **`expect` names the best section that exists today.** Several of the §2 N3 questions
  have no section that answers them: driving a route with a path parameter from a test is
  one, and typing a bare `None` is another. They are left out, not given a wrong target;
  the recipes (S4) add the sections, and this file gains the queries then.

## Running it

The harness in [`harness/`](harness/README.md) does steps 1 to 3. In outline, per run:

1. Download `bynk` 0.884.8 and verify it against `SHA256SUMS`.
2. Copy `tasks/<name>/start/` into a scratch directory outside any checkout.
3. Start a fresh agent there with the brief and `prompt.md`. Its only sources are `bynk`
   and `bynk mcp` (and the generated `AGENTS.md` once S5 ships).
4. Collect its friction log and the final project. Grade it by hand against `grading.md`.

**Model and runs.** The baseline names its model. A change of model re-baselines; it is
not compared across models. Run each task three times and report medians.

**Reporting.** A comment on #4990 with the counts table and the logs attached. The
counts, per run: check cycles, distinct errors, lookups, unanswered questions,
wrong-hint incidents, completed or not. Read the logs, not just the counts.

**Rotation.** Replace one task per release, so the set doesn't get fitted to.
