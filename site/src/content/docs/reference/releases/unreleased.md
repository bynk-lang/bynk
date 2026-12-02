---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v0.884.5**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v0.884.8** | Release workflow only: the release's test plan now finds the merge queue's CI run for the tagged commit and waits, up to 30 minutes, for a CI job that is still running or not yet created instead of counting it as a failure, so a release tagged soon after a merge re-uses the passing legs instead of running them all again |
| **v0.884.7** | The typed-HTML fuzz and differential oracle no longer takes a marker string already in a template for the placeholder it filled in, which the first scheduled fuzz run read as a context disagreement (#4809) |
| **v0.884.6** | The Dev Container feature now installs the same exact Wrangler (4.169.1) as the CLI, so a container's `bynk dev` and the tests run one tested version (the feature publishes as 1.1.2 with the next release) |
