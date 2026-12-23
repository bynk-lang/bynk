---
level: patch
surface: foundations, tooling
changelog: A `migrate from` step reads a stored `Map` that was empty as empty, instead of faulting with a `TypeError` on every load of that instance; a missing `List`, `Map` or `Set` in the old shape reads as empty whether or not it declares a default. `bynk migrate sweep` waits when a batch meets a copy of the Worker that does not have the run's key yet, instead of counting its instances as failed, and names the error behind a bare `Fault`, which the Worker now also logs (#5597, #5598)
---
