---
level: patch
surface: foundations, experimental, internal
changelog: three programs that passed `bynk check` and then broke now work: a provider that calls another context, or an agent that emits an event or calls one; on Workers, a WebSocket handler that calls an agent whose handler has a `given`; and an agent operation named like a member of the generated class (`state`, `fetch`, `alarm`)
---
