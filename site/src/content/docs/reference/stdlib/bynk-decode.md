---
title: bynk.decode
description: The API and the Bynk source of the first-party `bynk.decode` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.decode`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `DecodeErrorKind`

```bynk,ignore
type DecodeErrorKind = enum {
	Malformed,
	StructuralMismatch,
	RefinementViolation,
	UnsupportedAnchor,
	UnsupportedAlias,
	UnsupportedMergeKey,
	UnsupportedTag,
	MultipleDocuments,
	UnsupportedSyntax,
	UnsupportedValue,
	DuplicateKey,
	LimitExceeded,
}
```

Why a decode failed, as `e.kind` on a `DecodeError`: `Malformed` for text that
is not valid JSON (or YAML), `StructuralMismatch` for a value of the wrong shape,
`RefinementViolation` for a value that breaks a refinement, and the rest for the
YAML decoder's refusals. It is closed, so a `match` on it is checked for
exhaustiveness and a new kind is a visible change; the `_` arm is the way to
opt out. Every decoder (`Json.decode`, `Json.decodeSql`, `Yaml.decode`,
`Form.decode`) answers with the same sum.

`"\(e.kind)"` is the variant's name, and an HTTP `400` body still writes that
name as text.

Its variants name a `DecodeErrorKind` only where the context says so (a `match`
or `is` on one, an expected type, the other side of `==` or `!=`): a bare
`Malformed` is never a `DecodeErrorKind` on its own, so a type of your own with
a `Malformed` variant is unaffected. `DecodeErrorKind.Malformed` always works.

## Source

`bynk/decode.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.decode}}
