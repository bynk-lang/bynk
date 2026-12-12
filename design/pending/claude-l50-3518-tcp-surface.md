---
level: minor
raises: emit_abi_shapes — the std adapter now declares `TlsConn`, `TcpConn`, `TcpError` and `Tcp`, each a new shape in the emitted ABI (#3518)
probes: diagnostic_coverage, emit_abi_shapes, emit_diagnostics, explained_codes
changelog: `Tcp` (experimental): a named instance fixes a TCP destination, and `withConnection` runs a closure with a `TlsConn` or `TcpConn` that cannot leave it (`bynk.tcp.*` checks; the runtime follows) (refs #3518)
---

## ADR: tcp-scoped-connection-surface
title: A `Tcp` connection is a closure-scoped value, and `withConnection` is the one capability operation that takes a closure
summary: How slice 1 of outbound TCP types `withConnection`, keeps a connection inside its closure, and what it refuses

**Context.** The outbound-TCP ADR fixed the surface (`Tcp` instance, `withConnection`, `TlsConn`,
`TcpConn`, buffered reads, `startTls`, `TcpError`) and left the lambda form to slice 1. Two things in
the checker decided it. A capability operation's signature refuses a function type
(`bynk.types.function_at_boundary`), because its arguments must serialise, and no standard-library
operation takes a closure. And a connection must not outlive the closure, because it is closed when
the closure finishes. The Scratch live check (#3518) settled the error mapping: a refused address,
a closed port and a bad certificate reject `opened` with one message, a port-25 `connect()` throws
at once, and `startTls()` against a server that does not speak TLS stalls without an error.

**Decision.**

- **One scoped closure operation.** `bynk.cloudflare.Tcp.withConnection[T](f: TlsConn ->
  Effect[T]) -> Effect[Result[T, TcpError]]` is declared as an ordinary operation, and
  `bynk_std::SCOPED_CLOSURE_OPS` names it as the only place a closure crosses a capability
  boundary. The exemption applies only to a declaration that comes from the `bynk.cloudflare`
  adapter's own file, so a capability a program declares still refuses a function (a program that
  names its capability `Tcp` and its operation `withConnection` gets nothing). A new entry needs a
  ruling: it lets a closure reach code the checker cannot see into, so what the operation hands the
  closure must itself be unable to leave it. `T` is inferred from the closure, whose parameter is
  annotated (an un-annotated lambda parameter has no expected type to infer from, as for any
  capability operation whose parameter still mentions an unbound type parameter).
- **The instance picks the connection type.** The closure's parameter is a `TlsConn` under
  `@tls(on)` (the default) and a `TcpConn` under `@tls(off)` or `@tls(starttls)`, by the same
  per-instance rewrite of an operation's signature that `Container @instances(by: K)` uses. The
  wrong annotation is an ordinary argument mismatch.
- **A connection is a record that carries a stream, with kernel methods.** `TlsConn` and `TcpConn`
  are `bynk.cloudflare` records with one `Stream[Bytes]` field, which makes them non-data: nothing
  stores, sends or encodes them (an agent `store` field is `bynk.types.stream_at_boundary`). Their
  methods are `KernelOp::TcpConn`, typed by the checker as an `InboundRequest`'s are and lowered as a
  call on the runtime object. A record literal of one is `bynk.tcp.connection_constructed`.
  `sendSecret` is on a `TlsConn` only, so a `Secret` cannot be written in the clear; `startTls` is on
  a `TcpConn` only.
- **A connection cannot leave its closure.** `T` may not contain a connection at any depth (an
  `Option`, a `Result`, a `List`, a `Map`, a record or a sum payload), nor a function, an `Effect` that
  has not run, a `Stream` or a held resource, each of which can hold one without showing it in its
  type: `bynk.tcp.connection_escapes`. `.detach()`, `.within(d)` and `.race(e)` hand an effect to the
  execution context's `waitUntil` to finish after the closure has returned, so they are refused
  wherever a connection is in lexical scope (a closure built there can capture it unseen):
  `bynk.tcp.connection_escapes`, with a note that `@timeout` is how a read is bounded. A connection
  cannot be given to another capability operation, because no operation takes one and a record that
  carries a stream is not data.
- **STARTTLS is checked against the instance.** A `@tls(starttls)` instance whose closure never calls
  `startTls()` sends in plaintext: `bynk.tcp.starttls_unused`. Calling it on a `@tls(off)` instance is
  `bynk.tcp.starttls_unsupported`, and on a `TlsConn`, which is TLS already, the same.
- **Options.** `@host` is a string literal or a `String` constant (ADR 0980 gives a constant a value
  per environment from `bynk.toml`), so no new option syntax. A *written* literal address the
  platform refuses (loopback, private, link-local, carrier-grade NAT, Cloudflare's own) is
  `bynk.tcp.disallowed_address`; a constant is not checked, so a development environment can name a
  loopback service, and production refuses it at run time. `@port` is 1 to 65535, and 25 is
  `bynk.tcp.port_25`. `@timeout` is a whole number of seconds, 10 when absent and at most 120 (a
  larger one is `bynk.capability.invalid_option` with a fix to 120); it bounds the connect and every
  read, which is how a stalled STARTTLS fails closed. `@tls(off)` needs `@cleartext("reason")`
  (`bynk.tcp.cleartext_reason` without one, or with `@cleartext` on a TLS instance), and still warns,
  `bynk.tcp.cleartext`.
- **No agents.** A `Tcp` instance reached from an agent handler, directly or through a provider's
  `given`, is `bynk.tcp.in_agent`: an open socket pins a Durable Object and bills its duration.
- **Experimental.** `bynk.cloudflare.Tcp` needs `[unstable] allow`. `TcpError` is extensible.
- **Error mapping (the runtime, next slice).** Never by message text: a synchronous throw from
  `connect()` is `Disallowed`; an asynchronous `opened` rejection is `Other(message)`, and so is a
  failed TLS handshake under `@tls(on)`; a read failing on an open connection is `Reset`; EOF before
  a frame completes is `Closed`; the instance's timer is `Timeout`; a handshake that fails or stalls
  after `startTls()` is `TlsFailed`. When `withConnection` finishes the runtime marks the connection
  closed, and any later call on it returns `Err(Closed)`.

**Consequences.** Slice 1 can be built in three pieces: this surface and its checks, the runtime and
test doubles, and the conformance fixture, guide and doctor warnings. The check cannot see an effect
that captured the connection and reaches a function that backgrounds it as an argument
(`bg(mkEffect(c))`, with no connection in `bg`'s scope); the runtime's closed flag makes it safe, not a
compile error, and a full answer is effect capture-set tracking (#5400). The scoped-operation table
is the one thing a later capability that wants a closure must change, and the rule it carries is the
condition for adding to it.

Two rules follow from what the checker can and cannot see. A type parameter in the closure's result is
refused, because a generic wrapper hands the closure on and a caller could make `T` the connection.
And `startTls()` must be called in the `withConnection` closure itself: the instance's `@tls` mode,
read from the unit's table wherever the instance was declared, is checked against the upgrades seen
there, so a helper that upgrades is refused rather than passing under `@tls(off)` or reading as
`starttls_unused`. A connection held in a record, an `Option` or a `List` counts as in scope for the
background-combinator refusal. A capability named like a variant of a sum the file leaves out
shadows it only as a call's receiver (`Refused.get(…)`); matched or constructed it is still the variant.
