---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.6.0**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5783** | An `Ok(...)` around the plain value its context expects is told to drop the `Ok`; a service whose policies are out of order reports only that, not that its routes are missing; and `bynk deploy` warns before a first deploy replaces a Worker of the same name |
| **#5781** | A syntax error in the playground no longer also reports that `main.bynk` has the wrong path, and `return`, `const`, `await`, `new`, `===`, a `;` or single quotes now get a note saying what Bynk writes instead |
