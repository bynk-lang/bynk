# 1287 — A route issues a session if anything it calls does

- **Status:** Accepted (#5740)

**Context.** ADR 1093 checks a route that issues a `SignedCookie` session for login CSRF, and found such a route by looking for `Actor.issue` in the handler's own body. That was the whole of it when a function could not name an actor. A context function can now issue (`fn startSession(id) … given Clock { User.issue(id) }`), so a route that called one planted a session with no check, and a `GET` that did lost its warning. A service of another context that answers the cookie it issued has the same shape.

**Decision A — the question is what a route reaches.** The checker records, per body, the actors it issues for and the calls it resolved: functions called or named as a value, services of other contexts, agent handlers and capability operations. A route issues if any body it can reach does. It is a whole-build answer, read off the unit's table once every unit is checked, because contexts may consume each other in any order. The Worker's check, the entry that passes it the request, the `GET` warning and the `system` driver's defaults all read the one answer.

**Decision B — when in doubt, the route is checked.** A function named as a value counts as called, and a capability provided elsewhere matches any provider of its name. A wrong match only makes a route stricter. A body outside the build (a service deployed from another project) is not seen.

**Decision C — no opt-out and no refusal.** Refusing to compile a route that issues through a function would break programs the reference tells people to write. The check is the documented behaviour, so this is a fix to it.

**Consequences.** A sign-in route that issues through a function answers `403` to a cross-site request, and to a client that sends neither `Sec-Fetch-Site` nor `Origin`. It was documented to do so already.
