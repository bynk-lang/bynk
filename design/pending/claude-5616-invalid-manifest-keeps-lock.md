---
level: patch
surface: tooling
changelog: **An invalid `bynk.toml` no longer empties `bynk.lock`** (#5616). Any command that resolves dependencies, `bynk check` included, read a manifest it could not parse as one with no dependencies and rewrote the lock without its pins, registry keys and npm approvals. The lock is now left alone, and `bynk fetch`, `update` and `add` report the problem and exit non-zero, where `fetch` and `update` exited 0. The same goes for a path dependency whose `bynk.toml` is missing or invalid. `bynk deps` also reports an invalid dependency table instead of listing nothing.
---
