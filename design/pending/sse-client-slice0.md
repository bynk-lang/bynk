---
level: patch
changelog: Design only, no `Sse` API yet: the planned SSE client surface is recorded, with local workerd probes of how a body is chunked and cancelled
---

## ADR: sse-client-parser-surface
title: SSE is read by a pure parser over a `fetch` body in the `bynk` module, not by wrapping `EventSource`
summary: The slice 1 surface (`Sse.parse`, `Sse.events`, `Sse.data[T]`, `SseError`, 1 MiB limits), the slice 2 shape of `Sse.follow`, and what the local workerd probes found

**Provenance.** Slice 0 of the SSE client
([#3521](https://github.com/bynk-lang/bynk/issues/3521)). The proposal is the comment of
11 December 2026 on that issue, and the maintainer ruling accepted all ten of its
recommendations. Flagship was split off into
[#5374](https://github.com/bynk-lang/bynk/issues/5374) and is out of scope here. This ADR adds
no compiler or library code. The probes are under `design/probes/sse-3521/`.

**Context.** Bynk already *serves* SSE: a route returns `Streaming(Stream[SseEvent])` and the
emitted server writes `event:`, `id:`, `retry:` and `data:` lines (ADR 3918, #4394). It can read
a stream body (`Fetch.receiveStream`, ADR 0667) and proxy one (`Upstream`). It has no way to
turn a body into events. The generated TypeScript client has a parser (`__events` in
`bynk-emit/runtime/src/client/http_client.ts`), but it yields only `data` strings, has no limits, and is not
reachable from Bynk.

**Decision.**

*D1. A parser over a body, not a wrapper round `EventSource`.* The platform `EventSource`
takes no header, method or body (the probes confirm that a `headers` option is accepted and
silently ignored), so it cannot read a bearer-authenticated or `POST` API, which is how LLM
streams work. It is also callback-shaped where `Stream` is pull-shaped, and it does not exist
in the Node tier that `bynk test` runs in. A parser over `Stream[Bytes]` runs at every tier and
composes with `Fetch.receiveStream`'s timeout and redirect options and with `Upstream`.

*D2. Module functions, no capability.* These live in the `bynk` module, are pure, and need no
binding, `wrangler.toml` key or compatibility flag:

```bynk,ignore
Sse.parse(body: Stream[Bytes], limits: SseLimits = SseLimits.default) -> Stream[Result[SseEvent, SseError]]
Sse.events(r: StreamResponse, limits: SseLimits = SseLimits.default) -> Stream[Result[SseEvent, SseError]]
Sse.data[T](events: Stream[Result[SseEvent, SseError]], done: Option[String] = None) -> Stream[Result[T, SseDataError]]
```

The names are the ruling's. The exact signatures, and whether `parse` returns the `Result` form
or a bare `Stream[SseEvent]` with the error carried out of band, are settled against the
checker in slice 1; **the element type must be able to carry an `SseError`**, because a
too-large event and a cut-off body are failures the consumer must see. `Sse.parse` does no
status or header check, so it reads a body from anywhere (a test, an `Upstream`, a file).
`Sse.events` checks the status and content type first, and answers `Err(NotEventStream)`
otherwise. `Sse.data[T]` decodes each event's `data` as JSON with `T`'s boundary codec, and
passes an `SseError` through, wrapped as `SseDataError.Stream`. `SseDataError` is extensible, with
two cases: `Stream(SseError)` and `Decode(BoundaryError)` (the event's `data` was not a valid `T`).

Real streams are not one JSON type, so the ADR fixes how a consumer handles them:

- *A sentinel.* OpenAI-style streams end with `data: [DONE]`, which is not JSON. If `done` is
  `Some(s)`, an event whose `data` equals `s` ends the stream normally and is not decoded. With
  `None`, nothing is special.
- *Mixed event types.* Anthropic-style streams send `event: ping`, `message_start` and
  `content_block_delta`, each with its own JSON shape. The consumer filters on `SseEvent.event`
  first (with the ordinary stream `filter`), then decodes. Where one `T` must cover several shapes,
  `T` is a sum type. Slice 1's guide shows both.

*D3. `SseEvent` is the existing record* (`data: String`, `event: Option[String]`,
`id: Option[String]`, `retry: Option[Duration]`). A missing `event` stays `None`: the parser
does not fill in the platform's default name `message`, so a forwarding proxy sends on exactly
what it received.

*D4. `SseError` is extensible,* with these four cases:

| Case | When |
|---|---|
| `NotEventStream` | `Sse.events` saw a status other than 200, or a content type whose essence (case-insensitive, parameters ignored, as `__streamed` already compares it) is not `text/event-stream`. A `204` is also `NotEventStream` here; only `follow` (D8) treats it as a normal end |
| `TooLarge` | a line or an event exceeded its limit |
| `Truncated` | the body ended in the middle of an event |
| `Network` | the body failed while being read |

*D5. Parsing rules.* They follow the HTML event-stream format:

- The stream is UTF-8; a leading BOM is stripped.
- A line ends in CRLF, LF or CR, whichever way the chunks are cut.
- A line is `field: value`, with at most one space after the colon removed. A line with no colon
  is a field with an empty value. Field names are case-sensitive and an unknown one is ignored.
- A line starting with `:` is a comment.
- `data` lines join with `\n`. A blank line dispatches the event. An event with no `data` line is
  not dispatched (a `data:` line with an empty value is, with `data = ""`).
- An `id` containing NUL is ignored. An empty `id:` resets the last event id to empty (so no
  `Last-Event-ID` is sent). A `retry` is accepted only if it is all ASCII digits, and is read as
  milliseconds; a value too large for `Duration` is ignored, never overflowed.
- Parser state outlives dispatch. The last event id and the latest `retry` are kept, and an `id`
  or `retry` in a block with no `data` still updates them (a server often sends `retry: 5000`
  alone), though no event is dispatched. Slice 2's `follow` reads this state. A dispatched
  `SseEvent` carries `retry` only if a valid `retry` line was in its own block; the state is
  separate.
- *End of body.* The end is `Err(Truncated)` exactly when the pending event holds a `data` line,
  complete or partial: `data: b\n` with no blank line, or a final `data: b` with no line end.
  Everything else ends cleanly: no pending event, a pending event of only `id`, `event` or
  `retry` lines (their state still applies), a trailing comment (`:` or `: bye`, with or without
  its line end), or blank lines. Servers often close after a heartbeat, so a comment must never
  read as a drop, and `follow` must not spend its reconnect cap on a normal end. The generated
  client drops a pending event silently, and the probes show a consumer cannot then tell a
  finished stream from a cut-off one. Slice 1's fixtures test each of these.

*D6. Limits.* A line and an event each default to 1 MiB, configurable per call through
`SseLimits`. Exceeding either yields `Err(TooLarge)` and ends the stream, and cancels the body.
The check is made as bytes arrive, not once an event is whole, so a server that never sends a
line end cannot make a Worker buffer without bound.

*D7. Cancelling.* A consumer that stops reading (for example with `take`) cancels the body
reader. This is required, not best effort (see the probes below).

*D8. Reconnection is slice 2, and only its shape is recorded here.* `Sse.follow` is built from
`Fetch` and `Clock`, so the unit tier can drive it with a stub and an advanced clock:

```bynk,ignore
Sse.follow(Fetch, request, SseFollow { maxReconnects: 5, backoff: 1.second, giveUpAfter: 5.minutes })
```

- The cap is **mandatory**. Each reconnect is a subrequest (50 per request on Free, 1,000 on
  Paid), so there is no "forever" default.
- On a drop it waits for the larger of the server's `retry` and its own exponential, capped
  backoff, then sends the request again with `Last-Event-ID: <last id>`.
- A `204`, or reaching the cap, ends the stream normally. A non-stream or error status ends it
  with `Err`.
- Delivery is **at-least-once**: a server may resend from the last id, and one that ignores
  `Last-Event-ID` resends everything. The guide says the consumer must be idempotent.
- The request is sent again with its `Authorization` header; a redirect to another origin must
  drop it, as `Fetch` already does. Slice 2 re-checks that.

**Probe findings.** All local: `wrangler dev --local` (workerd, Wrangler 4.171.0, the repo's
pin) and a Node `http` origin. No Cloudflare account, login or deploy. Run
`design/probes/sse-3521/run.sh`.

1. **Chunking.** A `fetch` body is not event-aligned. The body arrives as the origin's
   writes, not as the events in them: one write holding three whole events arrived as one
   48-byte chunk, and one event written in two writes arrived as two chunks (`data: split`,
   then `ted0\n\n`). A chunk is therefore neither an event nor a line. A multi-byte
   character the origin wrote in two pieces, and a CR and its LF written separately, also arrived
   as separate chunks (`/bytes` in the probe). These are the cases the property test of slice 1 must
   cover: split the bytes at every boundary and require the same events.
2. **Cancelling.** `reader.cancel()` closed the origin's socket: the origin saw a close before
   its stream ended, and the origin of a Worker-to-Worker stream saw `cancel()`. A body that was
   fetched and never read or cancelled kept the connection open until the request ended, and it
   closed then. That is the behaviour the `Fetch` reference describes, and why D7 is a
   requirement.
3. **`EventSource` in workerd.** It exists, and takes `{ fetcher }`. The value must be a real
   `Fetcher` (a service binding): a plain object with a `fetch` method is refused with
   `Incorrect type for the 'fetcher' field on 'EventSourceInit'`. With a service binding it read
   the origin through the binding (the binding's Worker saw the request) and delivered the same
   events as the global `fetch` form. An `options.headers` is accepted without error and sent
   nowhere, so a caller can believe it authenticated a request that was not.
4. **The class method** is a static `EventSource.from(stream: ReadableStream)`. It builds an
   `EventSource` over any readable body, so it can read a `POST` response that carries an
   `Authorization` header, which the constructor cannot. In the probe it gave the same events as
   the constructor. It remains a push-style API with
   callbacks, so D1 stands: it does not exist in Node, and the pull-shaped `Stream` would need a
   queue between the two. Slice 1 does not use it. It is a possible slice 2 option, not a reason
   to change the plan.
5. **The generated client's parser** (`__events`), on the spec edge cases. It yields `data`
   strings only, so it never reads `id`, `event` or `retry`, and the two cases the proposal could
   not settle do not arise in it: an `id` with NUL and a `retry: 12ab` are dropped along with
   every other non-`data` field, and the event still dispatches. Every other case matched the
   spec: BOM at the start (also when cut across chunks), CR, LF and CRLF (also when cut between
   CR and LF), comments, a missing or doubled space after the colon, multi-line `data`, an event
   with no `data` not dispatching, a multi-byte character cut across chunks. Two gaps: an
   unterminated final event is dropped without any signal, and there is no size limit (an 8 MiB
   single event is accepted). Slice 1's parser must therefore be written, not wrapped, and its
   fixtures for NUL in `id` and non-digit `retry` are new ones.

**Not probed here.** Whether Cloudflare's proxy buffers or times out an idle
`text/event-stream` between a Worker and a proxied origin, and the wall-clock limit of a handler
that only reads a stream, need a *deployed* Worker. They are for the Scratch account's authorised
live-check session, and nothing in this change deploys. The questions for it:

1. Does a Worker reading a deployed SSE origin through `fetch` receive the first event before the
   origin finishes (that is, is `text/event-stream` passed through unbuffered)?
2. Does a Worker that proxies an upstream stream back out with `RawStreamed` or `Streaming` keep
   delivering events as they are written, with and without heartbeat comment lines?
3. How long can the stream stay idle, with and without a heartbeat, before the connection is
   closed, and by which side?
4. What is the longest an HTTP handler can stay alive only to read an upstream stream, and what
   does the Worker see when the limit is reached?
5. Does a client disconnecting from the Worker cancel the Worker's upstream read?
6. What chunk sizes does the Worker see from a real network origin, compared with the local
   ones recorded above?

**Consequences.** Slice 1 can be built against this surface with no new capability and no
deploy wiring. Its tests need the property test (every split point), the spec fixtures (including
the NUL and `retry` cases above), a body-cancel test, and an integration test against a local
SSE server. A Worker handler that reads a stream it does not finish must cancel it. The remaining
open items are the Scratch questions above and the exact `parse` signature (D2).
