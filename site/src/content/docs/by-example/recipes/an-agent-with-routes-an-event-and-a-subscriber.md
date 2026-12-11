---
title: An agent with routes, an event and a subscriber
description: "The skeleton most services need, in two contexts: state in an agent, an HTTP route that drives it, an event it raises, and another context that reacts."
tasks:
  - agent with routes
  - emit an event
  - subscribe to an event
  - react to an event in another context
  - event when a counter reaches a number
  - publisher and subscriber
sidebar:
  order: 5
---

Four pieces, in two contexts. The publishing context holds the state in an **agent**, serves a **route**
that drives it, declares an **event** and emits it when something happens. A second context
**subscribes** to the event and reacts. They are compiled together here as one project.

The publisher. The route's `:id` is the agent's key (see [read an agent's own key](/by-example/recipes/read-an-agents-own-key/));
`given Events` on the handler is what lets it emit; `exports transparent` makes the event visible to other
contexts.

```bynk,project=polls
context polls.votes

consumes bynk { Events }

exports transparent { MilestoneReached }

event MilestoneReached = {
	pollId: String,
	votes: Int,
}

agent Poll {
	key id: String

	store votes: Cell[Int] = 0

	on call vote() -> Effect[Int] given Events {
		let _ <- votes.update((v) => v + 1)
		let _ <- if votes == 100 { Events.emit(MilestoneReached { pollId: self.id, votes: votes }) } else { Effect.pure(()) }
		votes
	}
}

service api from http {
	on POST("/polls/:id/vote") (id: String) -> Effect[HttpResult[Int]] by Visitor {
		let total <- Poll(id).vote()
		Ok(total)
	}
}
```

The subscriber, in its own context. It `consumes` the publisher to see the event type, and its service
has the protocol `from Events(MilestoneReached)` with one handler, `on event`. Nothing calls it: it runs
whenever the event arrives.

```bynk,project=polls
context polls.notify

consumes polls.votes
consumes bynk { Logger }

service OnMilestone from Events(MilestoneReached) {
	on event(e: MilestoneReached) -> Effect[()] given Logger {
		Logger.info("poll \(e.pollId) reached \(e.votes) votes")
	}
}
```

Test both sides with a suite each. The publisher's raises the event on the hundredth vote and not before;
the subscriber's is handed an event directly (`OnMilestone.event(…)`) and checks what it logged.

```bynk,fragment
suite polls.votes

case "an early vote raises no event" {
	let n <- Poll("p1").vote()
	expect n == 1
	expect Events.emit never called
}

case "the hundredth vote raises the milestone event" {
	do List.range(0, 99).forEach((_) => {
		let _ <- Poll("p2").vote()
		Effect.pure(())
	})
	let n <- Poll("p2").vote()
	expect n == 100
	expect Events.emit called once
}
```

```bynk,fragment
suite polls.notify

consumes polls.votes

case "a milestone event is logged" {
	let _ <- OnMilestone.event(MilestoneReached { pollId: "p1", votes: 100 })
	expect Logger.info called once with msg == "poll p1 reached 100 votes"
}
```

- The emitting handler never learns whether, or how, a subscriber ran, and an event is delivered at least
  once: a subscriber has to cope with seeing the same event twice.
- An event is a typed record. A subscriber can narrow which emissions it receives with a structural
  pattern on its header; see [Understand events](/book/concepts/events/understand-events/).
- `Events.emit` takes the event value and infers the type; the effect is raised when the handler commits,
  not before.
- More on driving handlers from a suite: [test a handler with stubs](/by-example/recipes/test-a-handler-with-stubs/).
