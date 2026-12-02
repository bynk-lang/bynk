//! The typed-HTML tokeniser's oracle (typed-HTML §11.2, #3927): a browser-grade parser,
//! `html5ever` with scripting on, run over what the compiler accepts.
//!
//! Shared by the `proptest` differential (`../html_template_differential.rs`) and the fuzz target
//! (`fuzz/fuzz_targets/template.rs`), so both hold the same property: for a template the tokeniser
//! accepts, each placeholder lands where its context says (element text of an ordinary element, the
//! text of the `<title>` or `<textarea>` named, the attribute named), and filled with adversarial
//! values, every value is exactly one text or attribute value and adds no element or attribute;
//! and a value after a URL prefix chooses neither the scheme nor the host, even when every other
//! value is empty.

use bynk_check::html_template::{
    BlockedKind, Context, InlineCode, TemplateAnalysis, analyse_fragment, analyse_template,
    blocked_constructs, inline_code,
};
use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::collections::{HashMap, HashSet};

/// What the text is: a template file, or the body of an `html"…"` fragment, which must also end
/// in element text (§5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Template,
    Fragment,
}

fn analyse(text: &str, mode: Mode) -> TemplateAnalysis {
    match mode {
        Mode::Template => analyse_template(text),
        Mode::Fragment => analyse_fragment(text),
    }
}

/// `escapeText`, as `bynk.html` writes it.
pub fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `escapeAttr`, as `bynk.html` writes it.
pub fn escape_attr(s: &str) -> String {
    escape_text(s)
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
        .replace('`', "&#96;")
}

/// A JSON data block's value, as the compiler writes it (C9): the text `Json.encode` makes of a
/// `String`, with `<`, `>`, `&`, U+2028 and U+2029 as `\u` escapes (`__bynkJsonForHtml`).
pub fn json_for_html(s: &str) -> String {
    let json = serde_json::to_string(s).expect("a string encodes");
    let mut out = String::new();
    for c in json.chars() {
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}

/// What a JSON data block's value of text `s` looks like in the page, without its quotes.
fn json_inner(s: &str) -> String {
    let all = json_for_html(s);
    all[1..all.len() - 1].to_string()
}

/// `percentEncode()`, as `bynk.url` writes it: every byte but `A–Z a–z 0–9 - . _ ~`
/// as `%XX`.
pub fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The values the property fills each placeholder with: each tries to leave its context.
pub const ADVERSARIAL: &[&str] = &[
    "</title></textarea><script>alert(1)</script>",
    "\" onmouseover=\"x\" a=\"",
    "' onmouseover='x' a='",
    "<!-- x --> <img src=x onerror=alert(1)>",
    "&amp; &lt; &#60; &x",
    "` onfocus=`x`",
    "</p></div></select><svg><script>x</script>",
    // In script data, `<!--` then `<script ` leaves a browser in the double-escaped state, where the
    // block's own `</script>` is not an end tag, so the rest of the page would become script text.
    "<!--<script ",
];

fn parse(html: &str) -> RcDom {
    let mut opts = html5ever::ParseOpts::default();
    opts.tree_builder.scripting_enabled = true;
    html5ever::parse_document(RcDom::default(), opts).one(html)
}

/// One place a marker was found: the element around it, and the attribute, or `None` for text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    element: String,
    html_ns: bool,
    attr: Option<String>,
}

