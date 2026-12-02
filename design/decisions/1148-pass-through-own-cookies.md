# 1148 — An upstream's Set-Cookie never replaces one of the proxy's own cookies

- **Status:** Accepted (v0.850.1)

**Context.** ADR `pass-through-forwarding-response` (#3752 slice 4b) keeps an upstream's
`Set-Cookie` under `@responseCookies(true)`, with its `Domain` removed and its `Path` mapped onto
the mount. That puts the cookie on the proxy's own host, in the same namespace as the proxy's
own cookies. An upstream that sets one named like a `SignedCookie` actor's session replaces the
visitor's session, which can sign them out or fix their session (#4669). The upstream needn't
be hostile: `session` is a common name. The slice only documented this.

**Decision.** This amends ADR `pass-through-forwarding-response`.

- **Owned names.** The program owns every `SignedCookie` actor's cookie name (its `cookie`,
  `__Host-session` by default), across all its contexts, since Workers may share a host. A
  sum's cookie arm is one of those actors. The emitter passes the names, sorted, to each
  `Upstream` instance's config as `ownCookies`, and leaves the key out when there are none.
  There is no login-CSRF cookie to add: login CSRF is judged from `Sec-Fetch-Site` and
  `Origin`.
- **The drop.** An upstream `Set-Cookie` whose name collides with an owned one is dropped
  before it is re-scoped, and a warning is logged without its name or value. Two names collide
  when they are equal once a `__Host-` or `__Secure-` prefix is set aside, the prefix matched in
  any case and the rest exactly.
  - Setting the prefix aside is a deliberate over-approximation. A browser keeps `sid` and
    `__Host-sid` apart, but a server may read either, and the rule errs towards dropping.
  - A nameless cookie always collides: `=sid=evil`, or one with no `=`. RFC 6265bis §5.6 stores
    it with an empty name and sends it back as its bare value, so a server reads `sid=evil`.
    Browsers refuse such a value beginning `__Host-` or `__Secure-`, which leaves an unprefixed
    session exposed otherwise.
- **Prefixes.** The `__Host-` path rule matches the prefix in any case too, as RFC 6265bis
  reads it.

Rejected:
- **Comparing names case-insensitively.** Unlike a prefix, the rest of a name has no reading
  under which `SID` stands for `sid`: neither a browser nor a server confuses them, so dropping
  `SID` would protect nothing and lose an upstream's cookie.
- **Owning only the route's own actor's cookie.** A proxied route is often `by Visitor`, while
  the session it would overwrite belongs to another route's actor on the same host.

**Consequences.**
- An upstream can't replace a visitor's `SignedCookie` session through a pass-through route.
- A cookie the program writes itself from a record (typed cookie writes) isn't an owned name
  yet. The reference says so, and #4670 adds those names.
