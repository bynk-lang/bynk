---
level: patch
surface: tooling
changelog: The sequence diagram (`bynk/sequenceModel`) shows calls it used to leave out: an agent called through a variable (`let limiter = Limiter(client)`, then `limiter.hit(1)`), `.outcome(…)` calls, a call that is a handler's last expression or a branch's value, and a consumed context called by its full dotted name
---