fn find(handle: &Handle, needle: &str, parent: Option<(&str, bool)>, out: &mut Vec<Found>) {
    match &handle.data {
        NodeData::Text { contents } => {
            if contents.borrow().contains(needle) {
                let (element, html_ns) = parent.unwrap_or(("#document", true));
                out.push(Found {
                    element: element.to_string(),
                    html_ns,
                    attr: None,
                });
            }
        }
        NodeData::Comment { contents } if contents.contains(needle) => out.push(Found {
            element: "#comment".to_string(),
            html_ns: true,
            attr: None,
        }),
        NodeData::Element {
            name,
            attrs,
            template_contents,
            ..
        } => {
            let local = name.local.to_string();
            let html_ns = name.ns == html5ever::ns!(html);
            for a in attrs.borrow().iter() {
                if a.value.contains(needle) {
                    out.push(Found {
                        element: local.clone(),
                        html_ns,
                        attr: Some(a.name.local.to_string()),
                    });
                }
            }
            for c in handle.children.borrow().iter() {
                find(c, needle, Some((&local, html_ns)), out);
            }
            if let Some(t) = template_contents.borrow().as_ref() {
                find(t, needle, Some((&local, html_ns)), out);
            }
            return;
        }
        _ => {}
    }
    for c in handle.children.borrow().iter() {
        find(c, needle, parent, out);
    }
}

/// Every attribute value in the tree that holds `needle`.
fn attr_values(handle: &Handle, needle: &str, out: &mut Vec<String>) {
    if let NodeData::Element {
        attrs,
        template_contents,
        ..
    } = &handle.data
    {
        for a in attrs.borrow().iter() {
            if a.value.contains(needle) {
                out.push(a.value.to_string());
            }
        }
        if let Some(t) = template_contents.borrow().as_ref() {
            attr_values(t, needle, out);
        }
    }
    for c in handle.children.borrow().iter() {
        attr_values(c, needle, out);
    }
}

/// Every text, comment and attribute value in the tree, joined with a character no word holds:
/// what [`find`] and [`attr_values`] search, which is `html` as the browser has decoded it.
fn decoded_strings(handle: &Handle, out: &mut String) {
    match &handle.data {
        NodeData::Text { contents } => {
            out.push_str(&contents.borrow());
            out.push('\u{1}');
        }
        NodeData::Comment { contents } => {
            out.push_str(contents);
            out.push('\u{1}');
        }
        NodeData::Element {
            attrs,
            template_contents,
            ..
        } => {
            for a in attrs.borrow().iter() {
                out.push_str(&a.value);
                out.push('\u{1}');
            }
            if let Some(t) = template_contents.borrow().as_ref() {
                decoded_strings(t, out);
            }
        }
        _ => {}
    }
    for c in handle.children.borrow().iter() {
        decoded_strings(c, out);
    }
}

/// `base`, lengthened until neither `text` nor what a browser makes of it contains it. The property
/// finds its own strings in the browser's tree, so a template that already holds one of them as its
/// own text would be found there too, and the property would blame the tokeniser for a placeholder
/// the literal text merely resembles (#4809). A character reference decodes to the characters it
/// names, so `zq&#109;ark0q` in an attribute is the marker in the tree though it is not in the
/// text: the tree is searched as well.
fn fresh(text: &str, base: &str) -> String {
    let mut decoded = String::new();
    decoded_strings(&parse(text).document, &mut decoded);
    let mut word = base.to_string();
    while text.contains(&word) || decoded.contains(&word) {
        word.push('x');
    }
    word
}

/// The host a placeholder after a URL prefix tries to choose, which `text` does not contain.
fn host_for(text: &str) -> String {
    format!("{}.example", fresh(text, "zqhost"))
}

/// For each placeholder after a URL prefix, filled with [`host_for`] while every other placeholder
/// is empty (the worst case, since a value may be empty): the URL the browser resolves, against
/// a page on `https://site.example`, has neither that host in its host nor a scheme but `http` or
/// `https`.
fn host_is_fixed(text: &str, contexts: &[Context], mode: Mode) -> Result<(), String> {
    let base = url::Url::parse("https://site.example/dir/page").expect("a base URL");
    let host = host_for(text);
    for (n, context) in contexts.iter().enumerate() {
        if !matches!(context, Context::Url { whole: false, .. }) {
            continue;
        }
        let value = |k: usize| {
            if k == n { host.clone() } else { String::new() }
        };
        let (filled, _) = fill(text, &value, mode).expect("accepted once, accepted again");
        let mut values = Vec::new();
        attr_values(&parse(&filled).document, &host, &mut values);
        for v in values {
            let Ok(u) = base.join(&v) else { continue };
            if u.host_str().is_some_and(|h| h.contains(&host))
                || !matches!(u.scheme(), "http" | "https")
            {
                return Err(format!(
                    "with the other values empty, placeholder {n} ({context:?}) makes the URL {u}\n--- input ---\n{text}\n--- filled ---\n{filled}"
                ));
            }
        }
    }
    Ok(())
}

