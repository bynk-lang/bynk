# 1210 — A discriminated route must end in an author-written unrefined arm, so an unmatched event is never a 4xx

- **Status:** Accepted (v0.885.1)

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D12 and answer 6, maintainer's ruling of 2 December 2026.
- **Relates:** the discrimination and disjointness ADRs of this batch, `bynk.actor.unreachable_sum_arm` (the must-come-last rule it reuses).

**Context.** An event no handler claims must never be a `4xx`: a provider retries, then disables the webhook. `401` would be false (the sender authenticated) and `403` would be false (it is not forbidden). That is an availability property, not only an operational one.

**Decision.**

1. A discriminated route **must** end in an unrefined arm over the base, reusing the existing must-come-last reachability rule one level down. Missing is `bynk.http.discriminated_route_no_catch_all`. **A route is discriminated as soon as any handler on it is `by` a discriminator refinement, including a lone one with no sibling**: with no next arm a mismatch has nowhere to go, and it may not be a `403` (the discriminator never admits), so the catch-all is required there too and slice S6 carries a fixture for the lone case. The arm chooses its own status, so a `204`, or the `400` a field report wants for an *unknown* header value, is the author's choice. An implicit `204` was rejected: it hides the one decision that matters operationally, and silence here is the production failure the feature exists to prevent.
2. **A *missing* required discriminant header is different.** Under the shared decoder it is already a `400` at decode time, before any arm is selected, so the catch-all never sees it. An author who wants a missing header to reach the catch-all declares the field `Option[T]`; the discriminator then compares the option (`event == Some("push")`) and the disjointness rule reads the `Some` wrapper.
3. An unmatched event never parses the body (lazy per-arm parsing).

**Consequences.** Dispatch on a discriminated route is total. Every webhook author makes the unknown-kind decision once, in code, where a reviewer can see it.
