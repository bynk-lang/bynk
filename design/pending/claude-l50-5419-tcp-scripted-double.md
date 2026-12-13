---
level: minor
changelog: A unit or integration test scripts a TCP connection, so the closure `withConnection` runs is exercised
---

## ADR: tcp-scripted-connection-double
title: A scripted connection runs the withConnection closure under test
summary: A stub right-hand side that scripts the peer, so the closure's protocol logic runs against the real runtime

**Status: design draft for review. The clause spelling below is provisional; no checker or emitter code exists yet.**

**Context.** In TCP slice 1 a unit test can only stub the *result* of `Tcp.withConnection`
(`stub Cache.withConnection(_) returns Ok(Ok("+PONG"))`). That tests a handler's branches, and the
closure that holds the protocol (the sends, the framed reads, the replies it parses) never runs.
The integration tier and the workerd conformance fixture cover it with a real loopback peer, which
is heavy for a unit test and cannot model `Reset` and `Closed` as distinct outcomes on demand. The
slice-0 ADR (#3518) promised a scripted connection that does.

**Decision (provisional).** A `stub` for a scoped operation takes a new right-hand side that scripts
the peer instead of answering the call:

```
stub Cache.withConnection(_) connects {
  write "PING\r\n"
  read "+PONG\r\n"
}
```

- `read <String | Bytes>` delivers one chunk to the connection, in order. A script may split a reply
  across several `read` steps, which is how a framing test is written.
- `write <String | Bytes>` expects the closure to write exactly that next; any other bytes fail the
  case, naming the expected and the actual write.
- `reset` ends the script with a connection reset, and `close` with an orderly end of stream, so the
  closure's `Reset` and `Closed` handling are tested as the distinct outcomes they are.
- `hang` leaves a read pending, so a `@timeout` is testable.

The closure runs for real, on the real runtime connection (`WorkersTcp`) over a scripted socket handed
in through its existing `connect` seam, so framing, buffering, limits and the closed-after-scope rule
are the production ones; only the socket is faked. The clause is accepted where a `stub` of a scoped
operation is, at the unit and integration tiers, and a script that is not fully consumed when the
closure returns fails the case (a `write` never made is a bug in the closure).

**Consequences.** This is new suite surface, so it freezes at 1.0 and needs another release candidate.
It adds a stub right-hand side and four step keywords (contextual, so no existing program changes
meaning). `returns` keeps working for a test that does not care about the closure. A later slice can
add a `startTls` step for a `TcpConn` upgrade; it is left out here because a double for it needs the
upgraded socket scripted too.