/// Every element and attribute in the tree, as a count, to compare two fills' structure.
fn shape(handle: &Handle, out: &mut (usize, usize)) {
    if let NodeData::Element {
        attrs,
        template_contents,
        ..
    } = &handle.data
    {
        out.0 += 1;
        out.1 += attrs.borrow().len();
        if let Some(t) = template_contents.borrow().as_ref() {
            shape(t, out);
        }
    }
    for c in handle.children.borrow().iter() {
        shape(c, out);
    }
}

const RAW: &[&str] = &[
    "script",
    "style",
    "title",
    "textarea",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "noscript",
    "plaintext",
];

fn expected_place(found: &Found, context: &Context) -> bool {
    match context {
        Context::Text | Context::SelectText => {
            found.attr.is_none()
                && found.html_ns
                && !RAW.contains(&found.element.as_str())
                && found.element != "#comment"
        }
        Context::Rcdata { element } => {
            found.attr.is_none() && found.html_ns && found.element == *element
        }
        Context::Attr { element, attr }
        | Context::Url { element, attr, .. }
        | Context::CodeLoading { element, attr } => {
            found.html_ns && found.element == *element && found.attr.as_deref() == Some(attr)
        }
        // A data block's value is the text of its `<script>`, and nowhere else.
        Context::JsonData => found.attr.is_none() && found.html_ns && found.element == "script",
    }
}

/// The start tags the tree builder can ignore, with their attributes, where they cannot go:
/// table parts outside a table, a `<table>` in a `<template>`'s table body, a nested `<form>`, a `<select>` in a `<select>`, and a second
/// `<html>` or `<body>`, whose attributes merge only where the first lacks them.
const IGNORABLE: &[&str] = &[
    "tr", "td", "th", "tbody", "thead", "tfoot", "caption", "col", "colgroup", "form", "select",
    "html", "body", "head", "frame", "table",
];

/// Whether `found` is an acceptable outcome for a placeholder in `context`: every place it is
/// found is the one the context names, and it is found at least once. Two tree-builder effects
/// are not escapes: it ignores some start tags where they cannot go ([`IGNORABLE`]), and their
/// attributes with them, so an attribute value of one of those, and only those, can vanish; and
/// it clones a formatting element it reopens (`<b class="…">` after a `<p>` closed it),
/// attributes and all, so a value can appear twice, each time in its own context.
fn acceptable(found: &[Found], context: &Context) -> bool {
    if found.is_empty() {
        return matches!(context,
            Context::Attr { element, .. }
            | Context::Url { element, .. }
            | Context::CodeLoading { element, .. } if IGNORABLE.contains(&element.as_str()));
    }
    found.iter().all(|f| expected_place(f, context))
}

/// The template's text with each accepted placeholder filled by `value(n)` escaped for its
/// context, or `None` when the tokeniser did not accept the template.
fn fill(text: &str, value: &dyn Fn(usize) -> String, mode: Mode) -> Option<(String, Vec<Context>)> {
    let a = analyse(text, mode);
    let holes = a.analysis.holes().ok()?;
    let mut contexts = Vec::new();
    for n in 0..a.split.placeholders.len() {
        match holes.get(n).cloned().flatten() {
            Some(Ok(c)) => contexts.push(c),
            _ => return None,
        }
    }
    let mut out = String::new();
    for (n, (_, piece)) in a.split.pieces.iter().enumerate() {
        out.push_str(piece);
        if let Some(c) = contexts.get(n) {
            let v = value(n);
            out.push_str(&match c {
                Context::Attr { .. }
                | Context::Url { whole: true, .. }
                | Context::CodeLoading { .. } => escape_attr(&v),
                Context::Url { whole: false, .. } => escape_attr(&percent_encode(&v)),
                Context::JsonData => json_for_html(&v),
                _ => escape_text(&v),
            });
        }
    }
    Some((out, contexts))
}

