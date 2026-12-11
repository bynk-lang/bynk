---
title: Time an operation with Clock
description: Read the current instant, and measure how long a call took.
tasks:
  - current time
  - how long did it take
  - elapsed time
  - measure duration
  - time a request
sidebar:
  order: 4
---

`Clock` is a capability, so a handler asks for it with `given Clock` and the unit imports it with
`consumes bynk { Clock }`. `Clock.now()` is an effect that gives an `Instant`: read it before and after
the work, and subtract. An `Instant` minus an `Instant` is a `Duration`, and `toMillis()` turns that into
an `Int` to store or return.

```bynk
context monitor.timing

consumes bynk { Clock, Fetch, Logger, Request, Method }

type Probe = {
	url: String,
	status: Int,
	durationMs: Int,
}

service probes from cron {
	on schedule("*/5 * * * *") (at: Instant) -> Effect[Result[(), String]] given Clock, Fetch, Logger {
		let started <- Clock.now()
		let res <- Fetch.send(Request { method: Get, url: "https://example.com" })
		let finished <- Clock.now()
		let took = finished - started
		let status = match res {
			Ok(r) => r.status
			Err(_) => 0
		}
		let probe = Probe { url: "https://example.com", status: status, durationMs: took.toMillis() }
		do Logger.info("probe \(probe.url) took \(took)")
		Ok(())
	}
}
```

- `Clock` is not a type, and there is no `Date.now()`: the clock is injected, so a test can stub it and
  control the time.
- `Instant` has no literal and does not mix with `Int`. Do the arithmetic on `Instant` and `Duration`, and
  convert at the edge with `toMillis()` or `toEpochMillis()`.
- A `Duration` prints readably in a string: `"took \(took)"` gives `250ms` or `1m30s`.
- `at` in a cron handler is the schedule-aligned instant, which stays the same when a run starts late. Use
  it for "which run is this", and `Clock.now()` for "how long did the work take".
