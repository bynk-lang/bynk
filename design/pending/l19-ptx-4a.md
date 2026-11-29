---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: `Upstream.forward` now sends the request's end-to-end headers. It strips the hop-by-hop ones and the names `Connection` lists, `host`, `content-length`, `expect`, `proxy-authorization`, `cf-*`, a client's `x-forwarded-*`, `forwarded`, `x-real-ip` and the other client-address headers an upstream may trust (`true-client-ip`, `x-client-ip`, `x-cluster-client-ip`, `client-ip`, `fastly-client-ip`, `x-originating-ip`, `x-remote-ip`, `x-remote-addr`), `traceparent` and `tracestate`, and `authorization` and `cookie` unless the instance names them in `@forwardHeaders`. It replaces the forwarding headers with its own: `X-Forwarded-For` from the platform's report of the client's address (off with `@forwardedFor(false)`), `X-Forwarded-Proto` and `X-Forwarded-Host`. `@propagateTrace(true)` sends the current trace. A pass-through route's body streams under its `maxBody` (1 MiB unless `@limit` raises it): a declared or actual overrun is `413` and nothing more is sent, and a declared length reaches the upstream unchanged. An instance that forwards a credential the route's actor consumes is `bynk.http.forward_consumed_credential`. A suite's `ANY` address takes a trailing `RequestQuery` and `Stream[Bytes]` body; experimental
---

## ADR: pass-through-forwarding-request
title: A pass-through route forwards the request's end-to-end headers, never its credentials or forwarding headers unasked, and streams its body under the route's cap
summary: D14's request rows, D15's body, and D18, the request side of slice 4 of the pass-through track; relates to ADR `pass-through-router` and ADR `pass-through-test-double`

**Context.** Slice 3 (ADR `pass-through-router`, ADR `pass-through-test-double`) built the
pass-through route and `Upstream.forward`, and forwarded no inbound header, so an upstream got
no `Accept`, `If-None-Match` or `Range`. The track (`design/tracks/pass-through-http.md`, spine
#3752) decides the forwarding policy in D14, the body in D15 and tracing in D18. The
coordinator split slice 4 in two: this increment is the request side, and slice 4b the response
side (D16, the `Set-Cookie` and `Cache-Control` rules) with the live scripts S1–S7.

**Decision.** This records D14's request rows, D15 and D18.

- **A deny list (D14).** `forward` sends every end-to-end header the handler sees.
  - Always stripped: the hop-by-hop ones and every name `Connection` lists; `host`,
    `content-length` and `expect`, which the platform sets; `proxy-authorization`; `cf-*`;
    `x-forwarded-*`, `forwarded` and `x-real-ip`; the other client-address headers an upstream
    may trust (`true-client-ip`, Cloudflare Enterprise's, and `x-client-ip`,
    `x-cluster-client-ip`, `client-ip`, `fastly-client-ip`, `x-originating-ip`, `x-remote-ip`,
    `x-remote-addr`), since a visitor can set any of them; `traceparent` and `tracestate`.
  - Stripped unless the instance's `@forwardHeaders` names them: `authorization` and
    `cookie`. That option accepts nothing else.
  - Names are compared in lower case, after trimming, so `Connection: X-Hop ,  x-OTHER`
    strips `x-hop` and `x-other`.
- **The consumed credential.** It is hidden from the handler's view, which is what `forward`
  reads, so it is never forwarded. An instance that names it in `@forwardHeaders`, given to a
  route whose actor consumes it, is `bynk.http.forward_consumed_credential`. That covers a lone
  `Bearer`, `Oidc` or `ApiKey` actor, and any member of an actor sum.
- **The forwarding headers are ours.** A client's values are dropped, never appended to.
  - `X-Forwarded-For` is the address the platform reports, from a header a client can't set:
    `CF-Connecting-IP` on Workers. Where the platform reports none it is left out.
    `@forwardedFor(false)` turns it off.
  - `X-Forwarded-Proto` and `X-Forwarded-Host` are the scheme and host the client used.
- **Tracing (D18).** A client's `traceparent` is never forwarded. `@propagateTrace(true)` sends
  the current trace with a fresh span id, and nothing outside a trace.
- **The body (D15).** An `ANY` route's effective `maxBody` is its `@limit`, the service's
  `limits { }`, or 1 MiB. `@limit` is accepted on an `ANY` route.
  - A declared `Content-Length` over the cap is `BodyTooLarge` before anything is sent.
  - A body that runs past the cap aborts the exchange with `BodyTooLarge`.
  - Either way the router answers the route's `413` `PayloadTooLarge`, rendered by
    `on rejected`. The handler never sees an `Err`, and neither the response nor the error
    carries a header value.
  - A declared length within the cap reaches the upstream unchanged (`FixedLengthStream` on
    Workers); otherwise the body is chunked.
- **Options.** Capability options gain a `Bool` kind, a literal or a `Bool` constant, for
  `@forwardedFor` and `@propagateTrace`.
- **Suites.** An `ANY` address takes, after the route's parameters and each at most once, a
  `RequestHeaders`, a `RequestQuery` and a `Stream[Bytes]` body (not on `GET` or `HEAD`). The
  double reads the client's address from `cf-connecting-ip`, as a Worker does.

Rejected:
- **An allow list of forwarded headers.** The benign set is open (client hints, `sec-fetch-*`,
  new `accept-*` forms), and a proxy that silently drops one breaks negotiation or caching.
  This is the track's own rejection.
- **Taking `X-Forwarded-For` from the request** when the platform reports no address. A
  client can send any value.
- **Answering a declared over-cap body `413` before the handler runs.** A handler may answer
  locally without forwarding (a redirect), and the cap belongs to what is forwarded.

**Consequences.**
- An upstream now gets content negotiation and validators (`Accept`, `If-None-Match`,
  `Range`). Slice 4b's response rules (D16, the `Set-Cookie` and `Cache-Control` rows) come next.
- Workers consumes a client's `Connection` header before the Worker runs, so the names it lists
  pass there as end-to-end headers. The runtime strips them wherever the header is visible, and
  what the edge does is live check S3.
- On Node and in the bundle, no address is known, so no `X-Forwarded-For` is sent.
