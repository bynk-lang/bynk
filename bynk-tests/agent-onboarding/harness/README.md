# Harness

Runs one fresh agent on one task against a released `bynk`, with nothing else to learn
from. See [`../README.md`](../README.md) for the task set, the golden queries and how
results are reported.

| File | What it is |
|---|---|
| `brief.md` | What the agent is told: the rules (no repository, no website, no network; sources are `bynk`, `bynk-mcp` and a generated `AGENTS.md` once S5 ships) and how to keep the log. It teaches nothing about Bynk. |
| `friction-log-template.md` | The log the agent fills in: orientation, wrong guesses, lookups, hints that pointed wrong, gaps, counts, a wish list and the outcome. |
| `bin/bynk-mcp` | A one-shot stdio MCP client for `bynk mcp` (Python 3, standard library only). An agent with no MCP configuration can still use the same eight tools a configured client gets. |
| `fetch-bynk.sh` | Downloads a release binary into an empty directory and verifies it against the release's `SHA256SUMS`. |
| `setup-run.sh` | Builds a run directory: the task's `start/`, a `bynk` shim that logs each call, the wrapper, the brief, the prompt and a blank log. |
| `summarise-log.sh` | Counts what the shim and the wrapper logged, as a cross-check on the agent's own counts. |

## The run machine

It needs **Node 20+ with TypeScript** (`node`, and `tsc` or `tsx`, on `PATH`). `bynk test` compiles to
TypeScript and runs it under Node; without them every agent stops at a green `bynk check` and its
tests are never run, which looks like a finished run but is not one. `setup-run.sh` refuses to build
a run directory unless `node` (major version 20 or later) and one of `tsc` or `tsx` are present.

## Stored-state baselines

A start project that declares an agent with `store` state carries a `bynk.schema.lock` generated with
bynk 0.884.8 (the baseline version) from the project as it stands: `event-window`, `orders-cancel`
and `todo-priority`. The lock records the stored shape deployed data would have, so the toolchain can
answer a task's stored-state question (is this change additive?). Without it a first `bynk build`
records the agent's *new* shape as the baseline and the question has no answer. The other start
projects have no agent state and need no lock. Regenerate one only with the baseline binary, from the
unmodified `start/` (`bynk build` writes the lock), and never from an edited copy.

## One run

```sh
bin=$(harness/fetch-bynk.sh 0.884.8 /tmp/bynk-0.884.8)      # verified binary; prints its path
harness/setup-run.sh uptime-status /tmp/runs/uptime-status-1 "$bin"
```

Start a **fresh** agent (a new session or subagent with no memory of earlier runs, and the
same model each time) and give it exactly three things: the brief, the prompt, and
instructions to run `. <run>/env.sh` before every shell command. Do not add hints.

When it finishes:

```sh
harness/summarise-log.sh /tmp/runs/uptime-status-1
```

then read `friction-log.md` and grade `work/` by hand against the task's `grading.md`.

## What is enforced, and what is not

The shim, the wrapper and the checksum are mechanical. The brief's rules are not: an
agent with a shell can still run `curl` or read a checkout if it ignores them. So:

- Run in a directory outside any checkout, and with no checkout on the machine where you can.
- Ask for the **Outcome** section's statement of which sources it used.
- Read the agent's friction log and its transcript for a `curl`, a web fetch or a path outside
  `work/` (and the brief's three named files). `harness.log` records only `bynk` and `bynk-mcp`
  calls, so it cannot show those breaches. A run that broke the rules is discarded and redone,
  and the breach is itself a finding.

## The counts

Each is a number in the log's **Counts** section, which the agent fills in; the grader checks
it against the log and `summarise-log.sh`.

- **Check cycles:** each run of `bynk check`, `bynk test` or `bynk build`, or of `bynk_check` or
  `bynk_get_diagnostics`, to see whether an edit worked.
- **Distinct errors:** different `bynk.*` codes, or one code for a different cause.
- **Lookups:** questions put to `bynk book`, `bynk explain`, `--help` or an MCP tool. One question,
  however many queries it took, is one lookup; the log table says which.
- **Unanswered questions:** questions the tools could not answer, so the agent guessed or worked
  around them.
- **Wrong-hint incidents:** a diagnostic suggestion that was followed or checked and did not compile
  or did not do what it said.
- **Completed:** yes, partly or no, judged against `grading.md`, not the agent's own claim.

The track's bar (§9): over three runs per task, no unanswered question that a recipe covers, zero
wrong-hint incidents, and a median number of lookups at most half the 0.884.8 baseline.
