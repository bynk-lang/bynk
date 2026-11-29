---
level: patch
probes: emit_diagnostics, diagnostic_coverage
changelog: The resolver walks a service handler, an agent handler and a provider operation body as it walks a `fn` body, so `S.C` on a sum with no variant `C` is `bynk.resolve.unknown_static_member` and `self` in a service handler is `bynk.resolve.self_outside_method`, as in a `fn` (they were `type_in_expr` and `unknown_name`); `unknown_name` and `unknown_function` in a handler stay with the checker, which knows the handler's agents, actors, consumed contexts and queue results (#4719)
---