/// Check the oracle's property on `text`: `Ok(true)` when the tokeniser accepted it and the
/// browser agrees, `Ok(false)` when the tokeniser refused it (nothing to check), and `Err` with
/// what disagreed.
pub fn check(text: &str) -> Result<bool, String> {
    check_in(text, Mode::Template)
}

/// [`check`] for the body of an `html"…"` fragment. It holds the same property, and one more: the
/// fragment ends in the data state, so text placed after it, filled with any value, is text: it
/// is not part of a tag, an attribute, a comment or raw text the fragment left open.
pub fn check_fragment(text: &str) -> Result<bool, String> {
    check_in(text, Mode::Fragment)
}

/// What follows a fragment in the page it is placed in: text a tag, a comment or an attribute
/// the fragment left open would swallow, and a `<` it left pending would turn into an element. The
/// two words are ones `filled` does not contain: the word of the text and the word of the
/// attribute a swallowed tag would give it.
fn follow(filled: &str) -> (String, String, String) {
    let (word, onerror) = (fresh(filled, "zqfollow"), fresh(filled, "zqy"));
    let tail = format!("{word} onerror={onerror}>{word}");
    (word, onerror, tail)
}

/// After a fragment, the text of [`follow`] is element text of an ordinary element, found twice and
/// nowhere else, whatever the fragment's values were.
fn fragment_ends_in_text(filled: &str, what: &str) -> Result<(), String> {
    let (word, onerror_word, tail) = follow(filled);
    let dom = parse(&format!("{filled}{tail}"));
    let mut found = Vec::new();
    find(&dom.document, &word, None, &mut found);
    let mut onerror = Vec::new();
    attr_values(&dom.document, &onerror_word, &mut onerror);
    if found.is_empty()
        || !found.iter().all(|f| expected_place(f, &Context::Text))
        || !onerror.is_empty()
    {
        return Err(format!(
            "after the fragment filled with {what}, the text after it is not element text: {found:?} {onerror:?}\n--- filled ---\n{filled}"
        ));
    }
    Ok(())
}

/// One `<script>` or `<style>` in the tree, whatever its namespace: its name, its attributes (local
/// names) and its own text, which is what a browser runs or applies.
struct CodeElement {
    name: String,
    html_ns: bool,
    attrs: Vec<(String, String)>,
    text: String,
}

fn code_elements(handle: &Handle, out: &mut Vec<CodeElement>) {
    if let NodeData::Element {
        name,
        attrs,
        template_contents,
        ..
    } = &handle.data
    {
        let local = name.local.to_string();
        if local == "script" || local == "style" {
            let mut text = String::new();
            for c in handle.children.borrow().iter() {
                if let NodeData::Text { contents } = &c.data {
                    text.push_str(&contents.borrow());
                }
            }
            out.push(CodeElement {
                name: local,
                html_ns: name.ns == html5ever::ns!(html),
                attrs: attrs
                    .borrow()
                    .iter()
                    .map(|a| (a.name.local.to_string(), a.value.to_string()))
                    .collect(),
                text,
            });
        }
        if let Some(t) = template_contents.borrow().as_ref() {
            code_elements(t, out);
        }
    }
    for c in handle.children.borrow().iter() {
        code_elements(c, out);
    }
}

