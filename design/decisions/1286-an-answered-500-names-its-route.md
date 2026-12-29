# 1286 — A `500` that a handler answers is logged by its declared route

- **Status:** Accepted (#5724)

**Context.** A Tail Worker sees a request's path, such as `/orders/8f3c`, and not the route that served it. A fault's log line names the route, but a handler that answers `ServerError` logged nothing, so an error monitor had to guess which paths were one failure (#5720).

**Decision.** The Worker writes one `console.error` line, `<context> <method> <route> answered 500`, for a `500` that comes from a route's handler. Only `500`: a `502`, `503` or `504` usually reports something else that is down or busy. The line leaves out the path, the query, the body and the error, as a fault's line does. It is a log line and not a reported exception, because the handler chose its answer.

**Consequences.** An upstream's `500` that a pass-through route forwards is logged too, since the client got a `500` from this route. A route that often answers `500` logs often, and `head_sampling_rate` applies to it as to any log.
