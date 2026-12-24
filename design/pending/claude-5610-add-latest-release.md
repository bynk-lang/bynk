---
level: patch
surface: tooling
changelog: **`bynk add` without a range takes the latest release, not a newer pre-release** (#5610). It now agrees with `bynk search`; a pre-release is taken only when the package has no release, or when you name one. A project that already ran `bynk add` may hold a range such as `^2.0.0-beta.1` in `bynk.toml`: change it by hand if you did not want the pre-release.
---