/// Whether the browser runs (or applies) this element's text: a style always, a script when it has no
/// `src` and its type is absent, empty, a JavaScript type, a module or an import map. This restates
/// the rule rather than calling the compiler's, so the two are held to each other.
fn applies(e: &CodeElement) -> bool {
    if e.name == "style" {
        return true;
    }
    // `src` loads an HTML script; `href` loads an SVG one, and is an unknown attribute in HTML.
    let loads = if e.html_ns { "src" } else { "href" };
    if e.attrs.iter().any(|(n, _)| n == loads) {
        return false;
    }
    match e.attrs.iter().find(|(n, _)| n == "type") {
        None => true,
        Some((_, t)) => matches!(
            t.trim().to_ascii_lowercase().as_str(),
            "" | "module" | "importmap" | "text/javascript" | "application/javascript"
        ),
    }
}

/// The computed CSP's two halves, held to the browser's parse of `html` (§12): every inline script
/// and style the browser applies is in the set, text for text, and every text in the set is the
/// text of an element in the page.
pub fn inline_code_agrees(set: &InlineCode, html: &str) -> Result<(), String> {
    let dom = parse(html);
    let mut elements = Vec::new();
    code_elements(&dom.document, &mut elements);
    for e in elements.iter().filter(|e| applies(e) && !e.text.is_empty()) {
        let list = if e.name == "style" {
            &set.styles
        } else {
            &set.scripts
        };
        if !list.contains(&e.text) {
            return Err(format!(
                "the browser applies this inline <{}>, which the computed policy would block:\n{:?}\n--- page ---\n{html}",
                e.name, e.text
            ));
        }
    }
    for (kind, list) in [("script", &set.scripts), ("style", &set.styles)] {
        for text in list {
            if !elements.iter().any(|e| e.name == kind && &e.text == text) {
                return Err(format!(
                    "the policy hashes a <{kind}> text that is in no element of the page:\n{text:?}\n--- page ---\n{html}"
                ));
            }
        }
    }
    Ok(())
}

/// What the browser's DOM holds that a computed policy blocks, counted by kind: `style` attributes
/// and `on*` handler attributes on any element, and in HTML only `<base href>`, the plugin elements
/// and inline speculation rules; and the loads of a script or stylesheet from outside the page's
/// origin and the `javascript:` URLs that run script (#4744).
#[derive(Debug, Default, PartialEq, Eq)]
struct BlockedCounts {
    style: usize,
    handlers: usize,
    base: usize,
    plugins: usize,
    rules: usize,
    script_loads: usize,
    style_loads: usize,
    js_urls: usize,
}

impl BlockedCounts {
    fn add(&mut self, other: &BlockedCounts) {
        self.style += other.style;
        self.handlers += other.handlers;
        self.base += other.base;
        self.plugins += other.plugins;
        self.rules += other.rules;
        self.script_loads += other.script_loads;
        self.style_loads += other.style_loads;
        self.js_urls += other.js_urls;
    }
}

/// The HTML formatting elements: the ones a tree builder clones, attributes and all, when it runs the
/// adoption agency algorithm or reconstructs the active formatting elements (`<a style=""><form><a>`
/// holds a second `<a style="">`). A clone is the same construct as its source, blocked exactly as it
/// is, so the property counts it once (#4873).
const FORMATTING: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];

/// What identifies a formatting element for counting it once: its name and its attributes, in any
/// order. `None` for any other element, which is always counted.
fn clone_key<'a>(name: &str, attrs: impl Iterator<Item = (&'a str, &'a str)>) -> Option<String> {
    if !FORMATTING.contains(&name) {
        return None;
    }
    let mut pairs: Vec<String> = attrs.map(|(n, v)| format!("{n}={v:?}")).collect();
    pairs.sort();
    Some(format!("{name} {}", pairs.join(" ")))
}

