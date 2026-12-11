---
level: patch
changelog: Design record for outbound TCP sockets (`Tcp`, `withConnection`, `TlsConn`), with local `wrangler dev` probe findings (refs #3518)
---

## ADR: tcp-outbound-surface
title: Outbound TCP sockets are a declared-destination `Tcp` capability used through `withConnection`
summary: The outbound surface settled for #3518 slice 0, with the local workerd probe findings and the open deployed-probe questions

**Context.** Cloudflare Workers can open outbound TCP sockets with `connect()` from
`cloudflare:sockets`, but Bynk has no surface for it (the Postgres and MySQL adapters use it
internally). Proposed in #3518 and accepted by the maintainer with all eleven recommendations of
its section 9 on 11 December 2026. This record fixes the **outbound** surface only. Inbound
(`from tcp`, the Connect handler) is split off into #5369 and parked until Cloudflare ships direct
inbound TCP. Nothing here is implemented yet: slice 1 builds it, and may refine names and the
lambda form against the checker, but not the rulings below.

**Decision.**

*The instance.* `Tcp` is a capability used only through a named instance whose destination is
**declared, never passed**:
`capability Cache = Tcp @host(env("CACHE_HOST")) @port(6379) @tls(on) @timeout(2.seconds)`.
`@host` and `@port` are constants or `env(...)`. `@tls` is `on` (the default), `starttls` or
`off`. `@timeout` covers the connect and each read. Request data can never choose the host, which
removes the SSRF class in the way `Upstream`'s `@origin` does. A computed destination is deferred,
and when it arrives it takes an allow-list the compiler checks every call against. The name is
`Tcp`, with `TlsConn` and `TcpConn` as connection types; not `Socket`, and not `Connection`, which
is the held WebSocket handle.

*Scoped opening.* `Tcp.withConnection(f)` is the only way to open a connection. It runs `f` with the
connection, closes it when `f` returns or faults, and yields `Result[T, TcpError]`. There is no free
`open()`. A connection cannot be returned, stored or sent out of `f`; escaping is a compile error.

*Connection types.* `TlsConn` offers `send(Bytes)`, `sendSecret(Secret[String])`, `readLine()`,
`readExactly(n)`, `readUntil(delim)`, `readAll(max: Int)`, `stream() -> Stream[Bytes]`,
`sendStream(Stream[Bytes])` and `peer() -> Option[String]`. `TcpConn` offers the same **without
`sendSecret`**, so a `Secret` cannot be written to a plaintext connection. This is a guard rail, not
a proof: `Bytes.fromUtf8(s.reveal())` is the visible, deliberate way round, as with `Fetch`. With
`@tls(starttls)` a `TcpConn` also has `startTls() -> Effect[Result[TlsConn, TcpError]]`; the old
value is dead afterwards, and using it is a fault.

*Buffered reads.* `readLine`, `readExactly` and `readUntil` are framed over a small buffer inside
the connection, so a message split across chunks reads whole and one read never swallows the start
of the next. `readLine` and `readUntil` have a default length limit, `readAll` takes a maximum, and
every read honours `@timeout`. `stream()` is the raw route for bulk data.

*`TcpError`.* An extensible enum: `Refused`, `Timeout`, `Closed`, `Reset`, `TlsFailed`,
`Disallowed`, `LimitExceeded`, `Other`. How the runtime classifies platform failures is fixed by
the probe findings below.

*TLS and `@cleartext`.* TLS is on by default. Plaintext needs `@tls(off)` together with
`@cleartext("reason")`, a reason string as `Html.unsafe(markup, reason)` takes, and raises the
warning `bynk.tcp.cleartext`. Private-network destinations (a later slice) are plaintext-only
today and would carry a reason such as "private network". A STARTTLS downgrade must **fail
closed**: a server that does not offer STARTTLS, or a stripped reply, is an error, never a silent
plaintext fallback.

*Diagnostics* (`bynk.tcp.*`): `port_25` (a literal port 25; points at `from email` and the mail
capabilities), `disallowed_address` (a literal IP in a Cloudflare range, loopback or RFC 1918 space),
STARTTLS misuse (`@tls(starttls)` with no `startTls` call, or `startTls` on an instance not
declared that way), an escaping connection, `cleartext` (above) and `in_agent` (below). A hostname
that resolves to a refused address is caught only at run time.

*Agents.* `Tcp` is **refused in agents** (`bynk.tcp.in_agent`): an open socket pins a Durable Object
in memory and bills duration for up to 15 minutes per connection. Slice 4 may relax this after the
maintainer's Scratch check.

*Where it sits.* An HTTP(S) API is `Fetch`; proxying an origin is `Upstream`; Postgres and MySQL
are Hyperdrive; Redis, Memcached, MQTT, IRC, custom binary protocols and SMTP submission (587 and
465) are `Tcp`; sending or receiving mail is Email Workers, never port 25. No protocol codecs ship.
There is no binding and no `wrangler.toml` key for public destinations; a per-environment host is an
`env(NAME)` constant filled from `[vars]`. `connect()` does not use Dedicated CDN Egress IPs, so a
source-IP allow-list cannot be satisfied this way, and the guide says so.

*Deferred.* Computed destinations with an allow-list, VPC-network destinations (`VpcNetwork`),
long-lived duplex tunnelling, `allowHalfOpen`, client certificates and custom CAs (the platform has
no option for either), protocol helpers, and inbound.

**Local probe findings.** Probed under `wrangler dev --local` (wrangler 4.171.0, local workerd,
compatibility date 2026-06-01), on loopback, with no Cloudflare account, login or deploy. The
reproducible fixture is `design/probes/tcp-3518/` (`run.sh`; recorded output in
`probe-output.txt`). The probe ran in a sandboxed container with restricted outbound network, probably no public DNS
and no IPv6, which limits what the disallowed-destination and hostname rows show.

| Question | Observed locally |
|---|---|
| Does `connect()` reach a loopback server? | **Yes.** `127.0.0.1:port` and `{ hostname: "localhost" }` both connect and echo. `opened` resolves with `{ remoteAddress }` only (`localAddress` absent). So the `system` tier and `bynk dev` can use a real loopback server under workerd, even though production refuses loopback. |
| Refused connection | `opened` **and** `closed` both reject, with `Error: proxy request failed, cannot connect to the specified address`; the readable ends at EOF. |
| Peer reset | Bytes already sent are delivered, then a read rejects with `Error: Network connection lost.`. `closed` **resolves** (it does not reject), so `closed` is not a usable failure signal. |
| Peer closes cleanly | The read ends at EOF; a later write rejects with `TypeError: This WritableStream has been closed.` (`allowHalfOpen: false`). |
| Chunk boundaries | A server writing `hel`, `lo `, `wor`, `ld\r\n` 50 ms apart is read as exactly those four chunks, then EOF. Chunks follow the sender's writes, so framed reads are required. |
| `startTls()` mechanics | Without `secureTransport: "starttls"` it throws synchronously: ``TypeError: The `secureTransport` socket option must be set to 'starttls' for startTls to be used.`` With it, plaintext reads and writes work, and after `startTls()` the client begins a handshake: a server that logs the first bytes after `STARTTLS` (port 7006 in the fixture) sees a TLS handshake record (first bytes `22 3 1`). The original socket's `closed` resolves. |
| `startTls()` against a self-signed server | The handshake fails: `opened`, the first write and the first read on the new socket all reject with `Error: internal error; reference = <id>`. Setting `SSL_CERT_FILE` to the test certificate did not change this (a manual observation, not in the fixture). This is consistent with certificate verification but does not prove it, and the error does not say why. A local STARTTLS **success** was not reachable without a trusted CA, so the happy path stays a deployed question. |
| Disallowed destinations | **Not enforced locally.** With a real listener on `127.0.0.1:25`, `connect()` to it (and to `localhost:25`) succeeds, so port 25 is **not** refused under `wrangler dev`. `10.0.0.1`, `192.168.1.1` and `169.254.169.254` are not refused either: `opened` resolves with a `remoteAddress` and the connect then hangs. `[::1]` fails with the common `proxy request failed` message, but the container has no IPv6, so no listener could be started and that case is **inconclusive**. A closed port, `secureTransport: "on"` against a plaintext server and port 0 also give exactly that message. So locally the compile-time refusals cannot be cross-checked and the error shape of a policy refusal is unobserved. |
| Hostnames resolving to private addresses | `localtest.me`, `nip.io`, `127.0.0.1.nip.io` and `localhost.localdomain` all failed with the same message, but with no public DNS in the container this shows nothing about private resolution. Left to the deployed probes. |
| Malformed address | Synchronous `TypeError`: `Specified address is missing port.` or `Specified address could not be parsed.`; port 0 fails asynchronously with the common message. |

*What this fixes.*
- A failed connect carries one message whatever the observed cause (closed port, `secureTransport:
  "on"` against a plaintext server, port 0). The runtime therefore **cannot** tell a refusal from
  a policy block or a TLS failure at connect time. Slice 1 maps a failed connect to **`Other`**
  carrying the platform message, not to `Refused`: `Refused` would claim a cause the runtime does
  not know, including for a certificate failure under the default `@tls(on)`, and would change
  meaning for existing programs once the deployed probes separate the cases. `Other` states what is
  known and can be narrowed later (`Refused`, `Disallowed`, `TlsFailed`) without reclassifying a
  matched case. `Disallowed` is raised at compile time by the literal checks above, and at run time
  only if a deployed probe shows a distinguishable shape.
- **`opened` is not a connect-success signal.** For unreachable destinations `opened` resolved
  with a `remoteAddress` while the connect hung. The `@timeout` for the connect therefore covers
  reaching the first successful read or write, never `opened` alone.
- A read rejection is `Reset`, EOF before the frame is complete is `Closed`, a handshake failure
  after `startTls()` is `TlsFailed`, and an expired `@timeout` is `Timeout`. Failure is read from
  the stream operations, never from `closed`.
- Loopback works locally, so `system` and `bynk dev` use a real loopback server, and the workerd
  conformance fixture covers connect, framed reads across chunk boundaries, a closed port, reset and
  EOF. Port 25 and private ranges cannot be exercised locally, so `port_25` and
  `disallowed_address` are tested at compile time only. The `startTls` success case is skipped there, and the fixture says so.
- The test doubles' scripted connection models `Reset` and `Closed` as distinct outcomes, matching
  the observed shapes.

**Deployed-probe questions** (for the maintainer's Scratch live check; agents do not run them):
1. **TLS verification.** With `secureTransport: "on"`, and after `startTls()`, are the server's
   certificate chain and hostname verified, and against which roots? Does a self-signed, an
   expired and a wrong-hostname certificate each fail, and with what error? Is SNI sent? Does a
   STARTTLS success against a trusted certificate work end to end?
2. **Error shapes.** Is a refused port, a disallowed address, a private-resolving hostname, port 25
   and a TLS failure distinguishable in production, and by what? Which of these throw
   synchronously from `connect()`?
3. **Private resolution.** Is a public hostname whose A record is RFC 1918, loopback, link-local or
   inside a Cloudflare range refused, and is the literal `10.x` case refused the way the local run
   did not?
4. **Socket billing.** What does a socket cost in a Worker (CPU, wall time, duration), does
   `connect()` count towards the subrequest limit, and what does an idle open socket in a Durable
   Object bill over the 15-minute ceiling?
5. **Limits.** Maximum data per socket, idle timeout, maximum lifetime, number of sockets beyond
   the six-connection limit, which ports besides 25 are refused, and any per-account destination
   limits.
6. **Connection-limit behaviour.** What happens when a seventh `connect()` starts while six are
   being set up: queueing, or an error?
7. **STARTTLS failure.** What does `startTls()` do when the server refuses or sends a non-TLS
   reply, and how does the original socket behave?
8. **Reserved `connect` name.** Can a Bynk-emitted Worker expose an RPC method named `connect`
   (relevant to #5369, not to this record)?

**Consequences.** Slice 1 can proceed on a fixed surface: the instance, `withConnection`, the two
connection types, framed reads, `startTls`, `TcpError`, the diagnostics, unit and integration
doubles, and the experimental flag. The runtime cannot promise a precise `Disallowed` or
`TlsFailed` on connect until the deployed probes land, and the guide must say so. Certificate
verification, client certificates and custom CAs are not promised. Agents cannot use `Tcp` yet.
Slice 2 adds the workerd fixture, `bynk dev` notes, the guide and the reference; slice 3 the
manifest checks, `bynk doctor` warnings and `@cleartext` reasons.
