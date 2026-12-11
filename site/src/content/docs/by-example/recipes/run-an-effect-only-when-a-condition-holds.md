---
title: Run an effect only when a condition holds
description: Do something with a capability on one branch, and nothing on the other.
tasks:
  - conditional effect
  - run an effect only if
  - if without else
  - log only when
  - do something only when a condition is true
sidebar:
  order: 2
---

An `if` is an expression: both branches give a value, and a value is not a statement. So
`if verbose { do Logger.info("hi") }` on its own line is refused (`bynk.parse.bare_expression_statement`),
and a one-armed `if` has no `else` to give the other branch's value.

```bynk,fail=bynk.parse.bare_expression_statement
context monitor.quiet

consumes bynk { Logger }

service checks from cron {
	on schedule("0 * * * *") (at: Instant) -> Effect[Result[(), String]] given Logger {
		let verbose = true
		if verbose { do Logger.info("run started") }
		Ok(())
	}
}
```

Make the other branch an effect that does nothing, `Effect.pure(())`, and bind the whole `if` with
`let _ <-` (or run it with `do`). Each branch is an effect of the same type, so you can also choose
between two real effects.

```bynk
context monitor.quiet

consumes bynk { Logger }

service checks from cron {
	on schedule("0 * * * *") (at: Instant) -> Effect[Result[(), String]] given Logger {
		let verbose = true
		let failures = 3
		let _ <- if verbose { Logger.info("run started") } else { Effect.pure(()) }
		do if failures > 0 { Logger.warn("\(failures) probes failed") } else { Logger.info("all probes passed") }
		Ok(())
	}
}
```

- `<-` runs an effect and binds its result; `=` binds a value without running anything. `let _ = if … { Logger.info(…) }`
  would build the effect and throw it away, and the log line would never be written.
- `Effect.pure(())` is the effect that does nothing and gives `()`.
- To run an effect for each item of a list, see `List.forEach`; to stop early with a failure, return
  `Err(…)` from the handler.
