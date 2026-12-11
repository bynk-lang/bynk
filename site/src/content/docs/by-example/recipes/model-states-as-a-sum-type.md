---
title: Model states as a sum type, not Option fields
description: Give each state exactly the data it has, and make a match say what happens in every one.
tasks:
  - states as a sum type
  - enum with data
  - tagged union
  - model a lifecycle
  - status field
  - discriminated union
sidebar:
  order: 8
---

When a thing moves through states (queued, running, done, failed), the TypeScript habit is one record with
a `status` string and a handful of optional fields. Each field then says only "present or not", and nothing
says which combinations are real. A **sum type** names the states and gives each one exactly its own data,
so a state with the wrong data cannot be written, and a `match` has to handle every state.

```bynk
commons shop.jobs

type Job =
	| Queued
	| Running(startedAt: Instant)
	| Done(finishedAt: Instant, result: String)
	| Failed(reason: String)

fn label(job: Job) -> String {
	match job {
		Queued => "waiting",
		Running(_) => "in progress",
		Done(_, result) => "finished: \(result)",
		Failed(reason) => "failed: \(reason)",
	}
}

fn start(job: Job, at: Instant) -> Job {
	match job {
		Queued => Running(at),
		other => other,
	}
}

fn isFinished(job: Job) -> Bool {
	job is Done(_, _) || job is Failed(_)
}
```

The shape it replaces compiles, but it can say things that are not true (a `Done` job with no result, a
`Queued` one with a `reason`):

```bynk
commons shop.jobs2

type JobRecord = {
	status: String,
	startedAt: Option[Instant],
	finishedAt: Option[Instant],
	result: Option[String],
	reason: Option[String],
}
```

- Add a state by adding a variant: every `match` that does not have a catch-all arm is then a compile error
  until it handles the new one.
- `Option` is still right for a value that is truly optional, not for one that is unfinished. See
  [absence versus failure](/by-example/recipes/absence-versus-failure/).
- A sum type can be an agent's stored state (`store state: Cell[Job] = Queued`); see
  [model lifecycle state as a sum type](/book/guides/type-system/model-lifecycle-state-as-a-sum-type/).
