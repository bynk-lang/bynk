---
title: bynk.set
description: The API and the Bynk source of the first-party `bynk.set` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.set`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `union`

```bynk,ignore
fn union[T: Key](a: Set[T], b: Set[T]) -> Set[T]
```

Deprecated: use `a.union(b)`. Every element of `a`, then every element of
`b` not already in `a`, in that order.

### `intersect`

```bynk,ignore
fn intersect[T: Key](a: Set[T], b: Set[T]) -> Set[T]
```

Deprecated: use `a.intersect(b)`. The elements of `a` that are also in `b`,
in `a`'s order.

### `difference`

```bynk,ignore
fn difference[T: Key](a: Set[T], b: Set[T]) -> Set[T]
```

Deprecated: use `a.difference(b)`. The elements of `a` that are not in `b`,
in `a`'s order.

### `isSubsetOf`

```bynk,ignore
fn isSubsetOf[T: Key](a: Set[T], b: Set[T]) -> Bool
```

Deprecated: use `a.isSubsetOf(b)`. Whether every element of `a` is in `b`.

### `filterSet`

```bynk,ignore
fn filterSet[T: Key](s: Set[T], p: T -> Bool) -> Set[T]
```

Deprecated: use `s.filter(p)`. The elements of `s` for which `p` holds, in
order. Named apart from `bynk.list`'s `filter`, so a unit can use both
commons.

### `mapSet`

```bynk,ignore
fn mapSet[A: Key, B: Key](s: Set[A], f: A -> B) -> Set[B]
```

Deprecated: use `s.map(f)`. `f` applied to each element of `s`, in order.
Elements that map to the same value collapse to one, at the first one's
position; the result type must itself be value-keyable. Named apart from
`bynk.list`'s `map`, so a unit can use both commons.

## Source

`bynk/set.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.set}}
