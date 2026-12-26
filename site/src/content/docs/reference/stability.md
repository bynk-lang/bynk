---
title: Stability and compatibility
description: What a Bynk 1.x release promises not to break, what it may still change, and which releases get fixes.
---
Bynk 1.0 makes one promise: **a program that compiles on a 1.x release, and uses
nothing experimental, keeps compiling and keeps its documented behaviour on every
later 1.x release.** Breaking it takes a new major version, Bynk 2.0. The
[exceptions](#exceptions) are few, and each is announced.

The promise covers 1.0.0 and the 1.x releases after it. Release candidates are
outside it: one candidate may break a program that the last one accepted, and
[Upgrading](/reference/upgrading/) records each break.

## At a glance

| What | In a 1.x release |
|---|---|
| [The Foundations of the language](#foundations) | Never broken. A breaking change means 2.0. |
| [The rest of the language](#the-rest-of-the-language) | Grows. What exists keeps working. |
| [The built-in types and the `bynk.*` commons](#the-standard-library) | Never broken. A breaking change means 2.0. |
| [The stable capabilities](#the-standard-library) | Grow. An existing item is removed or reshaped only in 2.0. |
| [The state your agents have stored](#stored-state) | Stays readable. |
| [The wire format between contexts](#the-wire-format) | Follows its own version. |
| [Anything experimental](#what-is-not-promised) | No promise. |
| [The emitted TypeScript, the command line and the editor tools](#what-is-not-promised) | May change. |

## What is promised

### Foundations

Foundations is the part of Bynk that a working service with a persistent agent
stands on:

- [contexts](/reference/glossary/#term-context), and the split between services and agents;
- the whole [actor](/reference/actors/) surface: actor declarations, their
  authentication schemes, and the `where` conditions that admit or refuse a request;
- value types, and exporting them as `opaque` or `transparent`;
- handlers that return a `Result`, and the rule that a handler's writes commit
  together or not at all;
- an agent's `Cell` and `Map` fields, and the ways to write them;
- calling an agent by its key, from a service or from another agent.

The expressions and functions you write these with are included.

A Foundations program keeps compiling, with the same documented static rules and the
same documented behaviour when it runs. Changing that means Bynk 2.0.

### The rest of the language

Capabilities and `given`, events, queries, the other storage kinds, invariants and
WebSocket connections still gain features during 1.x. They grow by addition: a
release may add a form, and the forms that exist keep working.

### The standard library

Every first-party item is **stable** or **experimental**.

- The stable built-in types, their methods and the `bynk.*` commons are held to the
  same promise as Foundations.
- A stable capability, in `bynk` or `bynk.cloudflare`, only grows during 1.x. An existing item
  is removed or reshaped only in 2.0.
- An [extensible enum](/reference/bynk-capabilities/#extensible-enums), such as `FetchError` or
  `HttpResult`, may gain variants. A `match` over one must already have a wildcard arm, so a
  new variant does not stop it compiling.

[Stability](/reference/bynk-capabilities/#stability) lists the experimental items.

### Deprecated features

A 1.x release may **deprecate** something stable: using it draws a warning that names what to
use instead. It keeps working for the rest of 1.x, and can be removed only in 2.0.
[Deprecation](/reference/deprecation/) has the policy, and lists what is deprecated today.

### Stored state

What a deployed agent has stored stays readable after you upgrade Bynk. If a 1.x
release changes how state is encoded, it also ships the step that converts what is
already stored. A change *you* make to an agent's fields is separate: see
[Migrations](/reference/agents/#migrations).

### The wire format

The format one context uses to call another has a version of its own, with
[its own rules](/reference/wire-format/#version-and-stability). A Bynk release does not
change an existing version of it, except to add to it.

## Exceptions

A 1.x release may stop a program compiling, or change what it does, in only three cases.

1. **A security fix** that cannot be made any other way.
2. **A platform change.** When Cloudflare withdraws or changes a feature, the
   `bynk.cloudflare` item built on it may have to change too. A redesign on Bynk's side is
   never a reason.
3. **A hole in the checker**, under the rule below.

Each one has an entry in [Upgrading](/reference/upgrading/) that says what changed and
what to do.

### When the checker was too lenient {#checker-holes}

Suppose the documentation guarantees that a value of a refined type always meets its
condition, and someone finds a program where the checker lets through one that doesn't.
Fixing the checker means that program stops compiling.

A 1.x release may make that fix only when the program breaks **a guarantee this
documentation already makes**. Then:

- the release notes and the Upgrading page name the guarantee, what is now rejected, the
  diagnostic you will see and the fix;
- where possible, the program gets a warning for one minor release before it is rejected.
  Where that isn't possible, the entry says why.

Code that is only unusual, or that nobody meant to allow, keeps compiling.

## What is not promised

- **Experimental items.** They may change in any release, and may be removed after
  [at least 30 days of warning](/reference/deprecation/#when-an-experimental-feature-is-removed).
  You can't use one by accident: each must be listed under
  [`[unstable] allow`](/reference/tooling/manifest/#unstable) in `bynk.toml`. That goes for a
  package you depend on too: if it uses an experimental item,
  [your project lists it](/reference/tooling/manifest/#a-dependency-that-uses-one).
- **The emitted TypeScript.** It may change in any release, as long as the documented
  behaviour holds. Don't edit it or depend on its shape.
- **The tools.** The command line's flags and output, the language server and the layout
  `bynk fmt` writes are versioned with the toolchain. A change that could turn your build red,
  such as a new layout, is on the Upgrading page.
- **Warnings.** A release may add one to a program that had none. The program still compiles.

## Which releases get fixes

Fixes, security fixes included, go into the **newest 1.x release**. Older 1.x releases are
not patched: the promise above is what makes moving to the newest one safe.

When Bynk 2.0 is released, the last 1.x release keeps getting **security fixes for six
months**, so you have time to move.

To report a vulnerability, follow the
[security policy](https://github.com/bynk-lang/bynk/blob/main/SECURITY.md).

## See also

- [Deprecation](/reference/deprecation/): how a feature is retired, and what is deprecated today.
- [How Bynk evolves](/project/how-bynk-evolves/): how a change gets in, and how a feature becomes stable.
- [Upgrading](/reference/upgrading/): every breaking change, newest first.
- [Releases](/reference/releases/): what each release contains.
- [Install](/book/introduction/install/#pin-a-version): pinning a project to one version.
