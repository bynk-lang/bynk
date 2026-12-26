---
title: Deprecation
description: How Bynk retires a feature, how long a deprecated one keeps working, and what is deprecated today.
---
A **deprecated** feature still works. Bynk has a better way to do the same thing, or is going
to stop doing it, and the compiler warns you so that you can move in your own time.

This page says how much time that is. What Bynk promises to keep in the first place is on
[Stability and compatibility](/reference/stability/).

## At a glance

| What | How long it keeps working | When it can be removed |
|---|---|---|
| Anything [stable](/reference/stability/#what-is-promised): the language, the built-in types, the `bynk.*` commons and the stable capabilities | For the rest of 1.x | In Bynk 2.0, at the earliest |
| Anything [experimental](/reference/bynk-capabilities/#stability) | For at least 30 days after the first release that warns | In any release after that |

Releases come at least every two weeks, so the notice is counted in days and major versions,
not in releases.

## When a stable feature is deprecated

A stable feature can be deprecated in any minor release. From then until the end of 1.x:

- **It keeps compiling and keeps its documented behaviour**, and its bugs are still fixed.
- **Using it is a warning, never an error.** A warning does not fail `bynk check` or
  `bynk build`. It names what to use instead, or says that there is no replacement and why.
- **The replacement is already there, and is stable.** You are never asked to leave a stable
  feature for an experimental one.
- **`bynk check --fix` makes the change for you** wherever it is mechanical. Where it isn't,
  the documentation shows the old form and the new one.

It can be removed only in a new major version. The last 1.x release
[keeps getting security fixes](/reference/stability/#which-releases-get-fixes) for six months
after 2.0 is released, so a feature deprecated late in 1.x still leaves you time to move.

The [exceptions](/reference/stability/#exceptions) to the promise apply here too. If Cloudflare
withdraws a feature, for example, the item built on it may have to go sooner.

## When an experimental feature is removed

You have opted in to an experimental feature, and it carries no compatibility promise, but it
does not vanish overnight. Before one is removed, at least one release warns wherever you use it,
and the removal comes **at least 30 days after that release**. The removal is an entry in
[Upgrading](/reference/upgrading/).

Two things to know:

- **This covers removal, not change.** An experimental feature can still change shape in any
  release, without a warning first. A change that breaks a program is an entry in Upgrading.
- **A security fix or a platform change may not be able to wait.** If a feature has to go sooner,
  its Upgrading entry says why.

## Finding out

- **The compiler** warns at each use, with a code of its own that
  [`bynk explain`](/reference/tooling/bynk-cli/#bynk-explain) and the [diagnostic index](/reference/diagnostics/)
  describe. Editors show the same warning.
- **The [release page](/reference/releases/)** marks what that release deprecates with
  **Deprecated**.
- **[Deprecated today](#deprecated-today)**, below, is the whole list.

A deprecation breaks nothing, so it has no entry in Upgrading until the feature is removed.

## Deprecated today

| Deprecated | Use instead | Since | Fix | Can be removed in |
|---|---|---|---|---|
| The type name `JsonError` | [`DecodeError`](/reference/types/), the same type | Before 1.0 | `bynk check --fix=bynk.types.deprecated_json_error`, or `bynk fmt` | Bynk 2.0 |

## What this page doesn't cover

- **The tools.** The command line, the language server and `bynk.toml`
  [may change](/reference/stability/#what-is-not-promised) in a 1.x release. A change that could
  turn your build red is in Upgrading.
- **The checker.** When it wrongly accepted a program, the
  [rule for checker holes](/reference/stability/#checker-holes) applies, and its warning period is
  shorter.
- **Packages** you depend on. Each has a version and a policy of its own.

## See also

- [Stability and compatibility](/reference/stability/): what a 1.x release promises to keep.
- [Upgrading](/reference/upgrading/): every breaking change, newest first.
- [How Bynk evolves](/project/how-bynk-evolves/): how a feature arrives, becomes stable and leaves.
