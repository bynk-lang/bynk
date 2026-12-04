# 1205 — The `envelope` clause is one keyword per field, and envelope fields are request facts, never scheme outputs

- **Status:** Accepted (v0.885.1)

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decisions D3, D4 and D5, maintainer's ruling of 2 December 2026.
- **Relates:** ADR 0932 (typed `headers`), ADR 0987 (a field a binder already consumes is refused), ADR 0089 (`Signature`), and the separators ADR of this batch.

**Context.** A webhook provider registers one URL, signs every delivery with one secret and discriminates event kinds by a header the signature does not cover. The language can say how a party proved itself but cannot name what its request carried.

**Decision.**

1. **A per-field keyword, not a section.** `envelope <name>: <Type> = <Source>(...)`, one per field, after `auth` and `identity`, in the shape of `store`. Each field can carry its own doc and annotation and the checker gets one declaration per symbol. An `envelope { … }` block was rejected as one more nested grammar for no extra expressiveness.
2. **Envelope fields are request facts; `auth`, `identity` and claims are scheme outputs.** The split is in the grammar, not in prose, because it is what makes admission scheme-independent rather than merely permitted. A field named `identity` or `claims` is refused (`bynk.actor.envelope_name_reserved`), so the predicate scope names `identity` and `claims` are reserved for good.
3. **The source vocabulary is `Header(name)` only at 1.0.** A new source is admissible only if it is (i) a fact about the inbound request visible before the body is parsed, (ii) decodable to one typed value by the shared decoder, and (iii) not already owned by a Foundations surface. `Method` and `Path` fail (iii), since routing already discriminates on them. `Query` and `Cookie` pass and are deferred; adding an enum member later is additive.
4. **The decoder is shared with typed headers.** An envelope `Header(...)` field decodes with the same routine as `headers: T` (ADR 0932): names compare without case, `@name` rules and `List` splitting apply, and a failure is a `400` naming the field. There is one text-to-typed decoding in the checker and runtime, not two. An optional header is an `Option[T]` field; a missing required header is `400`.
5. **Envelope is HTTP only.** On `queue`, `email` and the other protocols the prelude actors (`Producer`, `Sender`) already carry the platform's facts; an `envelope` clause there is `bynk.actor.envelope_http_only`. `cors`, `security` and `limits` are not re-expressed over this seam: they are service-level policy over the response and connection, not facts a handler or predicate reads.
6. **A `Signature` binder yields the envelope** (its identity stays `()`), which is how a handler reads the delivery id and the event kind.

**Consequences.**

- Everything here is additive: a new clause, a new reserved-name diagnostic, a relaxed `Signature` binder rule. No existing actor changes meaning.
- Envelope refined types, including a `Matches`, run only after verification (the seam order of the first ADR), so no author-supplied check runs over an unauthenticated request.
- Secret sourcing (`Bearer(secret = "<ENV>")`) and mTLS are out of scope; the string form can stay accepted for ever and any better form is an additional spelling.
