---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: A unit or integration test scripts a TCP connection, so the closure `withConnection` runs is exercised
---

## ADR: tcp-scripted-connection-double
title: A scripted connection runs the withConnection closure under test
summary: A stub right-hand side that scripts the peer, so the closure's protocol logic runs against the real runtime

**Status: decided.** The maintainer ruled that the syntax ships in the next release candidate, and the spelling below is approved.

**Context.** In TCP slice 1 a unit test can only stub the *result* of `Tcp.withConnection`
(`stub Cache.withConnection(_) returns Ok(Ok("+PONG"))`). That tests a handler's branches, and the
closure that holds the protocol (the sends, the framed reads, the replies it parses) never runs.
The integration tier and the workerd conformance fixture cover it with a real loopback peer, which
is heavy for a unit test and cannot model `Reset` and `Closed` as distinct outcomes on demand. The
slice-0 ADR (#3518) promised a scripted connection that does.

**Decision.** A `stub` for a scoped operation takes a new right-hand side that scripts
the peer instead of answering the call:

```
stub Cache.withConnection(_) connects {
  write "PING\r\n"
  read "+PONG\r\n"
}
```

- `read <String | Bytes>` delivers one chunk to the connection, in order. A script may split a reply
  across several `read` steps, which is how a framing test is written.
- `write <String | Bytes>` is matched against the **written byte stream**, not against individual
  writes: joining or splitting writes in the closure is not a bug, so two `send`s that together make
  `"PING\r\n"` satisfy one `write "PING\r\n"`, and one `send` can satisfy two consecutive `write`
  steps. A mismatch fails the case, naming the offset, the expected bytes and the actual bytes.
- `reset` ends the script with a connection reset, `close` with an orderly end of stream, and `hang`
  leaves a read pending, so the closure's `Reset`, `Closed` and `Timeout` handling are tested as the
  distinct outcomes they are. These three are **terminal**: a step after one is refused
  (`bynk.stub.step_after_terminal`).
- A script that runs out without a terminal step and is read again fails the case with "script
  exhausted"; it does not become `close`. A write past the end of the script fails the same way.
- A script not fully consumed when the closure returns (unread `read` chunks, or `write` steps the
  closure never made) fails the case, saying which step was left.

`connects` on an operation that is not scoped is `bynk.stub.connects_not_scoped`, and a `read` or
`write` whose value is not a `String` or `Bytes` is `bynk.stub.step_type`.

The closure runs for real, on the real runtime connection (`WorkersTcp`) over a scripted socket handed
in through its existing `connect` seam, so framing, buffering, limits and the closed-after-scope rule
are the production ones; only the socket is faked. The clause is accepted where a `stub` of a scoped
operation is, at the unit and integration tiers, and a script that is not fully consumed when the
closure returns fails the case (a `write` never made is a bug in the closure).

**How it runs.** The stub's method calls `__bynkScriptedConnection(base, op, steps, f)` (a test-runtime
module, `tcp_script`), which makes the base provider's `connectFn` a scripted socket and runs
`base.withConnection(f)`. At `integration` the base is the composed real provider. At `unit` a `Tcp`
instance now has a double of its own, the real `WorkersTcp` over no socket: its connection is the named
"not stubbed" error (the same one every other unstubbed capability gives), and a `connects` stub scripts
it. The socket reads step by step on demand (never ahead of the closure), so a step it did not read is
what is left over. The peer is taken in order: a `read` waits behind an unmet `write`, so a script that
needs a write the closure never makes ends in the unconsumed failure, not a hang.

**Consequences.** This is new suite surface, so it freezes at 1.0 and needs another release candidate.
It adds a stub right-hand side and five step keywords (contextual, so no existing program changes
meaning), and three new diagnostic codes (`bynk.stub.connects_not_scoped`, `bynk.stub.step_after_terminal`, `bynk.stub.step_type`).
No existing diagnostic or code changes. The tree-sitter grammar gains the `script_step` rule and the
`connects` alternative of a stub clause, and the unit tier gains a `Tcp` double (a test that used a
`Tcp` instance without stubbing it still fails with a named "not stubbed" error, now worded for
`withConnection`). `returns` keeps working for a test that does not care about the closure. A later slice can
add a `startTls` step for a `TcpConn` upgrade; it is left out here because a double for it needs the
upgraded socket scripted too.
