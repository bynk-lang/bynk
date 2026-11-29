---
level: minor
changelog: A pass-through route's answer is rewritten for the proxy. An upstream `Location` into what the route forwarded comes back onto the route's mount (`/v1/y` is `/shop/y` for `/shop/*path` forwarding `"/v1".concat(path)`), matched on a segment boundary with its query and fragment kept; another path on the upstream's origin is made absolute, and another origin's passes unchanged. `Upstream` gains `@responseCookies(true)`, which keeps the upstream's `Set-Cookie` with its `Domain` removed and its `Path` mapped onto the mount, dropping a cookie outside the forwarded base and a `__Host-` cookie under any mount but the root. An answer to a credentialed route, to a request that forwarded `authorization` or `cookie`, or one that keeps a `Set-Cookie` is made `Cache-Control: private`, and with an `EdgeCache` a `GET` or `HEAD` answer whose `Vary` names more than `Accept-Encoding` is sent `no-store`. A suite's `ANY` address now reaches the handler with the path the pattern and its parameters make; experimental
---

## ADR: pass-through-forwarding-response
title: A pass-through answer's Location and Set-Cookie are mapped back onto the route's mount, and an answer that may belong to one visitor is never shared-cached
summary: D16, D14's Set-Cookie row and D9's Cache-Control and Vary rules, the response side of slice 4 of the pass-through track; relates to ADR `pass-through-forwarding-request`, ADR `pass-through-router` and ADR `pass-through-test-double`

**Context.** Slice 4a (ADR `pass-through-forwarding-request`) decided what `forward` sends.
What came back was passed through as sent, apart from the headers stripped from every answer.
So an upstream's redirect named the upstream's own paths, a `Location: /v1/y` from an upstream
mounted at `/shop` sending the visitor to a page the proxy doesn't serve, and an upstream that
needs its session cookie couldn't have it. The track (`design/tracks/pass-through-http.md`,
spine #3752) decides the rewriting in D16 and the cookie and cache rules in D14 and D9.

**Decision.** This records D16, D14's `Set-Cookie` row and D9's cache rules.

- **The mapping.** A route mounted at `M` that sends `B` + the rest is reversible. `M` is the
  path the visitor used up to the rest, with an empty segment never counted, so `//blog/x`
  and a parameter in the mount are as sent, and a root mount's `M` is `""`. `B` is the
  forwarded path less the rest, its trailing `/` removed. A path maps when it is `B` or starts
  with `B/`, a segment boundary, so `/v1beta` is not under `/v1`. It comes back as `M` + what
  follows `B`.
- **`Location` (D16).**
  - One on the upstream's origin that maps comes back mapped, its query and fragment kept.
  - One on the upstream's origin that doesn't map is made absolute: it names a page the proxy
    doesn't serve.
  - One on another origin passes unchanged. A redirect is never followed.
  - A mapped value that a browser would read as another host (`//host`, `/\host`) is made
    absolute instead, so the rewrite itself never makes an open redirect.
- **`Set-Cookie` (D14, D16).** It is stripped unless the instance has `@responseCookies(true)`,
  a `Bool` option, off by default.
  - A kept cookie loses its `Domain`.
  - Its `Path`, or RFC 6265's default path, is mapped. A cookie whose path doesn't map is
    dropped.
  - A `__Host-` cookie is kept only when its mapped path is `/`, under a root mount.
  - A dropped cookie logs a warning, never its value.
- **`Cache-Control` (D9).** An answer that may belong to one visitor is made `private`:
  `public`, `s-maxage` and `proxy-revalidate` are removed and `private` is added, the
  upstream's other directives kept, and `no-store` stays as sent. It applies to:
  - an answer to a credentialed route, an actor that authenticates, alone or in a sum;
  - an answer to a request that forwarded `authorization` or `cookie`;
  - an answer that keeps a `Set-Cookie`.
- **`Vary` with an `EdgeCache` (D9).** A `GET` or `HEAD` answer whose `Vary` names anything
  but `Accept-Encoding` is sent `no-store`, since the Cache API would serve one visitor's
  variant to another.
- **Where it runs.** The rewrites run in `forward`, so a suite's `Forwarded` is what the router
  passes. A forwarded answer carries which of the cookie and credential rules applied, and the
  router's pass-through response applies `private` and the `Vary` rule. A stubbed `forward`
  carries neither, so its `Set-Cookie` is stripped.
- **Suites.** An `ANY` address now builds the request path from the pattern and its arguments
  (`:name` encoded, a rest as given), so the mapping at the unit tier is the router's.

Rejected:
- **Rewriting a `Location` by prefix.** `/v1beta/x` would come back as `/shopbeta/x`.
- **Passing an unmapped same-origin `Location` relative.** It would resolve against the
  proxy and name a page the proxy doesn't serve.
- **Keeping the cookie's `Domain`, or setting the proxy's.** A host-only cookie is the
  narrowest, and the proxy's host is the only one a visitor reached.
- **A cookie allow list on the instance.** `@responseCookies` keeps the upstream's session
  whole. Narrowing it by name can come later without changing what is kept.

**Consequences.**
- An upstream behind a mount can redirect and keep a session without knowing the mount.
- A kept cookie shares the proxy's host, and so its cookie namespace: an upstream cookie named
  like the proxy's own (a `SignedCookie` actor's session, the login-CSRF cookie) replaces or
  shadows it. This increment doesn't guard against that, and the reference says so.
  `@responseCookies(true)` is for an upstream whose cookie names don't collide. Dropping such a
  cookie by name is a follow-up.
- A credentialed pass-through answer is never stored by a shared cache, whatever the upstream
  says. What the edge itself does with `private` and `Vary` is live check S4. Several
  `Set-Cookie` headers end to end is S7.
- Slice 4 is done when the maintainer records the S1–S7 results against the sandbox account.
