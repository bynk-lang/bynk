---
title: bynk.html
description: The API and the Bynk source of the first-party `bynk.html` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.html`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `Html`

```bynk,ignore
type Html = opaque String
```

Markup: HTML a page includes as is. An `Html` is not a `String`, so text reaches markup only
through the escape its context needs. A template's `fill` makes one, escaping each placeholder
for where it sits (`template shell: PageFields = "embeds/page.html"`, then
`shell.fill(fields)`), and a template with no fields is one. `toString()` gives the markup
back, for a test or another kind of body. An `Html` is not data: it is not `Codable`, so it is
never decoded, stored or taken as a request parameter (`bynk.html.at_boundary`).
Make one with a `template`'s `fill`, an `html"…"` fragment (checked at compile time, each hole
escaped for where it sits), `Html.text(s)`, `Html.join(xs)` or `Html.empty()`. Markup that is
only known at run time goes in with `Html.unsafe(markup, "why it is trusted")`, which takes a
literal reason and is the one escape hatch: `bynk check --unsafe-html` lists every use, in
dependencies too. Experimental, behind `bynk.html.typed` in `[unstable] allow`.

### `Html.toString`

```bynk,ignore
fn Html.toString(self) -> String
```

The markup, as text: for a test (`expect page.toString() == "…"`, or a snapshot of it) or a
body that is not a page.

### `Html.empty`

```bynk,ignore
fn Html.empty() -> Html
```

No markup at all: the `else` of an `if` that shows nothing, and the start of a fold.

### `Html.text`

```bynk,ignore
fn Html.text(s: String) -> Html
```

`s` as element text: `<`, `>` and `&` are escaped, so the markup it makes is only the text,
whatever `s` holds. `Html.text("<b>")` shows the characters `<b>`.

### `Html.join`

```bynk,ignore
fn Html.join(xs: List[Html]) -> Html
```

The markup of each of `xs`, one after the other: `Html.join(items.map(row))`. Each element
is already `Html`, and a fragment ends in element text, so the join is as safe as its parts.

### `Href`

```bynk,ignore
type Href = opaque String
```

A URL a page may link to or load: the whole value of `href`, `src` and the other URL
attributes in a template (`<a href="\(next)">`). An `Href` is checked once, where it is
made, so `javascript:` and every scheme but `http`, `https`, `mailto` and `tel` never reach
a page. Make one with `Href.of(s)`, `Href.asset(a)`, `Href.fromUrl(u)` or `Href.root()`;
`toString()` gives the URL back. An `Href` is not data: it is not `Codable`, so it is
never decoded, stored or taken as a request parameter (`bynk.html.at_boundary`); store
the `String` and call `Href.of` on it when it is read back. Experimental, behind
`bynk.html.typed` in `[unstable] allow`.

### `Href.of`

```bynk,ignore
fn Href.of(s: String) -> Option[Href]
```

`s` as a URL a page may use, or `None`. It checks the string the browser will see, and
neither decodes nor re-encodes it:

- any ASCII control character, space or backslash refuses it, since a browser strips
  tabs and newlines (`java\tscript:` runs) and reads `\` as `/` (`/\evil.example`);
- a string with a scheme (a letter, then letters, digits, `+`, `-` or `.`, then `:`
  before any `/`, `?` or `#`) is accepted only for `http`, `https`, `mailto` and `tel`,
  in any case, so `javascript:`, `data:` and `vbscript:` are refused;
- any other string is a relative reference, accepted unless it starts with `//`, which
  would choose the host.

A percent-encoded scheme is no scheme: `javascript%3Aalert(1)` is a path on the same
origin, as the browser reads it.

### `Href.asset`

```bynk,ignore
fn Href.asset(a: Asset) -> Href
```

The URL of asset `a`, which the service ships and serves itself.

### `Href.fromUrl`

```bynk,ignore
fn Href.fromUrl(u: Url) -> Option[Href]
```

`bynk.url`'s `Url`, formatted, then checked as `Href.of` checks it.

### `Href.root`

```bynk,ignore
fn Href.root() -> Href
```

The site's root, `/`.

### `Href.toString`

```bynk,ignore
fn Href.toString(self) -> String
```

The URL, as text: for a test, a log line or a field of another kind of body.

### `escapeText`

```bynk,ignore
fn escapeText(s: String) -> String
```

Escapes `s` for HTML **element text**: `&` becomes `&amp;`, `<` becomes `&lt;` and `>`
becomes `&gt;`. The `&` is replaced first, so the escapes it writes are not escaped again.

Safe between tags, as in `<p>{{text}}</p>`. It is **not** safe in a quoted attribute (use
`escapeAttr`), an unquoted attribute, a URL attribute such as `href` or `src` (where
`javascript:` passes), or inside `<script>` or `<style>`. A missing or incomplete escape
around request data is a cross-site scripting hole. A `template` escapes each placeholder for
its context instead.

### `escapeAttr`

```bynk,ignore
fn escapeAttr(s: String) -> String
```

Escapes `s` for a **quoted HTML attribute value**, in either quote style: everything
`escapeText` escapes, and `"` as `&quot;`, `'` as `&#39;` and a backtick as `&#96;` (old
browsers took a backtick as a quote).

Safe inside `"..."` or `'...'`, as in `<img alt="{{alt}}">`. It is **not** safe in an
unquoted attribute, a URL attribute such as `href` or `src` (where `javascript:` passes), or
inside `<script>` or `<style>`: escaping cannot make an untrusted value a safe URL or script. A `template` escapes each
placeholder for its context instead.

## Source

`bynk/html.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.html}}
