---
title: bynk.url
description: The API and the Bynk source of the first-party `bynk.url` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.url`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `QueryParam`

```bynk,ignore
type QueryParam = {
	name: String,
	value: String,
}
```

One `name=value` pair of a query string, decoded.

### `Url`

```bynk,ignore
type Url = {
	scheme: String,
	host: String,
	port: Option[Int],
	path: String,
	query: List[QueryParam],
	fragment: Option[String],
}
```

An absolute URL with an authority, as `parse` reads it: `scheme` and `host`
in lower case, `path` as written (percent-encoded, `""` or starting with
`/`), and `query` and `fragment` decoded. `format` writes it back.

### `parse`

```bynk,ignore
fn parse(s: String) -> Option[Url]
```

Reads an absolute URL, `scheme://host[:port][path][?query][#fragment]`,
after RFC 3986, not the WHATWG URL standard: nothing is repaired. The
scheme is a letter, then letters, digits, `+`, `-` or `.`. The host is not
empty and holds no `@`, `[`, `]`, `:`, space or `%`, so a user-info part or
an IPv6 literal is refused. The port is 0 to 65535. The path is checked by
`isPath`. The query is read as `decodeQuery` reads it. Anything else, a
malformed escape included, is `None`.

### `format`

```bynk,ignore
fn format(u: Url) -> String
```

Writes `u` as `scheme://host[:port]path[?query][#fragment]`. The query is
`formatQuery(u.query)` and the fragment is percent-encoded; the path is
written as given, so it should already be encoded. An empty query writes no
`?`. `parse(format(u))` is `Some(u)` for every `u` that `parse` returned.

### `isScheme`

```bynk,ignore
fn isScheme(s: String) -> Bool
```

Whether `s` is a URL scheme: a letter, then letters, digits, `+`, `-` or
`.`.

### `isHost`

```bynk,ignore
fn isHost(s: String) -> Bool
```

Whether `s` can be the host of a URL `parse` reads: not empty, and holding
no `@`, `[`, `]`, `:`, `/`, `?`, `#`, space or `%`.

### `isPath`

```bynk,ignore
fn isPath(s: String) -> Bool
```

Whether `s` is a path `parse` accepts: empty or starting with `/`, holding
only RFC 3986 path characters (letters, digits, `-._~!$&'()*+,;=:@/` and
`%`), with every `%` starting a valid escape. A space or a non-ASCII
character must be percent-encoded.

### `parsePort`

```bynk,ignore
fn parsePort(s: String) -> Option[Int]
```

Reads a port: 1 to 5 digits, at most 65535.

### `decodeQuery`

```bynk,ignore
fn decodeQuery(raw: String) -> Option[List[QueryParam]]
```

Reads a query string strictly: split on `&` (empty pairs skipped), each
pair on its first `=` (none means an empty value), `+` read as a space, then
percent-decoded. `None` if any pair has a malformed escape. A leading `?`
is part of the first name; `parseQuery` drops it.

### `decodePair`

```bynk,ignore
fn decodePair(pair: String) -> Option[QueryParam]
```

Reads one `name=value` pair as `decodeQuery` does.

### `parseQuery`

```bynk,ignore
fn parseQuery(s: String) -> List[QueryParam]
```

Reads a query string leniently, as a handler reading user input usually
wants: a leading `?` is dropped, and a pair with a malformed escape is
skipped rather than failing the whole string.

### `formatQuery`

```bynk,ignore
fn formatQuery(params: List[QueryParam]) -> String
```

Writes `params` as a query string, without the `?`: each name and value
percent-encoded, pairs joined with `&`, in order.

### `param`

```bynk,ignore
fn param(u: Url, name: String) -> Option[String]
```

The first value of the query parameter `name`, if there is one.

### `params`

```bynk,ignore
fn params(u: Url, name: String) -> List[String]
```

Every value of the query parameter `name`, in order.

### `withParam`

```bynk,ignore
fn withParam(u: Url, name: String, value: String) -> Url
```

`u` with `name=value` appended to its query.

### `withoutParam`

```bynk,ignore
fn withoutParam(u: Url, name: String) -> Url
```

`u` with every `name` parameter removed from its query.

### `segments`

```bynk,ignore
fn segments(u: Url) -> List[String]
```

The path's segments, split on `/` and percent-decoded, with no empty first
segment: `/a/b%20c/` is `["a", "b c", ""]`, so a trailing `/` gives an empty
last segment and the path `/` alone is `[""]`. An empty path is `[]`. A
segment that does not decode is kept as written (a `Url` built by hand may
hold one; `parse` refuses it).

## Source

`bynk/url.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.url}}
