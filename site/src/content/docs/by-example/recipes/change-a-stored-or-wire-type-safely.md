---
title: Change a stored or wire type safely
description: Which changes to a record or an agent's state are safe, how to make them, and what the build checks for you.
tasks:
  - add a field
  - change a type that is already deployed
  - change a stored type
  - migrate stored data
  - backwards compatible change
  - schema change
  - add a field without breaking old data
sidebar:
  order: 9
---

A type that is stored (in an agent's `store`, or as JSON you wrote to `Kv`) or sent over the wire (a request
body, an event, a service call) outlives the code that wrote it. The safe changes are the ones every old value
still reads under.

**Add a field with a default.** An old record has no such key, and decodes to the default. This is the one
change that is safe nearly everywhere: an agent's stored record, a request body, JSON you stored yourself.

```bynk
commons uptime.status

type Status = {
	name: String,
	ok: Bool,
	code: Int,
	durationMs: Int = 0,
}

fn readStatus(text: String) -> Result[Status, String] {
	match Json.decode[Status](text) {
		Ok(status) => Ok(status),
		Err(_) => Err("stored status is corrupt"),
	}
}
```

**Rename a field with `replaces`.** Decoding accepts both names, and encoding writes the new one only, so the
rename can finish without a flag day.

```bynk
commons shop.users

type User = {
	displayName: String replaces name,
	age: Int replaces years = 18,
}
```

**An agent's `store` is checked for you.** `bynk.schema.lock` records each agent's stored shape, and
`bynk check` and `bynk build` accept a change on their own when every record already stored still reads:
adding a `store` field, adding a record field with a default anywhere inside a stored value, and adding a
sum variant. Anything else (a field removed, a field added without a default, a field that lost its default,
a retyped one) is refused with `bynk.agent.non_additive_state_change`, naming the position, and needs a
migration step.

```bynk
context shop

type Prefs = {
	theme: String,
	size: Int = 12,
}

agent Profile {
	key id: String

	store prefs: Cell[Prefs] = Prefs { theme: "light" }

	on call size() -> Effect[Int] {
		prefs.size
	}
}
```

- **What the lock does not see.** Data you serialise yourself (`Json.encode` into `Kv`, say) is outside the
  lock, so nothing refuses a change that old records cannot read: give a new field a default, and test an
  old record's JSON.
- **A rename is stricter for a response than a request.** A callee that renames a request field still
  understands an older caller, but one that renames a response field writes only the new key, which an
  older caller no longer finds. A field added *with a default* is compatible both ways: the callee ships
  first, and an older caller gets the default.
- **Roll forward, not back.** A record written by a newer build faults when an older build loads it
  (`NewerSchema`), so a deploy that added a variant that was then written cannot simply be rolled back.
- For the rename of an agent's own `store` field, see `replaces` in
  [the agent reference](/reference/agents/#rename-a-store-field).
