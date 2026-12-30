---
level: patch
surface: stable-core
changelog: **Security:** a non-`GET` route that issues a `SignedCookie` session through something it calls (a function, another context's service, a capability or an agent) is now checked for login CSRF, as one that calls `Actor.issue` itself is. Before, moving the call out of the handler dropped the check without a word. A `GET` that issues that way now draws `bynk.actor.signed_cookie_issue_on_safe_method`. Also, on a route shared by several actors (`by who: Hook | User`), a `Signature` actor that declares a `timestamp` now refuses a request without it, as on a route of its own. Before, a captured delivery could be sent again after its `tolerance` by moving the old timestamp into the body, where the body still parsed (a `@raw` route, or a JSON number)
breaking: A sign-in route (not a `GET`) that calls `Actor.issue` through something it calls (a function, another context's service, a capability or an agent) now answers `403` to a cross-site request and to a client that sends neither `Sec-Fetch-Site` nor `Origin`, as a route that calls it directly always has. This is a security fix, and no diagnostic reports it. Browsers on the service's own origin need no change. For a sign-in from another origin, list it in the service's `cors { origins: [...], credentials: true }`. A client that is not a browser sends a listed `Origin` or `Sec-Fetch-Site: same-origin`. Also, on a route shared by several actors, a `Signature` actor that declares a `timestamp` no longer accepts a request without that header: the next actor is tried, and if none accepts it the answer is `401`. A sender that signs the body alone must also sign and send the timestamp
soundness: the reference says a non-`GET` route that issues a session is refused a cross-site request before its body runs, and the compiler left that check out when the call was in a function. It drew no warning first because the gap was itself a security fault
---

## ADR: a-route-issues-what-it-reaches
title: A route issues a session if anything it calls does
summary: The login-CSRF check follows the resolved calls of a route, not the text of its body

**Context.** ADR 1093 checks a route that issues a `SignedCookie` session for login CSRF, and found such a route by looking for `Actor.issue` in the handler's own body. That was the whole of it when a function could not name an actor. A context function can now issue (`fn startSession(id) … given Clock { User.issue(id) }`), so a route that called one planted a session with no check, and a `GET` that did lost its warning. A service of another context that answers the cookie it issued has the same shape.

**Decision A — the question is what a route reaches.** The checker records, per body, the actors it issues for and the calls it resolved: functions called or named as a value, services of other contexts, agent handlers and capability operations. A route issues if any body it can reach does. It is a whole-build answer, read off the unit's table once every unit is checked, because contexts may consume each other in any order. The Worker's check, the entry that passes it the request, the `GET` warning and the `system` driver's defaults all read the one answer.

**Decision B — when in doubt, the route is checked.** A function named as a value counts as called, and a capability provided elsewhere matches any provider of its name. A wrong match only makes a route stricter. A body outside the build (a service deployed from another project) is not seen.

**Decision C — no opt-out and no refusal.** Refusing to compile a route that issues through a function would break programs the reference tells people to write. The check is the documented behaviour, so this is a fix to it.

**Consequences.** A sign-in route that issues through a function answers `403` to a cross-site request, and to a client that sends neither `Sec-Fetch-Site` nor `Origin`. It was documented to do so already.
