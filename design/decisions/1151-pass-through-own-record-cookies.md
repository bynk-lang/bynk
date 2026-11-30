# 1151 — The proxy's own cookies include every field of its cookies records

- **Status:** Accepted (v0.850.4)

**Context.** ADR `pass-through-own-cookies` (#4669) drops an upstream `Set-Cookie` named like one
of the program's `SignedCookie` sessions. That left out a cookie the program writes itself from a
record, with a typed cookie write (#3446) such as `Prefs.theme.cookie(Dark)`. Under
`@responseCookies(true)`, an upstream cookie of the same name still replaced it in the browser
(#4670).

**Decision.** This amends ADR `pass-through-own-cookies`. The owned names gain the wire name (the
field's `@name`, else its own) of every field of every handler's `cookies` record in the program.
The record is found in any unit's types, so one a commons declares counts.

- **Read and written.** These are the names a typed cookie write sets and the names the router
  reads. An upstream cookie replacing one corrupts the program's state either way, so a field
  counts whether or not the program writes it.
- **Literals.** A cookie written from a plain `Cookie { name, value }` literal, in no record, is
  not an owned name. The reference says so.

Rejected:
- **Only the fields a typed write names.** That needs every write site resolved, and a field the
  program only reads is just as exposed to an upstream's cookie.

**Consequences.**
- An upstream can't replace a cookie a `cookies` record reads, nor one a typed write sets.
- Every pass-through Worker in a program with a `cookies` record now carries these names in its
  `ownCookies`, so its `Upstream` config is longer.
