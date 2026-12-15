---
title: Talk to a TCP service
---
**Goal:** speak a line-oriented protocol to a service that is not an HTTP API (a Redis server, a
Memcached, an MQTT broker, an IRC server), from a Worker, and test the handler that does.

Reach for `Tcp` only when nothing better fits. HTTP is [`Fetch`](/reference/http-client/) and
[`Upstream`](/reference/bynk-capabilities/#upstream), Postgres and MySQL are
[Hyperdrive](/book/guides/effects-and-capabilities/connect-an-existing-postgres-database/), and mail
is Email Workers, never port 25.

`Tcp` is **experimental**: it carries no compatibility promise yet. Opt in in `bynk.toml`:

```toml
[unstable]
allow = ["bynk.cloudflare.Tcp"]
```

## Declare where it connects

A `Tcp` instance fixes its destination **where it is declared**, never from a request, so nothing a
request carries can steer it. Name the host and port, and take the host from an
[`env(…)` constant](/reference/constants/#values-that-differ-per-environment) so each environment
can have its own:

```bynk,fragment
context shop.cache

consumes bynk.cloudflare { Tcp, TcpError, TlsConn }

const CACHE_HOST: String = env(CACHE_HOST)

capability Cache = Tcp @host(CACHE_HOST) @port(6379) @tls(on) @timeout(2.seconds)
```

`@tls(on)` is the default: TLS from the first byte. `@timeout` bounds the connect and **every read**,
and is 10 seconds when you write none (at most 120). An instance has no binding and nothing to
create, so there is nothing for `bynk deploy` to set up.

## Run a closure on a connection

`withConnection` is the only way to open one. It connects, runs your closure with the connection,
and closes it when the closure finishes. The closure's parameter is annotated, `TlsConn` here:

```bynk,fragment
service api from http {
	on GET("/ping") () -> Effect[HttpResult[String]] by Visitor given Cache {
		let reply <- Cache.withConnection((c: TlsConn) => {
			let sent <- c.send(Bytes.fromUtf8("PING\r\n"))
			c.readLine()
		})
		match reply {
			Ok(Ok(line)) => Ok(line)
			_ => Ok("unavailable")
		}
	}
}
```

The answer has two layers: the outer `Result` is the connection (did it open?), and the inner one is
what your closure returned. `readLine`, `readExactly`, `readUntil` and `readAll` read **framed**
over a buffer, so a reply split across chunks reads whole, and a read never swallows the start of
the next one.

A connection **cannot leave its closure**: it is closed when the closure finishes, so the closure's
result may not hold one (`bynk.tcp.connection_escapes`), and `detach`, `within` and `race` are
refused wherever a connection is in scope. Read what you need inside the closure and return that.

An effect or function is not passed to a function that could keep it while a connection is in scope
(`bynk.tcp.scoped_effect_passed`): one built there may have captured the connection, and the function
it is passed to could run it after the closure has finished. A helper that only applies its argument,
such as a `retry(3, () => c.readLine())` that calls it and passes it on to itself, is accepted, and so
is a chain of helpers that only apply it, as long as they are declared in the same file. A helper that
stores it, detaches it, or hands it to a function that does (or one in another file) is refused: pass the connection
itself to the helper instead, or inline what it does. A value bound before the closure began can
still be passed. See [the capabilities reference](/reference/bynk-capabilities/) for the full rule.

## Handle what can go wrong

`TcpError` says only what the runtime can tell. Cloudflare reports a connect that fails with one
message whatever the cause (a closed port, a refused address, a certificate that does not verify),
so those are `Other(message)`; never `match` on the text. `Timeout` is your `@timeout`, `Closed` the
peer ending the stream before a frame was complete, `Reset` a read failing on an open connection,
and `Disallowed` a destination the platform refuses at once. The type is extensible, so a `match`
needs a wildcard.

A server that does not speak TLS gives Cloudflare nothing to report: the connection stalls. That is
why every read has a timeout, and why a failure after `startTls()` is a `TlsFailed` and never a
silent downgrade.

## Upgrade a plaintext connection

Some protocols start in plaintext and upgrade (SMTP submission, IMAP). Declare the instance
`@tls(starttls)`: its closure gets a `TcpConn`, and calling `startTls()` gives the `TlsConn`:

```bynk,fragment
capability Mail = Tcp @host(MAIL_HOST) @port(587) @tls(starttls)
```

Check the server's reply to its STARTTLS offer before you call `startTls()`, so a server that does
not offer it fails the call and does not fall back to plaintext. Call it in the closure itself,
where the compiler can see it: an instance declared `starttls` whose closure never calls it is
`bynk.tcp.starttls_unused`. A plaintext instance (`@tls(off)`) needs `@cleartext("reason")`, and
still warns.

## Test it

A test can stub `withConnection` as it stubs any capability operation, which exercises the handler's
branches (the reply, the failure) without a socket:

```bynk,fragment
suite shop.cache {
	case "pings" {
		stub Cache.withConnection(_) returns Ok(Ok("+PONG"))
		let r <- api.GET("/ping") by Visitor
		expect r is Ok("+PONG")
	}
}
```

That stub never runs the closure. To test what the closure does with the connection, script the peer
instead with `connects`, and the closure runs on the real connection over it:

```bynk,fragment
suite shop.cache {
	case "a ping is written and its reply read" {
		stub Cache.withConnection(_) connects {
			write "PING\r\n"
			read "+PONG\r\n"
			close
		}
		let r <- api.GET("/ping") by Visitor
		expect r is Ok("+PONG")
	}
}
```

See [Script a TCP connection](/book/guides/testing/write-tests/#script-a-tcp-connection-with-connects)
for the steps, including `reset`, `close` and `hang` to test `Reset`, `Closed` and `Timeout`. Under
[`bynk dev`](/reference/tooling/bynk-cli/#outbound-tcp-under-bynk-dev) the real connection runs, so a
local service can stand in for the real one.

## Limits to know

- Each `connect()` counts as a **subrequest**.
- Outbound TCP leaves from addresses that are not Cloudflare's published ranges and does not use
  Dedicated CDN Egress IPs, so a service that allow-lists source addresses cannot be given a stable
  one this way.
- Port 25, and the platform's own and private addresses, are refused. The compiler refuses a written
  one; a constant is found out when it runs.
- An agent cannot reach a `Tcp` instance (`bynk.tcp.in_agent`): an open socket pins a Durable
  Object in memory and bills its duration.
- Certificate verification, client certificates and custom CAs are not promised.

See the [`Tcp` reference](/reference/bynk-capabilities/#outbound-tcp-tcp) for the full list of
methods and options.
