---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.27**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5603** | A `migrate from` step reads an old `store Map` keyed by a `Bool`, `Instant`, `Duration`, `Decimal`, `Bytes`, `Option`, `List`, record or sum, whose entries used to fault the load with `RehydrationViolation` (#5600) |
| **#5599** | A `migrate from` step reads a stored `Map` that was empty as empty, instead of faulting with a `TypeError` on every load of that instance; a missing `List`, `Map` or `Set` in the old shape reads as empty whether or not it declares a default. `bynk migrate sweep` waits when a batch meets a copy of the Worker that does not have the run's key yet, instead of counting its instances as failed, and names the error behind a bare `Fault`, which the Worker now also logs (#5597, #5598) |
