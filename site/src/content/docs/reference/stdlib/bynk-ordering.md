---
title: bynk.ordering
description: The API and the Bynk source of the first-party `bynk.ordering` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.ordering`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `Ordering`

```bynk,ignore
type Ordering = enum {
	Less,
	Equal,
	Greater,
} derives Ord
```

Sorts by: Less < Equal < Greater

How one value compares with another: `Less`, `Equal` or `Greater`. It is what
`a.compare(b)` returns on every type that has an order, and what a `sortWith`
comparator returns. Its own order is `Less < Equal < Greater`, so it can be
stored, matched and compared like any enum.

Its variants name an `Ordering` only where the context says so (a `match` or
`is` on one, an expected type, the other side of `==`, `!=` or an ordering
operator): a bare `Less` is never an `Ordering` on its own, so a type of your
own with a `Less` variant is unaffected. `Ordering.Less` always works.

### `Ordering.then`

```bynk,ignore
fn Ordering.then(self, next: Ordering) -> Ordering
```

`next` when `self` is `Equal`, otherwise `self`: the way to break a tie, so
`a.x.compare(b.x).then(a.y.compare(b.y))` orders by `x` and then by `y`.
`next` is a value, evaluated either way, not a lambda.

### `Ordering.reverse`

```bynk,ignore
fn Ordering.reverse(self) -> Ordering
```

The opposite order: `Less` and `Greater` swap and `Equal` stays. Use it to
sort one key in descending order inside a multi-key comparator.

## Source

`bynk/ordering.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.ordering}}
