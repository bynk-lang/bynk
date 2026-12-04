# 1204 — An actor body accepts commas or newlines between entries

- **Status:** Accepted (v0.885.1)

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D2, maintainer's ruling of 2 December 2026.
- **Relates:** the actor declaration grammar (`auth`, `identity`), ADR 0080; `agent_decl`, which is newline-only.

**Context.** The actor body is a fixed comma-separated pair, `auth = Scheme(...)` then an optional `, identity = T`, and `auth` and `identity` are grammar keywords. The track adds a repeatable typed declaration (`envelope`, see the next ADR) that reads badly on one line.

**Decision.** Entries in an actor body are separated by commas **or** newlines, in any mix, and a trailing separator is allowed. `bynk fmt` emits the newline form. Every program that compiles today keeps compiling unchanged and with the same meaning, so the change is additive and needs no migration. The alternatives were rejected: newline-only (as `agent_decl` does) is a breaking change to a Foundations-layer surface for no gain, and keeping commas and adding `envelope` as one more comma entry works but reads badly. The separator rule is one of the frozen-surface commitments the track lists for the freeze.

**Consequences.**

- The tree-sitter grammar and `bynk-fmt` gain the newline form in the slice that ships the `envelope` clause (S5); this record only fixes the rule.
- Formatting an existing single-line actor rewrites it to the newline form, which is a formatting change only.
