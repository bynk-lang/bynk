---
level: minor
changelog: `Tcp` (experimental) now runs: `withConnection` connects with `connect()` and hands its closure a buffered connection, with reads bounded by the instance's `@timeout`, a connection that fails closed on STARTTLS, and a closed flag so a call that outlives the closure finds `Err(Closed)` (refs #3518)
---

## ADR: tcp-runtime-buffered-reads
title: `WorkersTcp` frames reads over a buffer, bounds every read by `@timeout`, and closes with the closure
summary: How the Workers runtime behind `Tcp.withConnection` connects, reads, upgrades and closes

**Context.** The surface ADR fixed what a program can write and the checker refuses the rest. What
a connection does at run time was left to this slice, using what the slice-0 probes measured on
`wrangler dev`: chunks follow the sender's writes, a refused connect is one `opened` rejection
whatever the cause, a reset delivers what was sent and then rejects a read, `closed` resolves on a
reset, and a server that does not speak TLS gives `startTls()` nothing to report.

**Decision.**

- *Provider arguments.* A `Tcp` instance has no binding. Compose builds it as
  `new WorkersTcp(name, { host, port, tls, timeoutMs })` from the instance's options (a constant
  `@host` is already its literal), the way an `Upstream` instance takes its origin.
- *Connect.* `connect()` comes from `cloudflare:sockets`, loaded when the first connection opens, so
  no Node, browser or test build resolves it; `globalThis.__bynkTcpConnect` stands in for it in a
  test. A synchronous throw from `connect()` is `Disallowed` (port 25 and the platform's refused
  destinations), except a malformed address, which is `Other`. An `opened` rejection is
  `Other(message)`, and an `opened` that does not settle within `@timeout` is `Timeout`.
- *Buffered reads.* `readLine`, `readExactly`, `readUntil` and `readAll` frame over one buffer, so a
  message split across chunks reads whole and a read never swallows the start of the next.
  `readUntil` and `readLine` are refused past 64 KiB (`LimitExceeded`), `readAll` past its maximum.
  `readUntil` returns the bytes before the delimiter and consumes the delimiter; `readLine` strips
  a trailing carriage return.
- *Errors.* EOF before a frame completes is `Closed` (and is how `readAll` finishes), a read that
  rejects on an open socket is `Reset`, and every read and write runs under `@timeout`, so a silent
  peer is `Timeout`. Failure is read from the stream operations, never from `closed`.
- *STARTTLS fails closed.* `startTls()` is refused with `TlsFailed` when bytes are buffered, which
  would otherwise be read as if they had come over TLS; a handshake that rejects or does not finish
  within `@timeout` is `TlsFailed`. The plaintext connection is closed afterwards and the TLS one is
  what is closed when the closure finishes.
- *Closing.* When the closure finishes or faults, the connection is marked closed and the socket
  closed, so a call that outlives the closure (the effect the checker cannot see, #5400) is
  `Err(Closed)` and touches no socket.

**Consequences.** The checker's rules and this runtime together keep a socket inside its closure.
The unit tier stubs `withConnection` as it does any operation, which tests a handler's branches but
does not run the closure; a scripted connection that does (Reset and Closed as distinct
outcomes, as the slice-0 ADR sketched) is a later slice, filed as #5419. Slice 1's test tiers are that
stub, the integration seam (`__bynkTcpConnect`, pointed at a loopback server on Node) and the workerd
conformance fixture.
