---
level: patch
changelog: The first-party registry is live. An organisation no `[registries]` entry lists now resolves on `https://registry.bynk-lang.dev/`, verified from its pinned root key, and `bynk login` and `bynk org` use it when no `--registry` is named. `bynk registry conformance` checks a registry whose id is `bynk` against that pin, where it used to refuse the id. Packaging slice 4b is done (#2413)
---
