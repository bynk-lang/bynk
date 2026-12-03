---
level: patch
changelog: The language server answers a new request, `bynk/agentShape` (advertised as `experimental.agentShape`), that returns an agent's declared `store` fields as `bynk.schema.lock` would record them now (name, storage kind, type as the lock records it, refinement, `replaces` and the paths inside the stored value) beside the lock's own shape for the agent at its current version in the same form, so an editor can show what a `migrate from N` step must carry without reading the lock or re-deriving the shape; it takes the agent by qualified name or by a position in its declaration, and says whether the lock was read, absent or unreadable (#4984)
---