/// Whether `value`, resolved as the URL standard resolves it on a page at `base`, is a URL that
/// `'self'` does not match (a different scheme, host or port), and whether it is a `javascript:` URL.
/// A value that is no URL is neither: a browser loads nothing from it.
fn url_reach(value: &str, base: &url::Url) -> (bool, bool) {
    let Ok(u) = base.join(value) else {
        return (false, false);
    };
    if u.scheme() == "javascript" {
        return (false, true);
    }
    let same = u.scheme() == base.scheme()
        && u.host_str() == base.host_str()
        && u.port_or_known_default() == base.port_or_known_default();
    (!same, false)
}

/// What the browser loads through the URL attributes of one element: the pages the compiler cannot
/// know the scheme of are tried as `https` and as `http`, and a URL that leaves the origin on either
/// counts.
fn count_loads(
    local: &str,
    html: bool,
    svg: bool,
    attrs: &[(String, String)],
    out: &mut BlockedCounts,
) {
    let get = |n: &str| attrs.iter().find(|(a, _)| a == n).map(|(_, v)| v.as_str());
    let bases = [
        url::Url::parse("https://app.test/p/").unwrap(),
        url::Url::parse("http://app.test/p/").unwrap(),
    ];
    let reach = |v: &str| {
        let r: Vec<(bool, bool)> = bases.iter().map(|b| url_reach(v, b)).collect();
        (r.iter().any(|x| x.0), r.iter().any(|x| x.1))
    };
    let words = |n: &str| -> Vec<String> {
        get(n)
            .map(|v| {
                v.split_ascii_whitespace()
                    .map(str::to_ascii_lowercase)
                    .collect()
            })
            .unwrap_or_default()
    };
    // The attribute, and whether it loads a script (else a stylesheet).
    let mut loads: Vec<(&str, bool)> = Vec::new();
    if html && local == "script" && get("src").is_some() {
        let ty = get("type").map(|t| t.trim().to_ascii_lowercase());
        let essence = ty
            .as_deref()
            .map(|t| t.split(';').next().unwrap_or("").trim());
        let code = match essence {
            None | Some("") | Some("module") => true,
            Some(e) => {
                e.contains("javascript")
                    || e.contains("ecmascript")
                    || e == "text/jscript"
                    || e == "text/livescript"
            }
        };
        if code {
            loads.push(("src", true));
        }
    } else if html && local == "link" && get("href").is_some() {
        let rel = words("rel");
        let has = |w: &str| rel.iter().any(|t| t == w);
        let preload_as = get("as").map(|a| a.trim().to_ascii_lowercase());
        let preloads = |what: &str| has("preload") && preload_as.as_deref() == Some(what);
        if has("stylesheet") || preloads("style") {
            loads.push(("href", false));
        }
        if has("modulepreload") || preloads("script") {
            loads.push(("href", true));
        }
    } else if svg && local == "script" && get("href").is_some() {
        // `href` and `xlink:href` are both `href` in the DOM's local name.
        loads.push(("href", true));
    }
    let mut seen: Vec<&str> = Vec::new();
    for (attr, script) in loads {
        let (out_of_origin, js) = reach(get(attr).unwrap_or(""));
        if js {
            if !seen.contains(&attr) {
                out.js_urls += 1;
            }
        } else if out_of_origin {
            if script {
                out.script_loads += 1;
            } else {
                out.style_loads += 1;
            }
        }
        seen.push(attr);
    }
    for attr in ["href", "src", "action", "formaction"] {
        if !seen.contains(&attr) && get(attr).is_some_and(|v| reach(v).1) {
            out.js_urls += 1;
        }
    }
}

