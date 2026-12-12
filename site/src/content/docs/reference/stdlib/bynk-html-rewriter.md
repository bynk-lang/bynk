---
title: bynk.html.rewriter
description: The API and the Bynk source of the first-party `bynk.html.rewriter` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the commons `bynk.html.rewriter`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `Edit`

```bynk,ignore
type Edit = enum {
	SetAttr(name: String, value: String),
	SetUrlAttr(name: String, url: Href),
	RemoveAttr(name: String),
	Before(markup: Html),
	After(markup: Html),
	Prepend(markup: Html),
	Append(markup: Html),
	Replace(markup: Html),
	SetInner(markup: Html),
	BeforeText(text: String),
	AfterText(text: String),
	PrependText(text: String),
	AppendText(text: String),
	ReplaceText(text: String),
	SetInnerText(text: String),
	Remove,
	KeepContent,
}
```

One change a rewriter makes to each element its selector matches, or to the document's end. A
rewriter's edits are values, not callbacks on a live element, so a rewriter is plain data that
can be built, tested and checked before any markup runs through it.

- `SetAttr(name, value)` sets an attribute to `value`, escaped as an attribute value: `value` is text
  (its `&` is written `&amp;`), so a browser reads back exactly what was set, never a character reference. `name` is a
  literal, and the name `on…`, `srcdoc`, `style` or any URL-bearing name (`href`, `src`, `action`,
  `formaction`, `poster`, …) is refused (`bynk.html.rewrite_unsafe_attribute`): a URL goes in with
  `SetUrlAttr`, which takes an `Href`, so `javascript:` cannot arrive as a string.
- `SetUrlAttr(name, url)` sets a URL attribute to a checked `Href`.
- `RemoveAttr(name)` removes an attribute: `name` is a literal, and removing any attribute is safe.
- `Before`, `After`, `Prepend`, `Append`, `Replace` and `SetInner` insert `Html` outside the
  element, at its start, at its end, in its place, or as all of its content. The `…Text` forms
  take a `String` and escape it as element text.
- `Remove` drops the element and its content, and `KeepContent` drops only the tags.

Experimental: `uses bynk.html.rewriter` needs `bynk.html.rewriter` in `[unstable] allow`, and the
`Html` and `Href` it takes need `bynk.html.typed`.

### `Attr`

```bynk,ignore
type Attr = {
	name: String,
	value: String,
}
```

One attribute of an element a callback looks at: its name, lower-cased as the engine reads it, and
its value, decoded.

### `Element`

```bynk,ignore
type Element = {
	tagName: String,
	attributes: List[Attr],
}
```

The element a callback is called with: a snapshot of its tag name and attributes as the engine read
them, which the callback reads and cannot change (it answers `Edit`s, and the engine applies them). A
tag name and an attribute name are lower-cased, and an attribute's value is decoded as a browser reads
it: `title="Tom &amp; Jerry"` is `Tom & Jerry`, and `href="java&Tab;script&colon;x"` is `java\tscript:x`,
so a callback that looks for `javascript:` is not walked round by an encoding. A suite builds an `Element` by hand to test a
callback with no engine: `Element { tagName: "a", attributes: [Attr { name: "href", value: "/x" }] }`.

### `Element.tag`

```bynk,ignore
fn Element.tag(self) -> String
```

The element's tag name, lower-cased: `"a"`, `"img"`.

### `Element.attr`

```bynk,ignore
fn Element.attr(self, name: String) -> Option[String]
```

The value of the attribute `name` (compared lower-cased), or `None` when the element has none.

### `Element.hasAttr`

```bynk,ignore
fn Element.hasAttr(self, name: String) -> Bool
```

Whether the element has the attribute `name` (compared lower-cased), whatever its value.

### `Element.attrs`

```bynk,ignore
fn Element.attrs(self) -> List[Attr]
```

Every attribute of the element, in the order the markup wrote them.

### `RewriteError`

```bynk,ignore
type RewriteError = enum {
	Unavailable,
	Failed(reason: String),
}
```

Why `HtmlRewriter.transform` did not answer the rewritten bytes.

- `Unavailable`: the platform has no `HTMLRewriter`, and no engine is registered (a deployed Worker
  has workerd's; `bynk test` registers the pinned one).
- `Failed(reason)`: the engine rejected the stream (lol-html's memory limit on pathological input).
  `reason` is the engine's own text and never the input. Malformed markup is not an error: the
  engine repairs it.

A callback that faults is a fault, not a `RewriteError`.

### `HtmlRewriter`

```bynk,ignore
type HtmlRewriter = opaque String
```

Transforms the HTML an upstream answers: a list of steps (`.on` for an element, `.onEnd` for the
document's end), each a list of edits. The selector is a literal or a constant, checked at
compile time against Cloudflare's selector grammar (`bynk.html.selector_invalid`), and the edits
are constants, written out where `.on` is called (`bynk.html.edit_not_constant`). A rewriter
is a value: it never reads or stores the page it will rewrite. Experimental, behind
`bynk.html.rewriter` and `bynk.html.typed` in `[unstable] allow`.

A rewriter is a built-in type, not a record: the runtime holds its steps, and `.handle` callbacks
are closures, which no record or sum may hold (`bynk.types.function_at_boundary`).
So it is built only by `HtmlRewriter.empty()` and the calls below, and, like a function value, it
is a local, a parameter or a return, never a record field, a sum payload or anything stored or
sent (`bynk.types.rewriter_at_boundary`).

```bynk,fragment
fn branding() -> HtmlRewriter {
  HtmlRewriter.empty()
    .on("head", [Edit.Append(html"<link rel=\"stylesheet\" href=\"/theme.css\">")])
    .onEnd([Edit.Append(html"<!-- served by bynk -->")])
}
```

`HtmlRewriter.empty()` is a rewriter with no steps, which leaves a page as it is. `.on(selector,
edits)` is this rewriter, then `edits` applied to every element `selector` matches; steps run in
the order they were added, and when several match one element their edits run in that order.
`.onEnd(edits)` is this rewriter, then `edits` appended at the end of the document, after
everything else: the end of a document can only be appended to, so `edits` are `Append` and
`AppendText` (`bynk.html.end_edit_unsupported`).

## Source

`bynk/html/rewriter.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.html.rewriter}}
