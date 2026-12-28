---
level: minor
surface: experimental
probes: emit_diagnostics, ast_importers, diagnostic_coverage, explained_codes
changelog: A webhook actor can name the request headers its handlers read, `envelope event: String = Header("X-GitHub-Event")`, and several handlers can share one route, chosen by those headers after the signature is verified. Experimental, behind `bynk.actor.envelope` (#918)
---

## ADR: envelope-ships-on-signature-actors-behind-one-gate
title: The envelope clause ships on `Signature` actors, with route discrimination, behind one gate
summary: `bynk.actor.envelope` covers the clause, the newline separator and handlers chosen by header; other schemes wait

**Context.** ADRs 1204, 1205 and 1207 to 1210 settled the envelope clause and handlers told apart by it.
Building slices S5 and S6 left a few questions those records do not answer.

**Decision.**

- **One gate**, `bynk.actor.envelope`, admits the clause, a new line between an actor's entries, and a
  discriminator. The first is of little use without the last, so they are promoted together.
- **`Signature` actors only.** `bynk.actor.envelope_scheme_unsupported` refuses another scheme, so the
  `envelope_http_only` code of ADR 1205 is not needed: a `Signature` actor is already HTTP only. A
  token's handler reads headers through a typed `headers` record. Allowing more schemes later adds, and
  breaks nothing.
- **The clauses declare a record**, `<Actor>Envelope`, whose fields carry `@name`. Its decoding, its refusals and
  the value a test writes are then the ones a typed `headers` record already has.
- **An actor with an envelope is not a member of a sum.** What the binder of a sum reads depends on the arm, and
  no program has asked for it.
- **The body limit of a shared route is the largest of its handlers'.** The signature covers the whole body, so it is
  read before a handler can be chosen. A handler that takes no body counts as the default limit, so the read
  is always bounded.
- **`@rateLimit` goes on the last handler of a shared route**, where it counts the route. A limiter is asked before the
  request is read, so it cannot count one kind of event.
- **`bynk openapi` and the generated client leave a shared route out**, with a warning.
- **At `system` a case's `by` picks the handler it is typed against, and the headers pick the one that runs**, so
  a case can send a spoofed event.
- **`bynk fmt` writes one entry to a line only for an actor with an envelope.** ADR 1204 had it do so for every
  actor, which would rewrite actors in projects that never opted in.

**Consequences.** No existing program changes: what it compiles to is byte for byte the same. The signature does
not cover the headers, so a field chooses a handler and recognises an honest repeat, and proves nothing about the
sender (ADR 1208).
