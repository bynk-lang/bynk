---
level: minor
probes: ast_importers
changelog: `bynk eval` reports a handler's `HttpResult` and `QueueResult` as values, `{variant, status, …}` from the compiler's own variant table, and `trace(Cap.op)` is covered for none, several and multi-parameter calls (#3700)
---

## ADR: eval-handler-answers
title: `bynk eval` reports a handler's answer from the compiler's variant table
summary: `{variant, status, …}` for `HttpResult` and `QueueResult`, for `bynk eval` only, with the trace as the operation's parameters

**Context.** A snippet can drive a handler at the unit tier and read `trace(Cap.op)`, but an `HttpResult` or a `QueueResult` has no `Json.encode` shape, so `bynk eval` refused it with "has no wire shape to report". The VS Code notebook worked around it with a generated `match` over every variant, which duplicates the variant list and breaks silently when one is added.

**Decision.** In the eval build, a tail that is a handler's answer is reported by one test-runtime function, `__bynkEvalResult` (`testing/eval_value.ts`), from a table the emitter generates out of `HTTP_VARIANTS`: `{variant, status}` plus the fields the variant carries, a `value` as `payload` in the wire shape its type has, a raw body as text (or `bodyBase64` when it is not UTF-8), a stream as `stream: true` without being read, and a `QueueResult` as `{variant, reason?, delay?}`. The shape is for `bynk eval` only; no deployed service's wire format changes. A trace stays a list of records of the operation's parameters, which `bynk eval` already reported (#3699); what the stub returned is not added, since that would change the language-visible call-record type.

**Consequences.** A variant added to `HttpResult` is reported with no change to a client or to the runtime. Only a snippet that ends in an answer pays for the helper, which is spliced only into an eval module. Production output, grammar and checker rules are unchanged. An `HttpResult` nested in another value (`Option[HttpResult]`) is still reported without a value.
