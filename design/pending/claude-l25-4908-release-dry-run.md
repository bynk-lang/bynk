---
level: patch
changelog: A dispatch-only `Release dry run` workflow stamps the pending increments and cuts the release page on a throwaway branch, refuses a diff that touches anything the stamp and the cut do not write (`cargo xtask release-diff`), validates the result, and pushes nothing (#4908)
---

## ADR: release-diff-allowlist
title: The release diff is checked against a per-path allowlist that lives in xtask
summary: What a release may change, by path and by how it changes, as data next to the tools that write it

**Context.** D1 of the CI/CD redesign has a release push a stamp-and-cut commit to `main` on the strength of its parent's green suite. That is sound only if the commit changes nothing but the files the stamp and the release cut write: the parent's record covers code, not generated content. The stamp workflows stage `Cargo.toml Cargo.lock tree-sitter-bynk bynk*/README.md site design` wholesale, which is far wider than what the tools write, so the staging list cannot be the guard.

**Decision.** `xtask/src/release_allowlist.rs` lists each path the tools write and how it may change (a pending file is deleted, an ADR and a release page are added, the ledgers and the version files are modified). `cargo xtask release-diff [--base REV]` reads the diff and fails naming every path or status outside it, including renames and type changes. The list is what the tools write, kept honest by a test that runs the real stamp and cut on a scratch repository and requires their diff to pass, and by a replay of the real v0.884.8 stamp commits. The version bump script is not run by those tests; the version files it edits are listed by hand and the dry run, which runs the script, is what checks them. D7.2's generated pages and the editor-contract snapshot are not listed because they are not release-time outputs yet; the slice that moves them adds them. The `Release dry run` workflow applies the check to a throwaway commit inside the runner and has no push, tag or secret.

**Consequences.** A release whose diff strays fails before anything leaves the runner, with the paths named. The v0.884.8 cut, which edited the page of the unpublished v0.884.5 by hand, would be refused for that path; an automated release that needs such an edit has to widen the list on purpose. The list has one more place to update when a tool starts writing a new file, and the scratch-tree test fails until it is.
