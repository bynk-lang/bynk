---
title: Tail Workers
---
A Tail Worker receives the trace events of the Workers that name it: one event
per invocation, carrying the outcome, the request and response status, the
`console` logs and the uncaught exceptions. A Bynk context declares one in a
`from tail` service, and `bynk.toml` says which Workers it observes.

:::note
Tail Workers are **experimental**:
add `bynk.tail` to `[unstable] allow`. They need the **Workers Paid** plan.
:::

## Handler form

```bynk,ignore
context ops.logs

consumes bynk.cloudflare { TraceEvent }

service ship from tail {
  on trace(events: List[TraceEvent]) -> Effect[()] {
    …
  }
}
```

A context declares at most one `from tail` service, with exactly one handler,
`on trace`. It takes the whole batch the platform delivers, as one
`List[TraceEvent]`, and returns `Effect[()]`: the platform ignores what a tail
handler returns. It names no actor (`by`): the platform is the only caller.
The Worker runs it under `ctx.waitUntil`, so a slow handler does not delay the
delivery. A fault in it is logged by its error type only, never thrown, and no
part of an event is logged, since an event can carry user data.

## The event

`TraceEvent` is exported by `bynk.cloudflare`, with the types it is built from.

| Field | Type | Notes |
| --- | --- | --- |
| `outcome` | `TraceOutcome` | `OutcomeOk`, `OutcomeException`, `OutcomeExceededCpu`, `OutcomeExceededMemory`, `OutcomeCanceled`, `OutcomeStreamDisconnected`, `OutcomeScriptNotFound`, and `OutcomeUnknown` for an outcome this compiler does not know |
| `scriptName` | `Option[String]` | `None` where the platform omits it (a local run) |
| `version` | `Option[String]` | the producer's version id; `None` where the platform omits it |
| `commit` | `Option[String]` | the Git commit `bynk deploy` built that version from, ending in `-dirty` when files had changes that were not committed; `None` when the run logged no fault and answered no `500` itself, for a version deployed another way, and from outside Git |
| `at` | `Option[Instant]` | the event timestamp |
| `request` | `Option[TraceRequest]` | `method` and `path` (no query) of a `fetch` event; `None` for any other |
| `status` | `Option[Int]` | the response status of a `fetch` event |
| `schedule` | `Option[TraceSchedule]` | for a run a Cron Trigger started: `cron`, the expression as it was deployed, and `at`, when the run was due, which can be some seconds into the minute the expression names; `None` for any other |
| `logs` | `List[TraceLog]` | `level`, `at`, `message` |
| `exceptions` | `List[TraceException]` | `name`, `message`, `at`, `stack` |

Decoding is lenient: an unknown outcome reads `OutcomeUnknown`, a missing
field reads `None`, and an item that is not an object still decodes. Keep
`status` beside `outcome`: a handler that returns a `500` is outcome `ok` with
status `500`, and one that throws is outcome `exception`. Only the
`authorization` and `cookie` headers are redacted by the platform, and the
query string is kept, so treat events as sensitive.

`stack` is the exception's stack as one text, or `None` where the platform sent
none. Cloudflare applies the producer's uploaded source maps before it delivers
the event, so a handler's own frame names a `.bynk` line. `bynk deploy` uploads
the maps unless you turn that off. A frame Cloudflare could not map is left as it
was, naming generated code, and a local run maps none. The text opens with the
exception's message, so it is as sensitive as the message is.

## Wiring the consumers

```toml
[deploy]
tail_consumers = ["ops.logs"]

[deploy.workers.payments]
contexts = ["shop.payment"]
tail_consumers = ["ops.logs", "foreign(\"audit-sink\")"]
```

An entry is the qualified name of a context with a `from tail` service, or
`foreign("<worker>")` for a Worker outside the build. `[deploy] tail_consumers`
applies to every Worker; a worker group's own list **replaces** it for that
Worker, and `[]` turns it off. A Worker the project's list names is an observer
and gets none itself, so a consumer never receives its own events. A named
environment sends to its own consumer (`ops-logs-staging`), and keeps a foreign
one as written.

The build writes `[[tail_consumers]] service = "<script>"` into each Worker's
`wrangler.toml`, naming a context's Worker by its script name (a group's `name`,
or the dashed context name). `bynk deploy` uploads every consumer before the
Workers that name it, since Cloudflare refuses a name that does not exist yet.

## Checks

The wiring is checked at the level of Workers, not contexts, and attributed to
`bynk.toml`:

- `bynk.tail.unknown_consumer`: an entry names no context the project declares.
- `bynk.tail.no_handler`: the context has no `from tail` service.
- `bynk.tail.self_consumer`: a Worker would consume itself, as when a group holds
  a consumer beside a context it observes.
- `bynk.tail.cycle`: two Workers each name the other, or a consumer `consumes`
  (calls) a Worker it observes, so that Worker's traced invocation reaches the
  consumer again. A `consumes` counts whether or not the code uses it.
- `bynk.tail.duplicate_service`: a group holds two `from tail` services, but a
  Worker has one `tail` export.

A `foreign("…")` consumer is not checked: Bynk cannot see its source, so a
cycle through it goes unseen.

## Deploying

Cloudflare accepts `tail_consumers` only on **Workers Paid**. A Free account's
push is refused with code 100150, which Bynk reports as
`bynk.deploy.tail_needs_paid_plan`. The plan cannot be read before the push,
so `bynk doctor` says so for any project that names consumers, and the refusal
arrives with the first Worker that names one.

## Testing

A case drives the handler by address, at every tier:

```bynk,ignore
suite ops.logs {
  consumes bynk.cloudflare { TraceEvent, TraceOutcome }
  case "a batch is handled" {
    let r <- ship.trace([TraceEvent { outcome: OutcomeOk, status: Some(500) }])
    expect r == ()
  }
}
```

Every field of `TraceEvent` but `outcome` has a default, so
`TraceEvent { outcome: OutcomeOk }` is a sample. An `as integration` case
reaches the handler in process; an `as system` case turns its events into the
platform's items and drives the Worker's real `tail()` entry. A case cannot
assert `OutcomeException` for a handler that throws: a local run reports `ok`
for it, and only production says `exception`.

## Local development

`bynk dev` runs one `wrangler dev` per context, so a consumer context started
with the rest receives its producers' events. A narrowed `--context` selection
that leaves a consumer out is warned about, and a `foreign("…")` consumer is
not started: run it yourself with `wrangler dev`.

The producer's link to its consumer is made after the producer starts, and a
request served before then is not traced: wrangler first prints the consumer as
`[not connected]` and later as `[connected]`, and an event for a request in
between is dropped, not delayed. So the first requests after `bynk dev` starts
can go untraced until wrangler reports the consumer connected.

## Not yet supported

Streaming Tail consumers (`streaming_tail_consumers`), a declarative filter,
preview consumers, stack frames as typed values and diagnostics-channel events.
