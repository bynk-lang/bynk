---
title: bynk.list
description: The API and the Bynk source of the first-party `bynk.list` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.list`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `reverse`

```bynk,ignore
fn reverse[A](xs: List[A]) -> List[A]
```

Deprecated: use `xs.reverse()`. Returns the elements of `xs` in reverse order.

### `map`

```bynk,ignore
fn map[A, B](xs: List[A], f: A -> B) -> List[B]
```

Deprecated: use `xs.map(f)`. Applies `f` to each element of `xs`, returning the
results in the same order.

### `filter`

```bynk,ignore
fn filter[A](xs: List[A], p: A -> Bool) -> List[A]
```

Deprecated: use `xs.filter(p)`. Returns the elements of `xs` that satisfy the
predicate `p`, in order.

### `find`

```bynk,ignore
fn find[A](xs: List[A], p: A -> Bool) -> Option[A]
```

Deprecated: use `xs.find(p)`. Returns the first element of `xs` satisfying `p`,
or `None` if none does.

### `any`

```bynk,ignore
fn any[A](xs: List[A], p: A -> Bool) -> Bool
```

Deprecated: use `xs.any(p)`. True if at least one element of `xs` satisfies
`p`; false for an empty list.

### `all`

```bynk,ignore
fn all[A](xs: List[A], p: A -> Bool) -> Bool
```

Deprecated: use `xs.all(p)`. True if every element of `xs` satisfies `p`; true
for an empty list.

### `traverse`

```bynk,ignore
fn traverse[A, B](xs: List[A], f: A -> Effect[B]) -> Effect[List[B]]
```

Deprecated: use `xs.traverse(f)`. Runs the effectful `f` over each element of
`xs` in order, collecting the results into a single `Effect` that yields the
list of outputs.

### `sort`

```bynk,ignore
fn sort[T: Ord](xs: List[T]) -> List[T]
```

Deprecated: use `xs.sort()`. Returns the elements of `xs` in ascending order.
The sort is stable, and the order is the type's own: `Float` puts `NaN` last, a
type that `derives Ord` orders by declaration order.

### `min`

```bynk,ignore
fn min[T: Ord](xs: List[T]) -> Option[T]
```

Deprecated: use `xs.min()`. Returns the smallest element of `xs`, or `None`
for an empty list.

### `max`

```bynk,ignore
fn max[T: Ord](xs: List[T]) -> Option[T]
```

Deprecated: use `xs.max()`. Returns the largest element of `xs`, or `None` for
an empty list.

## Source

`bynk/list.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.list}}
