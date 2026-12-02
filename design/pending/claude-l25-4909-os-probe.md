---
level: patch
changelog: `cargo xtask os-probe` keeps a registry (`.config/os-surface.toml`) of every product source file that uses an OS API, so a new one without an OS-tier test or a stated reason fails in CI, and the files not yet decided can only fall in number (#4909)
---

## ADR: os-surface-registry
title: Product files that use an OS API are registered, and the undecided ones can only fall
summary: A scan of product sources against a registry decides what the OS tier must cover

**Context.** D5 of the CI/CD redesign runs on Windows and macOS only the tests whose result can differ by operating system, selected by the `os_*` and `mod os` convention (S2.2). What belongs in that tier is decided by the product code under test, and nothing kept that decision from drifting: a new file that spawns a process or reads a path could land with no OS-tier test and no one having judged whether it needs one.

**Decision.** `.config/os-surface.toml` has an entry for every product source file that uses an OS API (files and folders, processes, the platform's environment, signals, `cfg` on the platform), in one of three states: `covers` (OS-tier tests that exercise it), `exempt` (not OS-dependent, with a reason) or `triage` (undecided). `cargo xtask os-probe` scans product `src/**` (not the repo's tooling or its test crate, not `#[cfg(test)]` modules, test files or comments) and fails on a file with no entry, an entry for a file that is gone or no longer uses an OS API, an `exempt` with no reason, an entry in no state or two, and more `triage` entries than `triage_ceiling`. `--covers` also fails on a `covers` that `cargo nextest list --profile ci-os-tier` does not list, and when that list cannot be had or is empty. `--check-growth --base REV` compares with the registry at the base: a file cannot become `triage`, and the ceiling cannot rise. `--apply` writes the baseline once (every matching file `triage`) and afterwards only prunes and lowers the ceiling; it never adds an entry, so a new file is classified by hand.

**Consequences.** The baseline is the 113 files the scan finds on `main` (62 in `bynk`, 27 in `bynk-driver`, 16 in `bynk-project`, 6 in `bynk-lsp`, one each in `bynk-check` and `bynk-testkit`), against the 132 D5 estimated from a survey that also counted uses in test modules and prose; the scan was not tuned to match. Deciding a file is an edit to the registry (and, for `covers`, an OS-tier test), and `--apply` then lowers the ceiling. The static half runs in `cargo xtask ci`, so it is also in the pre-push hook; the half that needs nextest and the growth check run in the Linux `test-system` job. No job is added.
