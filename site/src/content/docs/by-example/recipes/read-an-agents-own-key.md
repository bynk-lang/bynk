---
title: Read an agent's own key
description: Use the key an agent is addressed by, from inside its own handlers.
tasks:
  - agent key
  - read the key of an agent
  - self key
  - which instance am i
  - id of the agent
sidebar:
  order: 3
---

An agent is a keyed object: each key has its own state, and `Counter("a")` and `Counter("b")` are two
instances. Inside the agent's handlers the key is not a bare name (as a parameter is). It is a field of
`self`, so a handler reads it as `self.<key name>`.

```bynk,fail=bynk.resolve.unknown_name
context shop.counters

agent Counter {
	key id: String

	store hits: Cell[Int] = 0

	on call hit() -> Effect[String] {
		let _ <- hits.update((h) => h + 1)
		"\(id) has been hit \(hits) times"
	}
}
```

```bynk
context shop.counters

agent Counter {
	key id: String

	store hits: Cell[Int] = 0

	on call hit() -> Effect[String] {
		let _ <- hits.update((h) => h + 1)
		"\(self.id) has been hit \(hits) times"
	}
}

service counters from http {
	on POST("/counters/:id/hit") (id: String) -> Effect[HttpResult[String]] by Visitor {
		let message <- Counter(id).hit()
		Ok(message)
	}
}
```

- The `store` fields, by contrast, are bare names: `hits` above. Only the `key` goes through `self`.
- An agent has one `key`, a single value: a `String`, an `Int` or a refined type of one (`key slug: Slug`).
  To address an instance by two things, fold them into one key (`"\(region)/\(day)"`).
- The caller supplies the key when it addresses the agent, `Counter(id)`, where `id` here is the route's
  path parameter. The handler never receives it as an argument.
