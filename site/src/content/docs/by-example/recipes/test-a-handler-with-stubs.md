---
title: Test a route, a cron handler or an event subscriber with stubs
description: Drive a handler from a suite, stub what it calls, and check what it did.
tasks:
  - test a route
  - test a cron handler
  - test an event handler
  - stub a capability
  - mock fetch
  - drive a handler from a test
  - test a route with a path parameter
sidebar:
  order: 6
---

A clean `bynk check` only proves the types. Drive each handler you changed from a **suite**: a `suite`
names the unit it tests, and each `case` addresses a service by its name, with the entry point as the
method.

| Handler | Address in a case |
|---|---|
| `on GET("/status/:name")` | `api.GET("/status/:name", "example") by Visitor`; a path parameter is passed as an argument after the path |
| `on schedule("*/5 * * * *")` | `probe.schedule("*/5 * * * *", Instant.fromEpochMillis(0))` |
| `service S from Events(E)` | `S.event(E { … })` |

The platform capabilities a unit consumes (`Fetch`, `Kv`, `Logger`, `Clock`, …) have deterministic test
doubles, so nothing reaches the network. `stub Capability.op(args) returns value` replaces one answer,
and `expect Capability.op called once with …` checks what the handler did with it. The unit under test:

```bynk
context monitor.checks

consumes bynk { Fetch, Logger, Request, Method }
consumes bynk.cloudflare { Kv }

service probe from cron {
	on schedule("*/5 * * * *") (at: Instant) -> Effect[Result[(), String]] given Fetch, Kv, Logger {
		let res <- Fetch.send(Request { method: Get, url: "https://example.com" })
		let code = match res {
			Ok(r) => r.status
			Err(_) => 0
		}
		do Kv.put("status:example", "\(code)")
		do Logger.info("checked example: \(code)")
		Ok(())
	}
}

service api from http {
	on GET("/status/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Kv {
		let stored <- Kv.get("status:\(name)")
		match stored {
			None => NotFound
			Some(s) => Ok(s)
		}
	}
}
```

And its suite. The cron case stubs `Fetch`, runs the handler, then reads what it stored through the route:

```bynk,fragment
suite monitor.checks

consumes bynk { Fetch, FetchError, Logger, Response }

case "a route with a path parameter reports an unknown name as not found" {
	let r <- api.GET("/status/:name", "nobody") by Visitor
	expect r is NotFound
}

case "a cron run records what the probe saw, and the route then serves it" {
	stub Fetch.send(_) returns Ok(Response { status: 200, headers: Map.empty(), body: "" })
	let run <- probe.schedule("*/5 * * * *", Instant.fromEpochMillis(0))
	expect run is Ok(_)
	expect Logger.info called once with msg == "checked example: 200"
	let r <- api.GET("/status/:name", "example") by Visitor
	expect r is Ok(_)
}

case "a failed probe is recorded as code 0" {
	stub Fetch.send(_) returns Err(Timeout)
	let run <- probe.schedule("*/5 * * * *", Instant.fromEpochMillis(0))
	expect run is Ok(_)
	expect Logger.info called once with msg == "checked example: 0"
}
```

- `consumes` goes **after** the `suite` header, never before it (a file starts with its `suite` line), and
  gives the suite the unit's own `consumes` as they stand, so `Fetch` needs no line of its own; add
  `consumes` only for what the unit does not bring (`FetchError`, `Response` above).
- A case that is not given a stub gets the double's default; `expect Fetch.send never called` checks a
  handler did not call out.
- State persists across the calls of one case, and starts fresh in the next: the route above sees what
  the cron run stored, and a later case sees nothing.
- To control the time, use the `Clock` double (it starts at the epoch and moves only when the case
  advances it).
- A test of an event subscriber is the same shape: `OnMilestone.event(MilestoneReached { … })`, then
  `expect` on what it did. See [an agent with routes, an event and a subscriber](/by-example/recipes/an-agent-with-routes-an-event-and-a-subscriber/).