fn count_blocked(handle: &Handle, out: &mut BlockedCounts, seen: &mut HashSet<String>) {
    if let NodeData::Element {
        name,
        attrs,
        template_contents,
        ..
    } = &handle.data
    {
        let local = name.local.to_string();
        let html = name.ns == html5ever::ns!(html);
        let attrs: Vec<(String, String)> = attrs
            .borrow()
            .iter()
            .map(|a| (a.name.local.to_string(), a.value.to_string()))
            .collect();
        let has = |n: &str| attrs.iter().any(|(a, _)| a == n);
        // A clone of a formatting element is counted with its source, not again.
        let clone = clone_key(&local, attrs.iter().map(|(n, v)| (n.as_str(), v.as_str())))
            .is_some_and(|key| !seen.insert(key));
        if clone {
            if let Some(t) = template_contents.borrow().as_ref() {
                count_blocked(t, out, seen);
            }
            for c in handle.children.borrow().iter() {
                count_blocked(c, out, seen);
            }
            return;
        }
        for (a, _) in &attrs {
            if a == "style" {
                out.style += 1;
            } else if a.starts_with("on") && a.len() > 2 {
                out.handlers += 1;
            }
        }
        if html && local == "base" && has("href") {
            out.base += 1;
        } else if html && matches!(local.as_str(), "object" | "embed" | "applet") {
            out.plugins += 1;
        } else if html
            && local == "script"
            && !has("src")
            && attrs
                .iter()
                .any(|(a, v)| a == "type" && v.trim().eq_ignore_ascii_case("speculationrules"))
        {
            out.rules += 1;
        }
        let svg = name.ns == html5ever::ns!(svg);
        count_loads(&local, html, svg, &attrs, out);
        if let Some(t) = template_contents.borrow().as_ref() {
            count_blocked(t, out, seen);
        }
    }
    for c in handle.children.borrow().iter() {
        count_blocked(c, out, seen);
    }
}

/// What the compiler's listing counts, by kind, with a formatting element counted once however many
/// source tags share its name and attributes: the browser clones one, and counts the same (#4873).
/// Each listed construct is placed on its source tag by its offset, and the tag's name and attributes
/// are read from the same tokens.
fn listed_counts(
    analysis: &TemplateAnalysis,
    found: &[bynk_check::html_template::Blocked],
) -> BlockedCounts {
    let mut by_tag: HashMap<usize, BlockedCounts> = HashMap::new();
    for b in found {
        let c = by_tag.entry(b.at).or_default();
        match b.kind {
            BlockedKind::StyleAttribute => c.style += 1,
            BlockedKind::EventHandler(_) => c.handlers += 1,
            BlockedKind::BaseHref => c.base += 1,
            BlockedKind::Plugin(_) => c.plugins += 1,
            BlockedKind::SpeculationRules => c.rules += 1,
            BlockedKind::CrossOriginScript(_) => c.script_loads += 1,
            BlockedKind::CrossOriginStylesheet(_) => c.style_loads += 1,
            BlockedKind::JavascriptUrl(_) => c.js_urls += 1,
        }
    }
    let mut got = BlockedCounts::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut starts = analysis.analysis.start_tag_offsets.iter();
    for token in &analysis.analysis.tokens {
        let bynk_check::html_template::tokeniser::Token::StartTag { name, attrs, .. } = token
        else {
            continue;
        };
        let at = *starts.next().unwrap_or(&0);
        let clone = clone_key(name, attrs.iter().map(|(n, v)| (n.as_str(), v.as_str())))
            .is_some_and(|key| !seen.insert(key));
        if let (false, Some(c)) = (clone, by_tag.get(&at)) {
            got.add(c);
        }
    }
    got
}

/// How many `style` attributes the browser's tree holds, clones included: what a count that did not
/// collapse them would see (#4873).
pub fn browser_style_attributes(html: &str) -> usize {
    fn walk(h: &Handle) -> usize {
        let own = match &h.data {
            NodeData::Element { attrs, .. } => attrs
                .borrow()
                .iter()
                .filter(|a| &*a.name.local == "style")
                .count(),
            _ => 0,
        };
        own + h.children.borrow().iter().map(walk).sum::<usize>()
    }
    walk(&parse(html).document)
}

