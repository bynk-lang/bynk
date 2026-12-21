---
level: minor
surface: tooling
changelog: `bynk.toml` takes an optional `edition` in `[project]` and `[package]`, and `bynk new` writes it. `"2027"` is the only edition, so the key changes nothing yet; it is reserved so that every 1.x toolchain can read a manifest that declares it
---

## ADR: manifest-edition-key
title: `bynk.toml` reserves an optional `edition` key, and `"2027"` is the only edition
summary: `[project]` and `[package]` take `edition`; absent means `"2027"`, and any other value is refused

**Context.** From 1.0.0 a Foundations construct can change incompatibly only in
2.0. An edition would allow such a change for projects that ask for it, while
every other project keeps its meaning. `bynk.toml` refuses a key it does not
know, so a key first accepted in a later 1.x release would make every earlier
1.x toolchain refuse a manifest that declares it. A package could then not
declare an edition and keep the toolchains it already supported.

**Decision.** `[project]` and `[package]` both accept an optional `edition`, a
string. The toolchain knows one value, `"2027"`, named for the year 1.0.0 ships,
and an absent key means the same. Any other value is refused, with a message
that lists the editions this toolchain knows. `bynk new` writes the key.

An edition belongs to the package that declares it and not to the build, so a
dependency would be compiled under its own.

A dependency whose manifest this `bynk` cannot read, and whose `[package]
toolchain` is newer than this `bynk`, is reported as
`bynk.package.toolchain_too_old`. That names the version to upgrade to, which
the manifest error cannot.

*Why not name it for the major version.* An edition can outlive a major: 2.0 may
still accept `"2027"`.

**Consequences.** The key has no effect in 1.0. A second edition needs its own
decision, and nothing here commits to one. Release candidates from before this
change refuse the key as unknown. If 1.0.0 is tagged in 2026, the value is
renamed before the tag.
