---
title: "Serve a page from an HTML file"
---
**Goal:** keep a page's markup in its own `.html` file, fill in the parts that
change, and serve it from an HTTP handler, with every filled-in value escaped
for the place it lands in and no escaping written by hand.

A page built from string literals gets hard to read quickly: markup, escaping
and logic share one line, and one forgotten escape is a cross-site scripting
hole. A [`template`](/reference/embeds/#templates) keeps the static markup in a
real HTML file, and the compiler reads that file the way a browser would, so it
knows what each placeholder sits in and escapes accordingly.

> **Experimental.** Typed HTML is behind `bynk.html.typed` in
> `[unstable] allow` in `bynk.toml`, and needs `uses bynk.html`. See
> [Understand HTML safety](/book/concepts/html/understand-html-safety/) for what
> it guarantees.

## The page shell

Put the HTML in `embeds/page.html`. A placeholder is `\(name)`:

```html
<!doctype html>
<html lang="en">
<head>
	<meta charset="utf-8">
	<title>\(title)</title>
	<link rel="stylesheet" href="\(style)">
</head>
<body>
	<h1>\(title)</h1>
	<a href="\(home)">Home</a>
	\(content)
</body>
</html>
```

The file is ordinary HTML, so an editor highlights it and a browser can open it.
Nothing in it is a convention of this guide: `\(name)` is the one placeholder
form, and the compiler decides what each one may be filled with from where it
sits.

## Declare the fields and the template

The fields are a record. The stylesheet is an [asset](/reference/assets/), so the
page links a real, content-hashed URL, and it is named in the placeholder
without being a field:

```bynk,fragment
commons app.page

uses bynk.html

asset style = "assets/page.css"

---
What the page shell needs.
---
type PageFields = {
	title: String,
	home: Href,
	content: Html,
}

template shell: PageFields = "embeds/page.html"

fn render(title: String, content: Html) -> Html {
	shell.fill(PageFields { title: title, home: Href.root(), content: content })
}
```

Each placeholder is judged by where it is:

- `\(title)` is in text, twice, so a `String` is accepted, and escaped as text.
- `\(home)` is the whole value of `href`, so it takes an `Href`, a URL checked
  once where it was made. A `String` there is a compile error, and the message
  says how to fix it.
- `\(content)` is element text, so it takes `Html` as it stands.
- `\(style)` is in a stylesheet link, which loads code, so it names the asset
  and is filled at compile time; a field is refused there.

A placeholder that names nothing (`\(titel)`) is an error with the nearest field
named, and so is a field that no placeholder uses.

## Links come from `Href`

A URL a page links to is an `Href`, never a `String`. `Href.of(s)` is the one way
to make one from text, and it returns `None` for `javascript:`, for any scheme
but `http`, `https`, `mailto` and `tel`, for a leading `//`, and for a string with an ASCII
control character, a space or a backslash in it (encode a raw space in a query first):

```bynk,allow=bynk.html.typed
commons app.links

uses bynk.html

fn nextLink(next: String) -> Option[Href] {
	Href.of(next)
}

fn home() -> Href {
	Href.root()
}
```

After a fixed prefix a value is a scalar, and the compiler percent-encodes it, so
`href="/orders/\(id)"` takes a `String` that cannot add a `/`, a query, a fragment or a host.
A value of `.` or `..` is still a dot segment, a
[known limit](/book/concepts/html/understand-html-safety/#what-it-does-not-cover).

## Markup in code

For a small piece of markup, an `html"…"` fragment in code is checked the same
way, and a hole is an expression:

```bynk,allow=bynk.html.typed
commons app.fragments

uses bynk.html

type Item = {
	name: String,
	link: Href,
}

fn row(item: Item) -> Html {
	html"<li><a href=\"\(item.link)\">\(item.name)</a></li>"
}

fn list(items: List[Item]) -> Html {
	if items.isEmpty() {
		html"<p>Nothing yet.</p>"
	} else {
		Html.join([html"<ul>", Html.join(items.map(row)), html"</ul>"])
	}
}

fn card(title: String, body: Html) -> Html {
	html"""
	<section class="card">
		<h2>\(title)</h2>
		\(body)
	</section>
	"""
}
```

A fragment starts in element text and has to end there, so a fragment can be placed
anywhere in a page without changing how the rest of it is read. `Html.join` puts
fragments one after the other, `Html.text(s)` is a string as text, and
`Html.empty()` is nothing.

## What the compiler refuses

A placeholder in a place where no escape is enough is an error, not a guess. An
unquoted attribute value could be ended by a space in the value, so it is refused:

```bynk,fail=bynk.template.unquoted_attribute,allow=bynk.html.typed
commons app.refused

uses bynk.html

fn image(alt: String) -> Html {
	html"<img alt=\(alt)>"
}
```

Quote the value (`alt="\(alt)"`) and it compiles; in a template file the editor offers that
as a quick fix. The same goes for a placeholder in `<script>`, in a `style` attribute, in an
`on*` handler, in a comment or in a tag name: the code names the rule, and
[the reference lists every one](/reference/spec/static-semantics/#templates).

## Data for a script

A script cannot take a placeholder, but a page often needs to hand its script some data. Put
the data in a JSON data block, a `<script>` whose type is `application/json` (or
`application/ld+json`, for structured data a search engine reads), and let the script read it.
The block's whole body is one placeholder, and its value is any value with a JSON codec: a
record, a list, a scalar. It is written as JSON, with `<`, `>`, `&` and the line separators
written as `\u` escapes, so a string such as `</script><script>` stays one string:

```bynk,allow=bynk.html.typed
commons app.data

uses bynk.html

type Product = {
	name: String,
	price: Int,
}

fn productData(p: Product) -> Html {
	html"<script type=\"application/json\" id=\"product\">\(p)</script>"
}
```

The script reads it with `JSON.parse(document.getElementById("product").textContent)`. The type
must be exactly `application/json` or `application/ld+json`, the body only the placeholder, and a
value with no JSON codec, such as an `Html`, is refused with
[`bynk.template.json_not_codable`](/reference/diagnostics/bynk.template.json_not_codable/). A
script with any other type, a `module` or an import map say, is code, and takes no placeholder.

## When you have markup you cannot write out

Markup that is only known when the program runs, such as rendered Markdown, cannot be a
fragment. `Html.unsafe(markup, reason)` makes `Html` from a `String` with no escape, and
the reason is a string literal written at the call, so it is in review:

```bynk,allow=bynk.html.typed
commons app.markdown

uses bynk.html

fn rendered(markup: String) -> Html {
	Html.unsafe(markup, "markdown the editor wrote, rendered by our own renderer")
}
```

It is the one such door, and `bynk check --unsafe-html` lists every call in the build with its
file, line and reason. Read [Understand HTML
safety](/book/concepts/html/understand-html-safety/) before you reach for it.

## Serve it

A handler answers the page with `Page`, which takes an `Html` and nothing else. The content type
is fixed at `text/html; charset=utf-8`, so there is no bytes conversion to write and no content
type to get wrong, and a `String` is a compile error, because it has not been checked:

```bynk,allow=bynk.html.typed
context app.web

uses bynk.html

service web from http {
	on GET("/hello/:name") (name: String) -> Effect[HttpResult[()]] by Visitor {
		Page(html"<h1>Hello, \(name)</h1>")
	}
}
```

A page you build in a function, or fill from a template, is the same: `Page(render("Home", content))`.

An error page is `PageError(status, html)`. The status is the name of a 4xx or 5xx, as for
`RawError`, so an error page can never answer `200`:

```bynk,allow=bynk.html.typed
context app.errors

uses bynk.html

service web from http {
	on GET("/missing") () -> Effect[HttpResult[()]] by Visitor {
		PageError(NotFound, html"<h1>Not found</h1>")
	}
}
```

`Page` and `PageError` share `HttpResult[()]` with every other answer, so one handler can return
a page on one branch and a JSON error on another. A page you do not build with `html"…"` or a
template, because it is bytes you were handed, is still a `Raw` result with a content type you
write. `Page` is for markup the compiler has checked.

## What a page gets by default

A response served as `text/html` is a page, and a page can be framed by any other site
and leaks its address in `Referer`. So the router adds two headers to it, with nothing for
you to write:

- `Content-Security-Policy: frame-ancestors 'none'`, so no site can frame it;
- `Referrer-Policy: strict-origin-when-cross-origin`.

`Page` and `PageError` get them like any `text/html` answer, and so does a page you return as
`Raw`. A JSON response from the same service is not touched. If a page is meant to be embedded,
name the embedder in a `security { }` section on the service; `referrerPolicy` and a whole
`csp` go there too (and `csp: computed`, [below](#lock-scripts-down-with-a-computed-policy)):

```bynk,fragment
service site from http by Visitor {
	security {
		frameAncestors: ["https://partner.example"],
		referrerPolicy: noReferrer,
	}

	on GET("/partner") () -> Effect[HttpResult[()]] {
		Raw(Bytes.fromUtf8("<p>for the partner</p>"), "text/html")
	}
}
```

The same two defaults cover an HTML error page you return with `PageError` or `RawError`. See
[HTTP — Security headers](/reference/http/#security-headers) for every field.

## Lock scripts down with a computed policy

A page's inline scripts and styles are in markup the compiler has read, so it can write the
`Content-Security-Policy` for you. Name it in the service's `security` section:

```bynk,fragment
service web from http {
	security { csp: computed }

	on GET("/") () -> Effect[HttpResult[()]] by Visitor {
		Page(home())
	}
}
```

The service now sends `script-src 'self'` and `style-src 'self'` with the SHA-256 of each inline
`<script>` and `<style>` in its templates and fragments, and the commons it uses. A browser runs those
and refuses any other inline code. It also sends `object-src 'none'` and `base-uri 'none'`, and the
framing rule from the previous section. Nothing is listed by hand: change a script and the hash changes
with it. A [JSON data block](#data-for-a-script) is not code and needs no hash.

A few things stop working under it, because they are inline code the compiler cannot hash: a `style`
attribute, an `onclick` and the other event handlers, a `<base href>`, an `<object>` or `<embed>`, an
inline `speculationrules` script, and any script or style inside `Html.unsafe` markup or a `Raw` page.
Move them out: a `<style>` or stylesheet file for a `style` attribute, an `addEventListener` call in a
script for a handler. `bynk check --unsafe-html` finds them for you:

```text
$ bynk check --unsafe-html
…
3 constructs blocked by `csp: computed` in this build

shop.web.site
  embeds/page.html:9:1: a `style` attribute
  embeds/page.html:10:2: the event handler `onclick`
  src/shop/page.bynk:16:2: `Html.unsafe` markup, which the compiler does not read: "…"
```

The policy covers scripts and styles, not the rest of the page: images, `fetch` and frames are
unrestricted, and a script from another origin is blocked. If a page needs one, write the whole `csp`
as a string instead. See [HTTP: a computed policy](/reference/http/#a-computed-policy) for every rule,
and [Understand HTML safety](/book/concepts/html/understand-html-safety/#what-it-does-not-cover) for
what the policy does not protect against.

## Caching a page

A page is cached the way a `Raw` body is, and no more. A `GET` page of at most 1 MiB carries a
weak `ETag`, and a client that sends it back in `If-None-Match` gets a `304` with no body. A
page carries no `Cache-Control` of its own, so it is not stored by a shared cache unless you opt
in with `@cache(maxAge: …, scope: public)`; `@cache` alone is `private`. An error page carries no
`ETag`.

A weak-`ETag` revalidation answers `304` only while the page is unchanged: the tag is a hash of the
body, so a client that sends back the tag it was given gets a `304` until the page changes. It saves
the transfer, not the work of building the page. The tag is a short hash that anyone able to guess
the body can compute, not a secret, so it does not make a per-user page private: that is what
`scope: private` and the credentialed default are for.

## Test it

`Html` is not data, so a test asserts on a page through its text. A unit suite calls the page's
functions and checks what came out, including that a hostile value is escaped. A test that calls
a route matches the answer as `Page(h)`, and `h.toString()` is the markup:

```bynk,fragment
suite app.web {
	case "the page escapes its title" {
		let page = render("<b>Home</b>", Html.empty())
		expect page.toString().contains("<title>&lt;b&gt;Home&lt;/b&gt;</title>")
	}

	case "the hello route answers a page" {
		let r <- web.GET("/hello/:name", "world")
		match r {
			Page(h) => expect h.toString().contains("Hello, world"),
			_ => expect false,
		}
	}
}
```

**See also:** [Understand HTML safety](/book/concepts/html/understand-html-safety/),
[Reference — Embedded text and templates](/reference/embeds/),
[`bynk.html`](/reference/bynk-capabilities/#html-escaping-bynkhtml),
[Static assets](/reference/assets/).
