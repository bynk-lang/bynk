---
title: Share a handler step that logs or queries
---
**Goal:** factor a step that several handlers repeat (query, log the failure, answer
`500`) into one function, without passing the capability in by hand at every call.

## Declare `given` on a context function

A function in a **context** may declare `given`, after its return type. The function
uses those capabilities exactly as a handler does:

```bynk
context shop.audit

capability Logger {
	fn error(message: String) -> Effect[()]
}

provides Logger = NullLogger {
	fn error(message: String) -> Effect[()] {}
}

fn orZero(read: Result[Int, String]) -> Effect[Int] given Logger {
	match read {
		Ok(n) => Effect.pure(n),
		Err(why) => {
			let _ <- Logger.error("could not read: \(why)")
			Effect.pure(0)
		},
	}
}

service api {
	on call(n: Int) -> Effect[Int] by Caller given Logger {
		orZero(Ok(n))
	}
}
```

The function may be generic, recursive, or call other `given` functions. A lambda in
its body reaches the same capabilities.

## Declare what the callee declares

A call to a `given` function is legal only where the caller has those capabilities
in its own `given`. The rule is checked at every call, so it holds along the whole path:
`service → helper → helper`. Each signature on the path lists what it needs, so a
capability never appears in a body without appearing in the handler that reaches it.

Calling `orZero` from a handler that does not declare `Logger` is
`bynk.given.missing_for_call`. The error names the capabilities that are missing, and
the quick fix adds them to the caller's `given`.

## Call an agent from a function {#call-an-agent}

:::caution[Experimental]
This needs `[unstable] allow = ["bynk.given.agents"]` in `bynk.toml`.
:::

A step that several handlers repeat often asks an agent something first: is this person a
manager here, are there seats left? Name the agent in the function's `given`, and call it as a
handler does:

```bynk,fragment
context staff

consumes bynk { Clock }

agent Employer {
	key id: String

	store managers: Set[String]
	store checkedAt: Cell[Option[Instant]] = None

	on call isManager(person: String) -> Effect[Bool] given Clock {
		let now <- Clock.now()
		checkedAt := Some(now)
		managers.contains(person)
	}
}

fn managerOnly(employer: String, person: String) -> Effect[Result[(), String]] given Employer {
	let allowed <- Employer(employer).isManager(person)
	if allowed { Ok(()) } else { Err("only a manager can do this") }
}

service seats {
	on call(employer: String, person: String) -> Effect[Result[Int, String]] by Caller {
		let allowed <- managerOnly(employer, person)
		let _ = allowed?
		Ok(1)
	}
}
```

- `managerOnly` names `Employer`, but not `Clock`: the capabilities an agent uses are the
  agent's own.
- The handler names neither. It may call any agent of its context, so it may call a function
  that does.
- Another function that calls `managerOnly` names `Employer` too.

The function is part of the handler that calls it, not a transaction of its own. If it calls two
agents and the second fails, what the first one saved stays saved.

## Reshape an effect without `<-`

A helper that is handed an effect can reshape it and hand it back, without being
effectful itself. `e.map(f)` applies a function to the effect's value, and
`e.andThen(f)` follows it with a further effect. Both build an effect rather than run
one, so a plain function may use them, and neither changes when `e` starts:

```bynk
commons guide.reshape

fn lengthOf(e: Effect[Option[String]]) -> Effect[Int] {
	e.map((o) => o.map((s) => s.length()).getOrElse(0))
}

fn labelled(e: Effect[Int]) -> Effect[String] {
	e.andThen((n) => Effect.pure("count: \(n)"))
}

fn doubled(e: Effect[Result[Int, String]]) -> Effect[Result[Int, String]] {
	e.mapOk((n) => n * 2)
}

fn succeeded(e: Effect[Result[Int, String]]) -> Effect[Bool] {
	e.map((r) => r.isOk())
}
```

On an `Effect[Result]`, `map` and `andThen` see the whole `Result`, while `mapOk`,
`mapErr`, `flatMapOk` and `flatMapErr` act on one side of it. A `map` function that
returns an effect is an error (`bynk.types.combinator_return_mismatch`): use `andThen`.

## What stays the same

- Stubs and `expect Logger.error called …` work through the function: they apply to
  the capability, not to the call site.
- A `case` in a suite may call the function directly. It gets the target's capabilities
  as its handlers do.
- The function is not shared across contexts. To share a step between contexts, put it
  in a `commons`, which names shared capabilities such as `Logger` bare and takes an
  instance it needs as a capability parameter that every call binds (experimental; see
  [Capability parameters in a commons](/reference/capabilities/#capability-parameters)).
  Or pass the operation in as a function value (`log: (String) -> Effect[()]`) and give
  it `(m) => Logger.error(m)` from the handler.
- Only a free function that returns `Effect[T]` may declare `given`; a method cannot,
  and `Events` cannot be named (`bynk.given.fn_unsupported`). Emit events from the handler.

**See also:** [Reference — Capabilities in functions](/reference/capabilities/#capabilities-in-functions)
and [An agent in a function's `given`](/reference/capabilities/#agents-in-functions).
