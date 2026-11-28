---
level: minor
probes: emit_diagnostics, ast_importers, diagnostic_coverage, explained_codes
changelog: An `ApiKey` actor may be a member of an HTTP actor sum, several of them when their prefixes differ, each arm skipped without a lookup for a key of another prefix; a `system` test names the member a bad key is for, `by Forged(Client)`, `by Malformed(Client)`, and `bynk openapi` lists each `ApiKey` member as an alternative (experimental, under `bynk.actor.ApiKey`)
---

## ADR: api-key-sums
title: `ApiKey` actors as members of an HTTP actor sum, told apart by prefix
summary: Slice 4 of the API keys track: an `ApiKey` member's arm, the prefix rule that lets several share a sum, how a key is kept from the token arms, what a refused key and a store fault do, the member-named test principals, and the OpenAPI alternative

**Context.** Slices 1 to 3 of the API keys track (`design/tracks/api-keys.md`, spine #3939) ship the `ApiKey` scheme alone on a route (ADR blocks `api-key-mint`, `api-key-test-and-deploy`, `api-key-list-and-revoke`, `api-key-expiry-and-rotation`). A sum member was `bynk.actor.scheme_not_admissible`. The track rules (§16 Q8) that an `ApiKey` actor may be a sum member, in the wrapper that already awaits each member in order (ADR 0991 A), and that several may share a sum when their prefixes differ. Slice 4 does that.

**Decision A — the arm.** An `ApiKey` member's arm runs the single-actor seam (§8) in the sum's order.
- It is the same code as the single-actor seam, run in its own async scope. Each refusal leaves the arm unresolved and the next is tried.
- The parse checks the prefix before anything else is computed, so a key without the member's prefix is skipped **with no digest and no lookup**.
- An admitted key is touched as on a single-actor route (ADR block `api-key-expiry-and-rotation`, Decision C).
- The arm binds the identity only. A second binder is `bynk.types.pattern_arity`, as on any arm but `Bearer` and `Oidc` (ADR 1029 B).

**Decision B — peers by prefix.** `ApiKey` peers in a sum are exempt from `bynk.actor.duplicate_sum_scheme`.
- A prefix is `[a-z][a-z0-9]{1,15}` and carries no `_`, so the parsed prefix matches exactly, and no prefix of one actor can open another's key.
- Two `ApiKey` actors of one context with one prefix are already `bynk.actor.api_key_prefix_shared`, the one root cause of two unreachable peers. So a sum of them gets no second error: the sum check exempts every `ApiKey` peer, and the negative fixture pins `api_key_prefix_shared` alone.

**Decision C — a key never reaches a token arm.** A `Bearer` or `Oidc` arm reads `Authorization`. In a sum with an `ApiKey` member that reads `Authorization`, such an arm skips a credential starting `Bearer <prefix>_` for each such member.
- The guard is in the token arm, so it holds **whatever the declared order**, and a key is never handed to a JWT verifier.
- A JWT never starts with `<prefix>_`, so no token is lost.
- An `ApiKey` member that reads its own `header` adds no guard.

**Decision D — a refused key, and a store fault.**
- A refused key leaves the request to the later members, as any refused credential does in a sum. A later cookie arm may resolve it, and a sum ending in `Visitor` admits it as `Visitor`. When none resolves it, it is the sum's one `401`.
- The refusal is not observable beyond what a single-actor route already shows: no distinct status, header or body, and the same store work (a revoked key is one compare against the dummy digest, as an unknown key is). The seam test pins that a revoked `acme_` key beside a valid session cookie resolves as the cookie's actor, and that a revoked key alone is the byte-identical `401` of a never-minted one.
- A key-store fault is not a refusal: the store call is awaited with no `catch`. So it faults the request (`500`), or answers `503` with `Retry-After: 1` for `AgentBusy`, and never reaches a later arm or `Visitor` (§8).
- Every member's header is hidden from the handler whichever arm resolves (ADR 0899's sum rule). `consumed_credential_headers` lists each `ApiKey` member's header.
- The challenge of each `ApiKey` member joins the `401`'s `WWW-Authenticate` in the sum's order: `Bearer` for the default form, else `Bynk-ApiKey` with its header.
- `bynk.actor.api_key_unlimited` warns on a sum route with an `ApiKey` member and no `clientIp` limit, naming the first such member.

**Decision E — testing.**
- At `system`, `by Client("acct-1")` on a sum route mints a real key for the member into the in-process store, as on a single-actor route.
- The bad-credential principals name the member (#4385): `by Malformed(Client)`, `by Unknown(Client)` (a key number its store never held), `by Forged(Client)`, and, for a member with a `ttl`, `by Expired(Client)`. Each sends a bad key of that member's prefix in its header.
- A bare principal reaches the one member that can refuse it. With more than one it is `bynk.test.bad_principal_needs_arm`.
- `by Revoked` is not offered at an `ApiKey` member of a sum (§10).
- On a sum the driver does not count the key store's comparisons. The Node seam test pins them by raw request: no lookup for another prefix, one record compare in the member's own store only.
- `bynk test --against` refuses acting as an `ApiKey` member, and driving its refusals, as it does on a single-actor route (`bynk.test.remote_unsupported_api_key`).

**Decision F — OpenAPI.** `sum_security` lists an `ApiKey` member as one more alternative.
- For the default form it is an `http` `bearer` scheme whose `bearerFormat` is `<prefix>_…`.
- With `header` it is an `apiKey` `in: header` named after the header.
- The same scheme is what slice 5 documents on a single-actor route.

**Consequences.** One route can take a customer's API key, a partner's token and a browser's session, and a service can issue two kinds of key from one context. OpenAPI and the client for a single-actor route, and the guide, are slice 5.
