---
title: "Understand HTML safety"
description: What typed HTML guarantees about the pages a service serves, how the compiler gets there, and what it leaves to you.
---
A page is where a service meets text it did not write: a form field, a stored record, a query
parameter, a header, a message from an upstream. If any of that text reaches the markup as
markup, whoever chose the text controls the page. This page explains how Bynk's typed HTML
keeps that from happening, and where its guarantee stops.

> **Experimental.** Typed HTML is behind `bynk.html.typed` in `[unstable] allow`. The shape of
> the guarantee is settled; the surface around it may still change. To build a page, see
> [Serve a page from an HTML file](/book/guides/entry-points/serve-a-page/).

## The guarantee

In a [`template`](/reference/embeds/#templates) or an
[`html"…"` fragment](/reference/bynk-capabilities/#html-fragments), a value that came from
outside cannot become markup, script, a style, a script URL or a `javascript:` link. Either it
is escaped for the exact place it lands, or the program does not compile. There is no
third outcome in which it reaches the page unescaped and you find out in production.

The guarantee has an adversary in mind: anyone who can put text into data a page renders. It
protects the integrity of the pages a service serves, and the sessions and data of the people
viewing them in a browser.

## How the compiler gets there

The compiler reads the markup the way a browser does. It tokenises a template or fragment with
the HTML tokeniser the specification describes, and records the state at each placeholder. That
state, together with the element and attribute names around it, is the placeholder's
**context**, and every context has exactly one treatment:

- In **element text**, a scalar is escaped as text, and an `Html` value is inserted as it is.
- In the text of **`<title>` and `<textarea>`**, a scalar is escaped as text and an `Html` value
  is refused, because that text is never read as markup.
- In a **quoted attribute value**, a scalar is escaped for an attribute, so it cannot end the
  value with either quote.
- In a **URL attribute** such as `href`, the whole value is an `Href`, a URL checked once where
  it was made; after a fixed safe prefix such as `/orders/`, a scalar is percent-encoded.
- In an attribute that **loads code**, such as `<script src>`, only an asset the service ships
  may be used.
- As the whole body of a **JSON data block**, `<script type="application/json">` or
  `application/ld+json`, a value that has a JSON codec is written as JSON, with `<`, `>`, `&`
  and the line separators U+2028 and U+2029 written as `\u` escapes. A data block is not
  executed, and no string in it can end the block or open a comment.

Everywhere else the compiler refuses rather than guesses: an unquoted attribute value, any
other `<script>` body (a module, an import map or speculation rules are JSON a browser acts
on, so they count as code), a `<style>` body, a `style` or `on*` attribute, a comment, a tag or attribute
name, `srcdoc`, `<noscript>`, whose reading depends on a browser setting, and the other raw-text elements. A
placeholder in one of those is a compile error that names the rule. The complete list of
contexts, with the code each refusal carries, is in
[the reference](/reference/spec/static-semantics/#templates).

A type decides what may be used, as well as a context. `Href` is not a `String`, and `Html` is
not a `String`: neither has a constructor from text that skips its check, and a type that
holds one cannot be sent over the wire or stored. A secret of any kind is refused in every
context, so a token cannot be rendered into a page by accident.

## What the guarantee rests on

Three things have to hold, and each has its own tests:

1. The compiler's tokeniser agrees with browsers about the state at every placeholder. It is
   checked against the html5lib tokeniser conformance tests, against a real HTML parser
   on generated markup, and by a fuzz target.
2. Each escape is complete for its context. The escapes are property-tested, and so is the
   scheme check in `Href.of`.
3. Nothing else makes `Html`. The only ways to get one are a checked literal, a template's
   `fill`, `Html.text`, `Html.join`, `Html.empty` and `Html.unsafe`.

The third is why composition is safe. A fragment starts in element text and must end there,
so an `Html` value placed anywhere in a page cannot change how the rest of the page is read.
Even a fragment that ends in a `<` is refused, since the text after it in a composed page
could complete it into a tag.

## A second layer: the computed policy

The checks above stop a value becoming code. A [`Content-Security-Policy`](/reference/http/#a-computed-policy)
is the net under them: if a script does reach a page some other way, a browser refuses to run it.
Because the compiler has read every inline script and style it may emit, `security { csp: computed }`
can list them by hash, and allow nothing else inline. Two things follow. A script a template author
adds shows up in the policy with no step to remember. And inline code the compiler did not see, in
`Html.unsafe` markup or a `Raw` page, does not run, which is the policy doing its job. `bynk check
--unsafe-html` lists those places, so a service that turns the policy on can see what it has to move.

## What it does not cover

These are limits, not bugs, and the reference says so wherever they matter:

- **Markup passed to `Html.unsafe` is outside the guarantee.** The compiler does not sanitise
  HTML. If you pass `Html.unsafe` markup that a user wrote, it is yours to have made safe.
- **Script the page itself loads is outside what the compiler sees.** An asset that reads
  `location.hash` and writes it into the page can be an injection (DOM-based XSS) that no
  template check can find. The same goes for a script that reads a JSON data block and writes
  what it finds into the page with `innerHTML`: the block is safe data, and what the script
  does with it is yours.
- **An attacker-chosen `id` or `name` can clobber DOM globals.** Escaping does not prevent it.
  It is noted here, not solved.
- **`Href` allows any `http` or `https` host.** A link to a hostile site is possible when a
  value chooses the whole URL. That is not script injection, but it is not nothing.
- **In a partial URL, a value of `.` or `..` that fills a whole path segment** moves the URL to
  another path on the same origin.
- **`Html.unsafe` in a dependency is trusted** once your project allows the gate. The listing
  below makes it visible, not safe.

A [computed Content-Security-Policy](/reference/http/#a-computed-policy) (`csp: computed`) adds
a second layer, and it has limits of its own:

- **`'self'` allows any script served from your own origin.** If a route of the same origin
  serves a file a user uploaded, a script tag can point at it. The policy does not know which
  files are yours.
- **A hash allows that text on every page of the service.** The same inline script text is
  listed once, so a script you meant for one page runs on another page that carries it, or
  that an attacker can get it into.
- **DOM-based XSS is not covered.** A listed script that writes attacker-chosen text into the
  page with `innerHTML` is allowed to run, since it is a script you wrote.
- **Inline code the compiler did not see is blocked, not allowed.** A `<script>` in markup made
  with `Html.unsafe`, or in a page returned as `Raw`, has no hash, so a browser refuses it.
  That is the policy working; it is also a page that stops working until the script moves to a
  file.

## `Html.unsafe` and the listing

Some markup is only known when the program runs, such as rendered Markdown or a field from a
content system. `Html.unsafe(markup, reason)` makes `Html` from a string with no escape. It is
the one such door, and it is built to be seen:

- the reason is a string literal, written at the call, so it is in the review of the change
  that adds it;
- a call whose markup is a literal gets a hint to write `html"…"` instead, which is checked;
- `bynk check --unsafe-html` prints every call in the build, grouped by package with your
  project's own first, with its file, line and reason. A call in a dependency is listed under
  the dependency's name.

That listing is how a reviewer answers "where in this service can unchecked markup reach a
page?" in one command. It does not make any of the calls safe; it makes sure none is hidden.

## Rewriting markup you did not build

A service that forwards an upstream's page may want to change it on the way: add a stylesheet, set a
script nonce, upgrade a link. The experimental `bynk.html.rewriter` unit builds a rewriter for that,
and it keeps the same guarantee: a rewriter's changes are `Edit` values whose markup is `Html` and
whose URLs are `Href`s, so neither a string of markup nor a `javascript:` URL gets in unchecked. The
rest is checked when the program is, not when a page flows through it:

- an attribute name is written out, and `on…`, `srcdoc`, `style` and every URL attribute cannot be set
  from a string (a URL goes in as an `Href`);
- a selector is written out and must be in the grammar the engine takes;
- the edits are constants, so what a rewriter does does not depend on the request;
- a rewriter is a built-in value, made only by `HtmlRewriter.empty().on(…)`, and kept where it is built:
  it cannot be a record field, stored or sent, so none of this can be bypassed.

When an edit depends on the page, it goes in a callback, a pure function from the element to the edits:

```bynk,fragment
HtmlRewriter.empty().handle("a[href]", (el) => {
  if el.attr("href").map((h) => h.startsWith("http://")).getOrElse(false) {
    [Edit.SetAttr("rel", "noopener")]
  } else {
    []
  }
})
```

A callback cannot wait on a capability, so **do the effect first, then close over the result**: fetch the banner
text, then build the rewriter with a callback that uses it. The rewriter stays in that function, as a function
value does, and `rewriter.transform(page)` runs it over the bytes. A callback may not put content inside a
`<script>` or `<style>` (raw text), may not edit an attribute that decides how its element is read (a `<meta
http-equiv>`, a `<script type>`) or one on an SVG element, and sees an attribute's value as a browser reads it, so
`java&Tab;script&colon;` is `javascript:` to it as it is to the page. When an edit meets an element it may not touch, `transform` answers `Err(Refused(…))`, which the program can handle; it is
the page, not the program, that decided which elements a selector reached. A value it sets is text: `&#106;avascript:` is
written as those characters, not as a `j`.

See the [reference](/reference/bynk-capabilities/#rewriting-html-htmlrewriter-experimental).

**See also:** [Serve a page from an HTML file](/book/guides/entry-points/serve-a-page/),
[Reference — `bynk.html`](/reference/bynk-capabilities/#html-escaping-bynkhtml),
[Reference — Embedded text and templates](/reference/embeds/).
