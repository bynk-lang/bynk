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

- `SetAttr(name, value)` sets an attribute to `value`, escaped as an attribute value. `name` is a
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

### `Rule`

```bynk,ignore
type Rule = enum {
	OnElement(selector: String, edits: List[Edit]),
	OnEnd(edits: List[Edit]),
}
```

One step of a rewriter, in the order it was added: the edits for every element a selector
matches, or the edits for the document's end. A rewriter keeps its steps, and `HtmlRewriter`
is how they are made.

### `HtmlRewriter`

```bynk,ignore
type HtmlRewriter = {
	rules: List[Rule],
}
```

Transforms the HTML an upstream answers: a list of steps (`.on` for an element, `.onEnd` for the
document's end), each a list of edits. The selector is a literal or a constant, checked at
compile time against Cloudflare's selector grammar (`bynk.html.selector_invalid`), and the edits
are constants, written out where `.on` is called (`bynk.html.edit_not_constant`). A rewriter
is a value: it never reads or stores the page it will rewrite. Experimental, behind
`bynk.html.rewriter` and `bynk.html.typed` in `[unstable] allow`.

```bynk,fragment
fn branding() -> HtmlRewriter {
  HtmlRewriter.empty()
    .on("head", [Edit.Append(html"<link rel=\"stylesheet\" href=\"/theme.css\">")])
    .onEnd([Edit.Append(html"<!-- served by bynk -->")])
}
```

### `HtmlRewriter.empty`

```bynk,ignore
fn HtmlRewriter.empty() -> HtmlRewriter
```

A rewriter with no steps: it leaves a page as it is.

### `HtmlRewriter.on`

```bynk,ignore
fn HtmlRewriter.on(self, selector: String, edits: List[Edit]) -> HtmlRewriter
```

This rewriter, then `edits` applied to every element `selector` matches. Steps run in the order they
were added, and when several match one element their edits run in that order.

### `HtmlRewriter.onEnd`

```bynk,ignore
fn HtmlRewriter.onEnd(self, edits: List[Edit]) -> HtmlRewriter
```

This rewriter, then `edits` applied at the end of the document, after everything else. The end
of a document can only be appended to, so `edits` are `Append` and `AppendText`
(`bynk.html.end_edit_unsupported`).

## Source

`bynk/html/rewriter.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.html.rewriter}}
