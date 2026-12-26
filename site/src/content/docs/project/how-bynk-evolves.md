---
title: How Bynk evolves
description: How a change gets into Bynk, when a feature becomes a promise, how releases work, and how something leaves.
---
Bynk 1.x changes in small steps and releases them often. What it promises to keep, it keeps. New
features start outside that promise, and join it only once they have been used for real.

This page is the short version, and links to the full rules.

## What stays the same

Every part of Bynk has one of these levels of promise.

| Part | In a 1.x release |
|---|---|
| The [Foundations](/reference/stability/#foundations) of the language, the built-in types and the `bynk.*` commons | Never broken |
| The rest of the language, and the stable capabilities | Grow, and what exists keeps working |
| The state your agents have stored | Stays readable |
| The wire format between contexts | Follows its own version |
| Experimental features | No promise, and you opt in to each one |
| The command line, the editor tools and the emitted TypeScript | May change |

[Stability and compatibility](/reference/stability/) has the whole promise and its few exceptions.
CI holds every change to it: each one declares which part it touches, and programs frozen at 1.0.0
must still compile, pass their tests and load their stored state.

## How a change gets in

| The change | Its route |
|---|---|
| A bug fix, or a correction to the docs | A pull request |
| A change to the language, the standard library or the tools | A **proposal**: a GitHub issue, agreed before anything is built |
| A large feature that takes several steps | A **track**: a design document agreed first, then a proposal for each step |

The maintainer decides which proposals are accepted. Anyone can open one or comment on one. At most
three tracks are being built at a time, so that work is finished before more is started.

## How a feature becomes stable

A new feature starts behind a **gate**. It ships in a normal release, but a project can use it only
by naming it under [`[unstable] allow`](/reference/tooling/manifest/#unstable) in `bynk.toml`. An
addition can go without a gate, but its pull request has to say why.

The label on the feature's issue shows how far it has got:

| Label | What it means |
|---|---|
| [`proposal`](https://github.com/bynk-lang/bynk/issues?q=is%3Aissue+is%3Aopen+label%3Aproposal) | Open for discussion |
| [`accepted`](https://github.com/bynk-lang/bynk/issues?q=is%3Aissue+is%3Aopen+label%3Aaccepted) | Agreed, and can be built |
| [`implemented`](https://github.com/bynk-lang/bynk/issues?q=is%3Aissue+is%3Aopen+label%3Aimplemented) | Built, and behind its gate |
| [`stabilising`](https://github.com/bynk-lang/bynk/issues?q=is%3Aissue+is%3Aopen+label%3Astabilising) | Proposed for the promise, and open for final comments |
| `stable` | Under the promise, with no gate |

A proposal can also be `declined`, or `postponed` until something it waits for has happened.

**Becoming stable is a decision of its own.** A feature is ready for it when a real program uses it,
its documentation and editor support are complete, and at least 30 days and two releases have passed
since it last broke. Then its issue is open for final comments for seven days, because a promise
can't be taken back. A feature still behind its gate after six months is reviewed: it is promoted,
changed or removed. [The open gates](https://github.com/bynk-lang/bynk/issues/5636) are listed with
their review dates.

## How releases work

- **A release is cut from `main`** when there is something worth shipping, and at least every two
  weeks.
- **The number says what is in it.** A minor release (1.3.0) adds something, and a patch release
  (1.3.1) only fixes. Bynk 2.0 is the only release that may break the promise.
- **A minor release that touches the promise has a release candidate first**, so that you can try it
  before it counts.
- **Fixes go into the newest release.** Older 1.x releases are not patched.

The [releases](/reference/releases/) say what each one holds, and
[Upgrading](/reference/upgrading/) lists every breaking change.

## How something leaves

A feature is **deprecated** before it is removed: it keeps working, and the compiler warns and names
what to use instead. Something stable stays for the rest of 1.x and can go only in 2.0. Something
experimental can go 30 days after the first release that warns.
[Deprecation](/reference/deprecation/) has the policy, and the list of what is deprecated today.

## Have your say

- **Something is broken:** open a
  [bug report](https://github.com/bynk-lang/bynk/issues/new?template=bug_report.yml).
- **Something should change:** open a
  [proposal](https://github.com/bynk-lang/bynk/issues/new?template=increment-proposal.md), or comment
  on one that is open.
- **You use an experimental feature:** say so on its issue. Real use is what makes it stable.
- **You want to write the change:** start with
  [CONTRIBUTING](https://github.com/bynk-lang/bynk/blob/main/CONTRIBUTING.md).

The full working rules are in the repository: for
[proposals and stabilisation](https://github.com/bynk-lang/bynk/blob/main/design/proposals/README.md),
[tracks](https://github.com/bynk-lang/bynk/blob/main/design/tracks/README.md) and
[releases](https://github.com/bynk-lang/bynk/blob/main/design/bynk-release-discipline.md).
