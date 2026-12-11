---
title: bynk.string
description: The API and the Bynk source of the first-party `bynk.string` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.string`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `join`

```bynk,ignore
fn join(parts: List[String], sep: String) -> String
```

Concatenates `parts` into one string, inserting `sep` between adjacent
elements. Returns the empty string for an empty list.

## Source

`bynk/string.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.string}}
