---
title: bynk.locale
description: The API and the Bynk source of the first-party `bynk.locale` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.locale`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `render`

```bynk,ignore
fn render(tag: LocaleTag, msg: Message) -> String
```

Renders `msg`. Slice 1 has no bundle/lookup mechanism: the output is
always `msg.code`, plus a deterministic (key-sorted) "{k=v, k=v}" suffix
when `params` is non-empty. `tag` is accepted and reserved for a later
slice — it is not yet consulted.

### `renderArg`

```bynk,ignore
fn renderArg(arg: MessageArg) -> String
```

### `message`

```bynk,ignore
fn message(code: String) -> Message
```

Starts a `Message` with no substitution values. Building `Message`/
`MessageArg` through this constructor and the `withX` helpers below (rather
than a record/sum literal) is deliberate: a consuming context's own `uses
bynk.locale.types` gets a per-context-rebranded view of the *types* (v0.4
§3.4), but a plain `fn` mixed in from a commons is a value import and is
never rebranded — so building a `Message` exclusively through these
functions keeps `MessageArg`/`Message` values flowing untyped end to end,
sidestepping the rebrand entirely.

### `withText`

```bynk,ignore
fn withText(msg: Message, key: String, value: String) -> Message
```

### `withWhole`

```bynk,ignore
fn withWhole(msg: Message, key: String, value: Int) -> Message
```

### `withNum`

```bynk,ignore
fn withNum(msg: Message, key: String, value: Float) -> Message
```

### `withMoment`

```bynk,ignore
fn withMoment(msg: Message, key: String, value: Instant) -> Message
```

## Source

`bynk/locale.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.locale}}
