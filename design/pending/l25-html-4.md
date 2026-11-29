---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: `Page(html)` answers 200 and `PageError(status, html)` answers a 4xx or 5xx with a page, both as `text/html; charset=utf-8`, from an `HttpResult`. The body must be an `Html`: a `String` or `Bytes` is `bynk.types.argument_mismatch`, so a page's markup has been checked before it is sent, and a `PageError` whose status is not an `ErrorStatus` name is `bynk.http.page_error_status`. A page gets the router's frame and referrer headers as any `text/html` answer does, a `GET` page carries a weak `ETag` as `Raw` does, and a page with no `@cache` is not shared-cacheable. Experimental, behind `bynk.html.typed`
---

## ADR: typed-html-page
title: `Page` and `PageError` are `Raw` and `RawError` with the body type fixed to `Html` and the content type fixed to `text/html`
summary: How slice 4 of typed HTML answers a page from an `HttpResult`, what it shares with `Raw`, and the points where it settles what the track leaves open

**Context.** The typed-HTML track (`design/tracks/typed-html.md`, spine #3927) wants a handler to answer a page without the author writing a content type or turning markup into bytes. Slices 1 to 3 made `Html`, `Href` and the `html"…"` literal. This slice is the response side.

**Decision A — two new `HttpResult` variants.** `Page(html: Html)` answers 200 and `PageError(status: ErrorStatus, html: Html)` answers the given 4xx or 5xx, both `text/html; charset=utf-8`. They are rows of the built-in sum like `Raw` and `RawError`, so a user's own variant named `Page` keeps compiling (a bare name resolves by the expected type) and a `match` over an `HttpResult` still needs a wildcard (ADR 1078). The body's type is the whole point: `Html` converts from nothing, so `Page("<p>x</p>")` is `bynk.types.argument_mismatch`, and a `Forwarded` response, which is opaque, cannot become a page.

**Decision B — parity with `Raw` for caching, no policy of its own.** A page on a `GET` route carries the weak `ETag` a `Raw` body does, within the same size bound, and none on any other method, and a `PageError` carries none. Neither sets `Cache-Control`. A route's `@cache` is the only way a response becomes cacheable, as for every body type, and `scope: public` on a route guarded by a credentialed actor is already `bynk.http.cache_public_authenticated` whatever the body is. A credentialed route's response is `private` by default and an `EdgeCache` context's is `no-store`, from the layers that already do so. A test pins that a page without `@cache` is not shared-cacheable.

**Decision C — its own diagnostic for a status that is not an error.** `PageError(200, …)` and `PageError(NoContent, …)` (a name that is not a 4xx or 5xx) are `bynk.http.page_error_status`, with its own explanation, not a reuse of the `RawError` code, so a message and a fix can name `PageError`. The status resolves at compile time, as `RawError`'s does.

**Decision D — a client sees text.** The typed client returns a page's body as text, as for `Raw` (ADR 0850), and the OpenAPI document lists a page as `text/html` with a string schema.

**Decision E — gated.** `Page` and `PageError` are gated by `bynk.html.typed` through the same built-in table as the rest of the track, so a project that has not opted in is refused at the call with `bynk.stability.experimental`.

**Consequences.** A new answer shape for `HttpResult`, so a `match` that listed every variant must add the two, and the runtime's `httpresult.ts` and `http.ts` gain two rows. Nothing else changes for a program that does not use them.
