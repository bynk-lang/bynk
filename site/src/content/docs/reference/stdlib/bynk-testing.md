---
title: bynk.testing
description: The API and the Bynk source of the first-party `bynk.testing` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

The toolchain's own test support: an in-memory store whose reads are typed, so
the compiler's call-site decode of a first-party capability reply (#3458) is
exercised end to end. It is experimental and not part of the language surface:
no program is expected to depend on it, and it may change or go in any release.

This is the adapter `bynk.testing`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `TypedReads`

```bynk,ignore
capability TypedReads {
	fn put(key: String, json: String) -> Effect[()]
	fn write[T](key: String, value: T) -> Effect[()]
	fn read[T](key: String) -> Effect[T]
	fn readOpt[T](key: String) -> Effect[Option[T]]
}
```

An in-memory store of JSON values. `write` stores the boundary encoding of
its value, so `read` and `readOpt` decode what a call put there: a value
stored as one type and read as another does not decode.

#### `TypedReads.put`

```bynk,ignore
fn put(key: String, json: String) -> Effect[()]
```

An operation of capability `TypedReads`.

Store the JSON text `json` under `key`, as it is, so a test can seed a
value no type would have written.

#### `TypedReads.write`

```bynk,ignore
fn write[T](key: String, value: T) -> Effect[()]
```

An operation of capability `TypedReads`.

Store the encoding of `value` under `key`.

#### `TypedReads.read`

```bynk,ignore
fn read[T](key: String) -> Effect[T]
```

An operation of capability `TypedReads`.

A typed read: the type argument is explicit, and a reply that does not decode faults.

The value under `key`, decoded as `T`. A missing key, and a value that
does not decode as `T`, fault.

#### `TypedReads.readOpt`

```bynk,ignore
fn readOpt[T](key: String) -> Effect[Option[T]]
```

An operation of capability `TypedReads`.

A typed read: the type argument is explicit, and a reply that does not decode is a miss (the call returns `None` and a warning is logged).

The value under `key`, decoded as `T`. A missing key, and a value that
does not decode as `T`, are `None`: the value is read as a miss, and a
warning goes to the runtime console.

### `TypedReads = MemoryTypedReads`

```bynk,ignore
provides TypedReads = MemoryTypedReads
```

## Source

`bynk/testing.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.testing}}
