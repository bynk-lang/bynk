---
title: bynk.map
description: The API and the Bynk source of the first-party `bynk.map` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.map`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `values`

```bynk,ignore
fn values[K: Key, V](m: Map[K, V]) -> List[V]
```

Deprecated: use `m.values()`. Returns the values of `m`, one per key (order
follows `m.keys()`).

### `contains`

```bynk,ignore
fn contains[K: Key, V](m: Map[K, V], key: K) -> Bool
```

Deprecated: use `m.contains(key)`. True if `m` has an entry for `key`.

### `getOr`

```bynk,ignore
fn getOr[K: Key, V](m: Map[K, V], key: K, fallback: V) -> V
```

Deprecated: use `m.getOrElse(key, fallback)`. Returns the value `m` holds for
`key`, or `fallback` if there is none.

## Source

`bynk/map.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.map}}
