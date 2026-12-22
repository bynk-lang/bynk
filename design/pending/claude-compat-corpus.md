---
level: patch
surface: internal
changelog: Every change is now tested against a frozen set of programs and stored agent data, so a 1.x release that would break either is caught before it merges
---

## ADR: frozen-compatibility-corpus
title: A frozen corpus of programs and stored state holds every 1.x build to the 1.0 promise
summary: `bynk-tests/compat/<version>/` is never edited after its release; an allowed change is listed beside it, not made in it

**Context.** The repository's fixtures and examples move with the language: a
change that breaks one also updates it, in the same pull request. That is right
for a fixture and useless as a promise. Nothing in the tree stood for a program
written against 1.0.0, or for the data a 1.0.0 deployment had stored.

**Decision.** `bynk-tests/compat/<version>/` holds whole projects as they were
at that release: every example, the `shop` application, and one program for each
Foundations construct. Beside each project with agents are the storage records
that release's build wrote. Every pull request runs `bynk check` and
`bynk test` on each project, and loads each record through the current build.

- A directory never changes once its version is released. CI compares the
  directory's name with the version at the pull request's base, so no tag is
  needed.
- A fix that has to change an outcome is listed in `known-changes.toml`, outside
  the frozen directories. It is a security fix, a platform change under the
  carve-out, or a soundness fix. An entry covers one failure and names its
  reason, pull request, ADR and release note. An entry whose failure no longer
  happens is an error.
- A project that needs `[unstable]` is refused.

*Records are whole and are read by programs.* A Durable Object keeps each
collection entry under its own key, so a record is every key an instance wrote,
not only its `state` value. What it should mean is asserted in Bynk, by a `read`
case that calls the agent's handlers. Comparing in-memory values instead would
have frozen the runtime's representation, which is not promised.

*Why a copy and not the live repositories.* A live repository is upgraded when a
release breaks it. That break is what the corpus has to report.

*What was left out.* `bynk-lang/github-hooks` uses experimental capabilities,
and so is refused, as is `ApiKey` authentication, which is itself experimental.
Header discrimination on HTTP routes (#918) ships in a later 1.x, whose own
directory covers it.

**Consequences.** Until 1.0.0 is tagged its directory is taken again whenever a
candidate changes it, and once more at the cut. After that, a red corpus means
the change is wrong, not the corpus. A project with package dependencies can't
be frozen until the snapshot vendors them.
