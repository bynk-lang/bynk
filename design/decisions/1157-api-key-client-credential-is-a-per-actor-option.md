# 1157 — The generated client sends an `ApiKey` actor's key from a per-actor option and holds it to the credential rules

- **Status:** Accepted (v0.855)

**Context.** Track §11 gives the client a typed option per `ApiKey` actor that sets the right header. Until now the client could carry a key only through `headers`, and its cleartext refusal (#4610) looked only at `Authorization` and `Cookie`, so a key in a named header (`x-api-key`) would have crossed `http:` to a remote host. A refusal must also never echo the key (#4647).

**Decision.** A route guarded by an `ApiKey` actor (alone or as a sum member) carries `apiKeys: [{ actor, header? }]` in its descriptor, and `ClientOptions.apiKeys` maps an actor's name to its key, or to a function read per call. The first listed actor with a key sets `Authorization: Bearer <key>`, or the raw key in the actor's named header. The #4610 check also reads each named header, so the key is refused over cleartext to a non-loopback host whether it came from `apiKeys` or `headers`. A key that is not visible ASCII with no space is refused as `Invalid` (`apiKeys.<Actor>`) before it reaches `Headers`, so no error quotes it. The option is keyed by actor name rather than generated per actor so the runtime stays one static module; `bynk openapi` documents a single route with the scheme a sum member already had.

**Consequences.** The key is never sent in clear to a remote host and never appears in a refusal. Every generated client's runtime grows, so a committed client is regenerated once. The contract hash is unchanged.
