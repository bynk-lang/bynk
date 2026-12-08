---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: `?` on `query.get(…)`, `cookies.get(…)` or `result.ok()` in an `HttpResult` handler is warned (`bynk.http.query_question_not_found`, `bynk.http.cookie_question_not_found`, `bynk.http.result_ok_question_not_found`), like `headers.get(…)?`, with a `let … else` fix for the first two
---

## ADR: request-input-question-lints
title: The `?` lint covers every raw request-input accessor, and `result.ok()?`, and not typed request records
summary: query.get, cookies.get and result.ok() under `?` in an HttpResult handler warn, as headers.get already does

**Context.** ADR 0744 warned on `headers.get("X")?` in an `HttpResult` handler, because `?` on an `Option` answers `404 NotFound` (ADR 0177), which says the URL does not exist, where a missing request input is a `400`. The same reasoning holds for the other raw request-input accessors, and a second wrong-status case is `result.ok()?`, which drops an error and then answers `404` for it. Ruling (b) of #4992 chose the accessors, not the typed records. Accepted in #5179.

**Decision.**
- **Three new non-failing warnings**, one per accessor, each naming the right status: `bynk.http.query_question_not_found` (`RequestQuery.get(…)?`), `bynk.http.cookie_question_not_found` (`RequestCookies.get(…)?`) and `bynk.http.result_ok_question_not_found` (`.ok()?` where the receiver is a `Result[_, _]`). They sit beside `bynk.http.header_question_not_found` and fire only where `?` lifts into an `HttpResult`, as that lint does.
- **The fix.** For the three `get`s, when the `?` is the whole value of an unannotated `let x = …`, a machine-applicable fix rewrites it to `let Some(x) = query.get("k") else { BadRequest("missing k") }`, as for headers. `result.ok()?` has no automatic fix: the status an error deserves is the author's to choose, so the note says to match on the `Result` and answer it.
- **Not covered, deliberately.** `bearer()` (a missing or malformed token is an authentication matter, `401`, which the actor layer owns), `clientIp()` (the platform supplies it), the `all` lists (a `List`), parsed bodies, and every other `Option`. A bare `.ok()` outside `?` is the deliberate discard of an error (ruling (a)) and is not flagged.
- **Typed request records are not covered** (option 1 of #5179's fork), so there is no `input_field_question_not_found`: an `Option` field of a typed `headers`, `query`, `cookies` or `@form` record was declared optional by the author, so a `None` there is a normal absence and `?` is a deliberate "the thing you asked for is not there". Decoding is unchanged: `null` or a missing field still decodes as `None`.

**Consequences.** No grammar, runtime or emitter change; a checker warning in `check_question`, driven by `lint_input_question`. A `GET /items?id=…` that looks an item up and answers `404` for a miss is flagged, as the header lint accepts the same cost; the note says to keep `?` for "the thing you asked for is not there". Hover, completion, semantic tokens and signature help are unchanged (no syntax, no new names).
