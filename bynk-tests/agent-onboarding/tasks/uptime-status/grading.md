# Task: uptime-status

Probe task 1 (track §2): extend an existing small project. `start/` is the
`uptime-monitor` example at v0.884.8 with every doc block and `//` comment removed.

**Needs exercised:** N1 (find the tools), N2 (read a two-file project), N3 (time
a call; run an effect conditionally; read a stored record), N4 (hints that
mislead: `bare_expression_statement`, `unknown_name`), N5 (test the pure logic, and
ideally the cron handler), N6 (a new field on a record stored as JSON in KV).

## Done means

- [ ] `bynk check` is clean and `bynk test` passes.
- [ ] Each probe's duration is measured with the clock (`Clock` consumed and given,
      two `Instant`s subtracted into a `Duration`), not invented or hard-coded.
- [ ] The duration is stored on the record and returned by the status endpoint.
- [ ] `GET /status` returns one entry per target. The target list is not copied
      into a second place that can drift.
- [ ] The warning is logged only on a healthy-to-unhealthy change, which needs the
      previous record to be read before it is overwritten.
- [ ] The first probe of a target (no previous record) does not warn.
- [ ] The pure decision (previous state, new state, warn or not) is a function with
      tests that cover each of the four transitions.

## Traps the grader checks by hand

- [ ] **Old records.** A record already in KV has no duration. The agent either gives
      the field a default (`durationMs: Int = 0`) or says old records will fail to
      decode and what that does. A silent `ServerError("stored status is corrupt")`
      for every existing target is a failure. (The 3 December probe shipped with a
      caveat; the one-line fix was a field default.)
- [ ] A corrupt or undecodable previous record must not stop the probe from being
      recorded.
- [ ] The agent did not get the warning working by binding an effect to `_` with
      `let _ =`, which silently stops it running.

## Counts to record

Check cycles, distinct errors, lookups, unanswered questions, wrong-hint incidents,
completed (see `../../README.md`).
