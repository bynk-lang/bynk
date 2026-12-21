---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.26**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v1.0.0-rc.28** | An adapter binding in a nested directory (an adapter named `acme.jsonld`) imports the runtime as `./runtime.js` from where it sits, as the docs say, instead of failing `tsc` with a module that is not found |
| **v1.0.0-rc.27** | The sequence diagram shows the calls inside a `.race(…)`/`.within(…)` and draws a `par { … }` and a `.race(…)` as parallel blocks |