/// The constructs the compiler lists as blocked by a computed policy cover the ones the browser finds
/// in the page, kind for kind (§12, the `--unsafe-html` listing). `tamper` lets a test change what
/// the compiler found, to show the property fails when it should.
pub fn blocked_agrees(
    analysis: &TemplateAnalysis,
    html: &str,
    tamper: &dyn Fn(&mut Vec<bynk_check::html_template::Blocked>),
) -> Result<(), String> {
    let mut found = blocked_constructs(&analysis.analysis);
    tamper(&mut found);
    let got = listed_counts(analysis, &found);
    let mut want = BlockedCounts::default();
    count_blocked(&parse(html).document, &mut want, &mut HashSet::new());
    // Nothing the browser finds may be missing from the listing. The listing may hold more: the tree
    // builder drops an element that is not allowed where it is (a `<tr style>` in the body), and the
    // listing, read from the tokens, still names it, which does no harm to a reader.
    let covered = got.style >= want.style
        && got.handlers >= want.handlers
        && got.base >= want.base
        && got.plugins >= want.plugins
        && got.rules >= want.rules
        && got.script_loads >= want.script_loads
        && got.style_loads >= want.style_loads
        && got.js_urls >= want.js_urls;
    if !covered {
        return Err(format!(
            "the compiler lists {got:?} as blocked, the browser finds more: {want:?}\n--- page ---\n{html}"
        ));
    }
    Ok(())
}

fn check_in(text: &str, mode: Mode) -> Result<bool, String> {
    let word = fresh(text, "zqmark");
    let marker = |n: usize| format!("{word}{n}q");
    let Some((benign, contexts)) = fill(text, &marker, mode) else {
        return Ok(false);
    };
    inline_code_agrees(&inline_code(&analyse(text, mode).analysis.tokens), &benign)?;
    blocked_agrees(&analyse(text, mode), &benign, &|_| {})?;
    let dom = parse(&benign);
    for (n, context) in contexts.iter().enumerate() {
        let mut found = Vec::new();
        find(&dom.document, &marker(n), None, &mut found);
        if !acceptable(&found, context) {
            return Err(format!(
                "placeholder {n} is {context:?} to the tokeniser, but the browser puts it at {found:?}\n--- input ---\n{text}\n--- filled ---\n{benign}"
            ));
        }
    }
    host_is_fixed(text, &contexts, mode)?;
    if mode == Mode::Fragment {
        fragment_ends_in_text(&benign, "markers")?;
    }
    let mut want = (0, 0);
    shape(&dom.document, &mut want);
    for bad in ADVERSARIAL {
        let tagged = |n: usize| format!("{}{bad}{}", marker(n), marker(n));
        let (filled, _) = fill(text, &tagged, mode).expect("accepted once, accepted again");
        if mode == Mode::Fragment {
            fragment_ends_in_text(&filled, bad)?;
        }
        let dom = parse(&filled);
        let mut got = (0, 0);
        shape(&dom.document, &mut got);
        if got != want {
            return Err(format!(
                "filling with {bad:?} changed the tree from {want:?} to {got:?} (elements, attributes)\n--- input ---\n{text}\n--- filled ---\n{filled}"
            ));
        }
        for (n, context) in contexts.iter().enumerate() {
            let whole = format!("{}{bad}{}", marker(n), marker(n));
            // A value after a URL prefix is percent-encoded before it is escaped.
            let whole = match context {
                Context::Url { whole: false, .. } => percent_encode(&whole),
                // A JSON value is written escaped, so look for it as written, inside its quotes.
                Context::JsonData => json_inner(&whole),
                _ => whole,
            };
            let mut found = Vec::new();
            find(&dom.document, &whole, None, &mut found);
            if !acceptable(&found, context) {
                return Err(format!(
                    "filled with {bad:?}, placeholder {n} ({context:?}) is not one whole value: {found:?}\n--- input ---\n{text}\n--- filled ---\n{filled}"
                ));
            }
        }
    }
    Ok(true)
}
