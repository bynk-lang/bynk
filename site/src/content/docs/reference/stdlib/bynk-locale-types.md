---
title: bynk.locale.types
description: The API and the Bynk source of the first-party `bynk.locale.types` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.locale.types`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `LocaleTag`

```bynk,ignore
type LocaleTag = String where Matches("(?:[a-z]{2,3}(?:-[a-z]{3}){0,3}(?:-[A-Z][a-z]{3})?(?:-(?:[A-Z]{2}|[0-9]{3}))?(?:-(?:[a-z0-9]{5,8}|[0-9][a-z0-9]{3}))*(?:-[a-wy-z0-9](?:-[a-z0-9]{2,8}){1,8})*(?:-x(?:-[a-z0-9]{1,8}){1,8})?|x(?:-[a-z0-9]{1,8}){1,8})")
```

A well-formed BCP-47 language tag: `language[-extlang][-Script][-REGION]
[-variant]*[-extension]*[-privateuse]`, or a standalone `x-...` private-use
tag (e.g. `en`, `pt-BR`, `zh-Hans-CN`, `zh-yue`, `ca-valencia`,
`de-CH-1996`, `en-US-u-ca-buddhist`, `de-CH-x-phonebk`, `x-custom`).
Casing is canonical by construction: language/extlang/variant/extension/
private-use lowercase, script Titlecase, region uppercase (or 3 digits).
Grandfathered/irregular tags (`i-klingon`, `en-GB-oed`) don't fit this
productive shape and are rejected. This checks well-formedness only, not
registry membership — `en-abc` (a made-up extlang shape) is well-formed
and accepted, and extlang position isn't restricted to a 2-letter primary
the way RFC 5646 restricts it.

### `MessageArg`

```bynk,ignore
type MessageArg = enum {
	Text(value: String),
	Whole(value: Int),
	Num(value: Float),
	Moment(value: Instant),
}
```

One value substitutable into a rendered message.

### `Message`

```bynk,ignore
type Message = {
	code: String,
	params: Map[String, MessageArg],
}
```

A message to render: a lookup code plus its named substitution values.

## Source

`bynk/locale/types.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.locale.types}}
