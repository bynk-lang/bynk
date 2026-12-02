//! The inline code in a piece of markup (typed-HTML track, §12): the text of every `<script>` that a
//! browser runs and every `<style>` it applies, which the computed Content-Security-Policy
//! (`security { csp: computed }`) lists by hash.
//!
//! The text is read off the tokeniser's tokens, which were made from the normalised markup, so it
//! is the text a browser puts in the element: CRLF and a lone CR are already LF, and a NUL in it was
//! refused by the tokeniser. The rule errs towards hashing. A script is left out only when its type
//! says it is data, so a browser never runs it; hashing text a browser ignores costs bytes in the
//! header and grants nothing, and leaving out text it runs would block a working page.

use super::tokeniser::{Analysis, Token};
use super::urls::{attr_text, is_javascript_url, leaves_origin};

/// The inline code of one template or fragment, each text as written, in source order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineCode {
    pub scripts: Vec<String>,
    pub styles: Vec<String>,
}

/// JavaScript MIME type essences a browser runs as a classic script (WHATWG HTML, "JavaScript MIME
/// type"), lower case.
const JS_MIME: &[&str] = &[
    "application/ecmascript",
    "application/javascript",
    "application/x-ecmascript",
    "application/x-javascript",
    "text/ecmascript",
    "text/javascript",
    "text/javascript1.0",
    "text/javascript1.1",
    "text/javascript1.2",
    "text/javascript1.3",
    "text/javascript1.4",
    "text/javascript1.5",
    "text/jscript",
    "text/livescript",
    "text/x-ecmascript",
    "text/x-javascript",
];

fn is_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' ')
}

/// Whether a `<script>` with these attributes has inline text a browser runs: no `src` in HTML (no
/// `href` or `xlink:href` in SVG, where those load it; in HTML they are unknown attributes), and a `type`
/// that is absent, empty, a JavaScript MIME type, `module` or `importmap`. Every other type is data to the
/// page, so a browser does not run it; `speculationrules` is not hashed either, but it is not left out
/// because it is harmless: a browser applies `script-src` to it, so under a computed policy it is blocked
/// on purpose, and the `--unsafe-html` listing reports it.
fn script_runs(attrs: &[(String, String)], foreign: bool) -> bool {
    let loads = |n: &str| {
        if foreign {
            matches!(n, "href" | "xlink:href")
        } else {
            n == "src"
        }
    };
    if attrs.iter().any(|(n, _)| loads(n)) {
        return false;
    }
    script_type_is_code(attrs)
}

/// A `<script>`'s `type` as a browser reads it: character references decoded (`text/&#106;avascript` is
/// `text/javascript`), the white space around it trimmed and ASCII case folded. `None` when there is no
/// `type`. The tokeniser keeps attribute values as written, so a rule that compares one must read it
/// through here (#4787).
fn script_type(attrs: &[(String, String)]) -> Option<String> {
    attrs
        .iter()
        .find(|(n, _)| n == "type")
        .map(|(_, v)| attr_text(v).trim_matches(is_ws).to_ascii_lowercase())
}

/// Whether a `<script>`'s `type` (absent, empty, a JavaScript MIME type, `module` or `importmap`) is one
/// a browser runs or fetches as code; every other type is data it ignores.
fn script_type_is_code(attrs: &[(String, String)]) -> bool {
    let Some(ty) = script_type(attrs) else {
        return true;
    };
    if ty.is_empty() || ty == "module" || ty == "importmap" {
        return true;
    }
    let essence = ty.split(';').next().unwrap_or("").trim_matches(is_ws);
    JS_MIME.contains(&essence)
}

/// A `<script>` or `<style>` being read: its name, whether its text counts, the element depth below
/// it (SVG's `<script>` can hold elements, and only its own text nodes are its code) and its text.
struct Open {
    name: String,
    keep: bool,
    depth: usize,
    text: String,
}

/// The inline code in `tokens`.
pub fn inline_code(tokens: &[Token]) -> InlineCode {
    let mut out = InlineCode::default();
    let mut open: Option<Open> = None;
    // The elements open in SVG or MathML content, where a browser reads the self-closing flag; in HTML it
    // ignores it on `<script>` and `<style>`, which is an open element all the same.
    let mut foreign: Vec<String> = Vec::new();
    for token in tokens {
        match token {
            Token::StartTag {
                name,
                attrs,
                self_closing,
            } => match &mut open {
                None if matches!(name.as_str(), "script" | "style")
                    && (foreign.is_empty() || !self_closing) =>
                {
                    let keep = name == "style" || script_runs(attrs, !foreign.is_empty());
                    open = Some(Open {
                        name: name.clone(),
                        keep,
                        depth: 0,
                        text: String::new(),
                    });
                }
                None if foreign.is_empty() && matches!(name.as_str(), "svg" | "math") => {
                    if !self_closing {
                        foreign.push(name.clone());
                    }
                }
                None if !foreign.is_empty() && !self_closing => foreign.push(name.clone()),
                Some(o) if !self_closing => o.depth += 1,
                _ => {}
            },
            Token::EndTag(name) => {
                if open.is_none() {
                    foreign.pop();
                } else if let Some(o) = &mut open {
                    if o.depth > 0 {
                        o.depth -= 1;
                    } else if *name == o.name {
                        let done = open.take().unwrap();
                        if done.keep && !done.text.is_empty() {
                            if done.name == "style" {
                                out.styles.push(done.text);
                            } else {
                                out.scripts.push(done.text);
                            }
                        }
                    }
                }
            }
            Token::Chars(text) => {
                if let Some(o) = &mut open
                    && o.depth == 0
                {
                    o.text.push_str(text);
                }
            }
            Token::Doctype(_) | Token::Comment(_) => {}
        }
    }
    out
}

/// A construct the computed policy blocks (§12): markup that runs or loads something a policy with
/// no `'unsafe-inline'` does not allow, and that the compiler cannot hash.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlockedKind {
    /// A `style` attribute.
    StyleAttribute,
    /// An event handler attribute, `onclick` and the rest.
    EventHandler(String),
    /// A `<base href>`, which `base-uri 'none'` refuses.
    BaseHref,
    /// An `<object>`, `<embed>` or `<applet>`, which `object-src 'none'` refuses.
    Plugin(String),
    /// An inline `<script type="speculationrules">`: a browser applies `script-src` to it, and the
    /// policy lists no hash for it.
    SpeculationRules,
    /// A `<script>` that loads from outside the page's origin: `script-src 'self'` refuses it. Holds the
    /// URL as a browser reads it.
    CrossOriginScript(String),
    /// A stylesheet that loads from outside the page's origin: `style-src 'self'` refuses it.
    CrossOriginStylesheet(String),
    /// A `javascript:` URL in `href`, `xlink:href`, `src`, `action` or `formaction`, which runs script
    /// that `script-src` has no hash for. Holds the attribute.
    JavascriptUrl(String),
}

impl BlockedKind {
    /// A stable word for the construct, for the JSON form and the short one.
    pub fn code(&self) -> &'static str {
        match self {
            Self::StyleAttribute => "style_attribute",
            Self::EventHandler(_) => "event_handler",
            Self::BaseHref => "base_href",
            Self::Plugin(_) => "plugin",
            Self::SpeculationRules => "speculation_rules",
            Self::CrossOriginScript(_) => "cross_origin_script",
            Self::CrossOriginStylesheet(_) => "cross_origin_stylesheet",
            Self::JavascriptUrl(_) => "javascript_url",
        }
    }

    /// The construct as a reader would name it.
    pub fn describe(&self) -> String {
        match self {
            Self::StyleAttribute => "a `style` attribute".to_string(),
            Self::EventHandler(n) => format!("the event handler `{}`", plain(n)),
            Self::BaseHref => "a `<base href>`".to_string(),
            Self::Plugin(n) => format!("an `<{n}>` element"),
            Self::SpeculationRules => "inline speculation rules".to_string(),
            Self::CrossOriginScript(u) => format!(
                "a script loaded from outside the page's origin, `{}`",
                shown(u)
            ),
            Self::CrossOriginStylesheet(u) => format!(
                "a stylesheet loaded from outside the page's origin, `{}`",
                shown(u)
            ),
            Self::JavascriptUrl(a) => format!("a `javascript:` URL in `{a}`"),
        }
    }
}

/// Whether a `<script src>` is fetched by a browser: its `type`, as [`script_type`] reads it, is absent,
/// empty, a JavaScript MIME type or `module`. Every other type is data it ignores, an import map included,
/// whose `src` it does not fetch (an external import map is not supported). A load missed here is a load
/// the listing does not tell of.
fn script_fetches(attrs: &[(String, String)]) -> bool {
    script_type_is_code(attrs) && script_type(attrs).as_deref() != Some("importmap")
}

/// Text from the markup, for a reader at a terminal: a control character (a character reference can
/// write `&#27;`, ESC) and a bidirectional control or isolate, which reorders what is shown, are written
/// as `\u{…}` and never sent as they are.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control()
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// A URL for a reader: the first 80 characters, then `…`, with [`plain`]'s escapes.
fn shown(url: &str) -> String {
    let mut out = plain(&url.chars().take(80).collect::<String>());
    if url.chars().nth(80).is_some() {
        out.push('…');
    }
    out
}

/// What a `<link>` loads that a computed policy governs: a stylesheet (`style-src`), or a script
/// (`script-src`). `rel` is read as a browser reads it, a list of lower-cased words; `stylesheet` loads a
/// stylesheet, `modulepreload` a module script, and `preload` whatever its `as` names, of which `script`
/// and `style` are the two the policy governs (images, fonts and fetches have no directive in it).
fn link_loads(attrs: &[(String, String)]) -> (bool, bool) {
    let word = |name: &str| {
        attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| attr_text(v).to_ascii_lowercase())
    };
    let rel = word("rel").unwrap_or_default();
    let has = |w: &str| rel.split(is_ws).any(|t| t == w);
    let preload_as = word("as").map(|a| a.trim_matches(is_ws).to_string());
    let preload = |what: &str| has("preload") && preload_as.as_deref() == Some(what);
    (
        has("stylesheet") || preload("style"),
        has("modulepreload") || preload("script"),
    )
}

/// The attributes in which a literal `javascript:` URL runs script.
const JAVASCRIPT_URL_ATTRS: &[&str] = &["href", "xlink:href", "src", "action", "formaction"];

/// What the start tag `name` with `attrs` loads, or runs, that a computed policy blocks by where it comes
/// from (§12): a script or a stylesheet from outside the page's origin, and a `javascript:` URL. `html`
/// says whether the element is in HTML and `svg` whether it is in SVG; in HTML a `<script>` loads
/// through `src` and a `<link>` through `href`, and in SVG a `<script>` through `href` or `xlink:href`.
/// Only a literal value is read: a placeholder in a code-loading attribute is refused unless it is the
/// whole value and an asset, which the service ships.
fn url_constructs(
    name: &str,
    attrs: &[(String, String)],
    html: bool,
    svg: bool,
) -> Vec<BlockedKind> {
    let first = |n: &str| attrs.iter().find(|(a, _)| a == n).map(|(_, v)| v.as_str());
    let mut loads: Vec<(&str, bool)> = Vec::new(); // the attribute, and whether it loads a script
    if html && name == "script" && script_fetches(attrs) {
        loads.push(("src", true));
    } else if html && name == "link" {
        let (style, script) = link_loads(attrs);
        if style {
            loads.push(("href", false));
        }
        if script {
            loads.push(("href", true));
        }
    } else if svg && name == "script" {
        loads.push(("href", true));
        loads.push(("xlink:href", true));
    }
    let mut out = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for (attr, script) in loads {
        let Some(url) = first(attr).and_then(leaves_origin) else {
            continue;
        };
        if is_javascript_url(&url) {
            if !seen.contains(&attr) {
                out.push(BlockedKind::JavascriptUrl(attr.to_string()));
            }
        } else if script {
            out.push(BlockedKind::CrossOriginScript(url));
        } else {
            out.push(BlockedKind::CrossOriginStylesheet(url));
        }
        seen.push(attr);
    }
    for attr in JAVASCRIPT_URL_ATTRS {
        if !seen.contains(attr)
            && first(attr)
                .and_then(leaves_origin)
                .is_some_and(|u| is_javascript_url(&u))
        {
            out.push(BlockedKind::JavascriptUrl((*attr).to_string()));
        }
    }
    out
}

/// Where in the text a [`BlockedKind`] was found: the offset of the `<` of its tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub kind: BlockedKind,
    pub at: usize,
}

/// The constructs of one analysed template or fragment that a computed policy blocks, in source
/// order. A `style` or `on*` attribute counts in any namespace; `<base>`, the plugin elements and
/// speculation rules only in HTML.
pub fn blocked_constructs(analysis: &Analysis) -> Vec<Blocked> {
    let mut out = Vec::new();
    let mut foreign: Vec<String> = Vec::new();
    let mut starts = analysis.start_tag_offsets.iter();
    for token in &analysis.tokens {
        match token {
            Token::StartTag {
                name,
                attrs,
                self_closing,
            } => {
                let at = *starts.next().unwrap_or(&0);
                for (attr, _) in attrs {
                    if attr == "style" {
                        out.push(Blocked {
                            kind: BlockedKind::StyleAttribute,
                            at,
                        });
                    } else if attr.starts_with("on") && attr.len() > 2 {
                        out.push(Blocked {
                            kind: BlockedKind::EventHandler(attr.clone()),
                            at,
                        });
                    }
                }
                let html = foreign.is_empty();
                let has = |n: &str| attrs.iter().any(|(a, _)| a == n);
                if html && name == "base" && has("href") {
                    out.push(Blocked {
                        kind: BlockedKind::BaseHref,
                        at,
                    });
                } else if html && matches!(name.as_str(), "object" | "embed" | "applet") {
                    out.push(Blocked {
                        kind: BlockedKind::Plugin(name.clone()),
                        at,
                    });
                } else if html
                    && name == "script"
                    && !has("src")
                    && script_type(attrs).as_deref() == Some("speculationrules")
                {
                    out.push(Blocked {
                        kind: BlockedKind::SpeculationRules,
                        at,
                    });
                }
                let svg = foreign.first().is_some_and(|root| root == "svg");
                for kind in url_constructs(name, attrs, html, svg) {
                    out.push(Blocked { kind, at });
                }
                if !self_closing && (!foreign.is_empty() || matches!(name.as_str(), "svg" | "math"))
                {
                    foreign.push(name.clone());
                }
            }
            Token::EndTag(_) => {
                foreign.pop();
            }
            Token::Chars(_) | Token::Comment(_) | Token::Doctype(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html_template::{analyse_fragment, analyse_template};

    fn of(markup: &str) -> InlineCode {
        inline_code(&analyse_template(markup).analysis.tokens)
    }

    #[test]
    fn blocked_constructs_are_found_with_their_offsets() {
        use super::{BlockedKind as K, blocked_constructs};
        let text = "<p style=\"x:y\" onclick=\"go()\">a</p><base href=\"/\"><object data=\"a\"></object><embed src=\"b\"><script type=\"speculationrules\">{}</script><svg><g onload=\"f()\"></g></svg><script>ok()</script><base target=\"_top\">";
        let found = blocked_constructs(&analyse_template(text).analysis);
        let kinds: Vec<_> = found.iter().map(|b| b.kind.clone()).collect();
        assert_eq!(
            kinds,
            vec![
                K::StyleAttribute,
                K::EventHandler("onclick".into()),
                K::BaseHref,
                K::Plugin("object".into()),
                K::Plugin("embed".into()),
                K::SpeculationRules,
                K::EventHandler("onload".into()),
            ]
        );
        assert_eq!(&text[found[0].at..found[0].at + 2], "<p");
        assert_eq!(&text[found[2].at..found[2].at + 5], "<base");
    }

    /// The listed kinds of `markup`, as stable words.
    fn listed(markup: &str) -> Vec<&'static str> {
        blocked_constructs(&analyse_template(markup).analysis)
            .iter()
            .map(|b| b.kind.code())
            .collect()
    }

    /// #4744: a `<script src>` whose URL is not a relative reference loads from outside the page's
    /// origin, whatever the form: a scheme (with or without slashes, in any case), two leading slashes
    /// or backslashes, `data:` and `blob:`, a character reference, and the white space and controls a
    /// URL parser removes.
    #[test]
    fn a_script_from_another_origin_is_listed_in_every_form() {
        for url in [
            "https://cdn.example/a.js",
            "http://cdn.example:8080/a.js",
            "HTTPS://CDN.EXAMPLE/a.js",
            "https:cdn.example/a.js",
            "//cdn.example/a.js",
            "\\\\cdn.example/a.js",
            "/\\cdn.example/a.js",
            "\\/cdn.example/a.js",
            "data:text/javascript,alert(1)",
            "blob:https://cdn.example/2e1f",
            "ftp://cdn.example/a.js",
            "x:y",
            "&#104;ttps://cdn.example/a.js",
            "https&colon;//cdn.example/a.js",
            "&sol;&sol;cdn.example/a.js",
            "ht&Tab;tps://cdn.example/a.js",
            "  https://cdn.example/a.js",
            "\thttps://cdn.example/a.js\n",
            "\u{1}https://cdn.example/a.js",
        ] {
            let markup = format!("<script src=\"{url}\"></script>");
            assert_eq!(listed(&markup), vec!["cross_origin_script"], "{url:?}");
        }
        // Every `type` a browser fetches as code, and a quote-free value.
        for open in [
            "<script type=\"module\" src=\"https://x/a.js\">",
            "<script type=\"text/javascript\" src=\"https://x/a.js\">",
            "<script async src=https://x/a.js>",
            "<SCRIPT SRC='https://x/a.js'>",
        ] {
            assert_eq!(
                listed(&format!("{open}</script>")),
                vec!["cross_origin_script"],
                "{open}"
            );
        }
    }

    /// The same-origin URLs a template may hold are not listed: a path, a relative path, a query, a
    /// fragment, nothing, and a colon that is not in the first segment.
    #[test]
    fn a_relative_script_url_is_not_listed() {
        for url in [
            "/a.js",
            "a.js",
            "./a.js",
            "../a.js",
            "assets/a.js",
            "/assets/a:b.js",
            "a/b:c.js",
            "?v=2",
            "#top",
            "",
            "  /a.js ",
            "&sol;a.js",
        ] {
            let markup = format!("<script src=\"{url}\"></script>");
            assert!(listed(&markup).is_empty(), "{url:?} is relative");
        }
    }

    /// The `type` is read as the browser reads it, so a character reference in it does not hide a load.
    #[test]
    fn a_script_type_is_read_with_its_references_decoded() {
        assert_eq!(
            listed("<script type=\"text/&#106;avascript\" src=\"https://x/a.js\"></script>"),
            vec!["cross_origin_script"]
        );
        assert_eq!(
            listed("<script type=\" MODULE \" src=\"https://x/a.js\"></script>"),
            vec!["cross_origin_script"]
        );
        assert!(
            listed("<script type=\"application&#47;json\" src=\"https://x/a.js\"></script>")
                .is_empty()
        );
    }

    /// A placeholder where `as` or `rel` would say what a `<link>` loads is refused, because the listing
    /// reads the literal text and a value chosen at run time could be `script` or `style` (review of
    /// #4786). Were it accepted, `as="\\(kind)"` would read as empty and the load would not be listed.
    #[test]
    fn a_placeholder_in_what_a_link_loads_is_refused() {
        let refused = |markup: &str| {
            analyse_template(markup)
                .analysis
                .refused_holes()
                .next()
                .is_some()
        };
        for markup in [
            "<link rel=\"preload\" as=\"\\(kind)\" href=\"https://cdn.example/a.js\">",
            "<link rel=\"preload\" as=\"s\\(x)\" href=\"https://cdn.example/a.js\">",
            "<link rel=\"\\(r)\" href=\"https://cdn.example/a.css\">",
            "<link rel=\"style\\(x)\" href=\"https://cdn.example/a.css\">",
        ] {
            assert!(refused(markup), "{markup} is refused");
        }
        // A literal `as` is as it was, and `as` on another element is an ordinary attribute.
        assert!(!refused(
            "<link rel=\"preload\" as=\"script\" href=\"/a.js\">"
        ));
        assert!(!refused("<a as=\"\\(x)\">y</a>"));
    }

    /// The listing prints a URL for a person to read, so a control character in one, which a character
    /// reference can write (`&#27;` is ESC), is shown escaped and never sent to the terminal as it is.
    #[test]
    fn a_control_character_in_a_listed_url_is_printed_escaped() {
        for (markup, plain) in [
            (
                "<script src=\"https://x/&#27;[2Jgone\"></script>",
                "\\u{1b}",
            ),
            ("<script src=\"https://x/&#12;a\"></script>", "\\u{c}"),
            ("<script src=\"https://x/&#x202E;a\"></script>", "\\u{202e}"),
            ("<script src=\"https://x/&#133;a\"></script>", "\\u{85}"),
        ] {
            let found = blocked_constructs(&analyse_template(markup).analysis);
            assert_eq!(found.len(), 1, "{markup}");
            let said = found[0].kind.describe();
            assert!(said.contains(plain), "{markup}: {said}");
            assert!(
                said.chars().all(|c| !c.is_control()),
                "{markup}: {said:?} holds a control character"
            );
        }
        // An event handler's name is printed too, and can hold a control character.
        let found = blocked_constructs(&analyse_template("<p on\u{1b}x=\"y\">z</p>").analysis);
        let said = found[0].kind.describe();
        assert!(said.chars().all(|c| !c.is_control()), "{said:?}");
    }

    /// A script a browser does not fetch is not a load: a data block and speculation rules with a
    /// `src`, and an HTML `<script href>`, which is no attribute of it.
    #[test]
    fn a_script_a_browser_does_not_fetch_is_not_listed() {
        for markup in [
            "<script type=\"application/json\" src=\"https://x/a\"></script>",
            "<script type=\"text/plain\" src=\"https://x/a\"></script>",
            "<script type=\"speculationrules\" src=\"https://x/a\"></script>",
            "<script type=\"importmap\" src=\"https://x/a\"></script>",
            "<script href=\"https://x/a.js\">run()</script>",
            "<script>var src = \"https://x/a.js\";</script>",
            "<script src=\"\\(app)\"></script>",
        ] {
            assert!(listed(markup).is_empty(), "{markup}");
        }
    }

    /// A stylesheet from another origin, and the `<link>`s that load one or a script through
    /// `rel`, are listed; the ones the policy has no directive for are not.
    #[test]
    fn a_link_is_listed_by_what_it_loads() {
        let css = vec!["cross_origin_stylesheet"];
        let js = vec!["cross_origin_script"];
        for (markup, want) in [
            ("<link rel=\"stylesheet\" href=\"https://x/a.css\">", &css),
            ("<link rel=\"stylesheet\" href=\"//x/a.css\">", &css),
            ("<link href=\"https://x/a.css\" rel=\"STYLESHEET\">", &css),
            (
                "<link rel=\"alternate stylesheet\" href=\"https://x/a.css\">",
                &css,
            ),
            (
                "<link rel=\"style&#115;heet\" href=\"https://x/a.css\">",
                &css,
            ),
            (
                "<link rel=\"preload\" as=\"style\" href=\"https://x/a.css\">",
                &css,
            ),
            (
                "<link rel=\"preload\" as=\"script\" href=\"https://x/a.js\">",
                &js,
            ),
            ("<link rel=\"modulepreload\" href=\"https://x/a.js\">", &js),
            (
                "<link rel=\"stylesheet modulepreload\" href=\"https://x/a\">",
                &vec!["cross_origin_stylesheet", "cross_origin_script"],
            ),
        ] {
            assert_eq!(&listed(markup), want, "{markup}");
        }
        for markup in [
            "<link rel=\"stylesheet\" href=\"/a.css\">",
            "<link rel=\"stylesheet\" href=\"a.css\">",
            "<link rel=\"stylesheet\" href=\"\\(asset)\">",
            "<link rel=\"modulepreload\" href=\"/a.js\">",
            "<link rel=\"icon\" href=\"https://x/a.ico\">",
            "<link rel=\"canonical\" href=\"https://x/\">",
            "<link rel=\"alternate\" href=\"https://x/feed\">",
            "<link rel=\"prefetch\" href=\"https://x/a.css\">",
            "<link rel=\"preload\" as=\"image\" href=\"https://x/a.png\">",
            "<link rel=\"preload\" as=\"font\" href=\"https://x/a.woff\">",
            "<link rel=\"preload\" href=\"https://x/a.css\">",
            "<link rel=\"stylesheeted\" href=\"https://x/a.css\">",
            "<link rel=\"style&Tab;sheet\" href=\"https://x/a.css\">",
            "<link href=\"https://x/a.css\">",
        ] {
            assert!(listed(markup).is_empty(), "{markup}");
        }
    }

    /// In SVG a `<script>` loads through `href` or `xlink:href`, and `src` is no attribute of it; in
    /// HTML the reverse.
    #[test]
    fn an_svg_script_loads_through_href() {
        for markup in [
            "<svg><script href=\"https://x/a.js\"></script></svg>",
            "<svg><script xlink:href=\"//x/a.js\"></script></svg>",
        ] {
            assert_eq!(listed(markup), vec!["cross_origin_script"], "{markup}");
        }
        for markup in [
            "<svg><script src=\"https://x/a.js\"></script></svg>",
            "<svg><script href=\"/a.js\"></script></svg>",
            "<math><script href=\"https://x/a.js\"></script></math>",
        ] {
            assert!(listed(markup).is_empty(), "{markup}");
        }
        // After the SVG ends, HTML rules apply again.
        assert_eq!(
            listed("<svg></svg><script src=\"https://x/a.js\"></script>"),
            vec!["cross_origin_script"]
        );
    }

    /// A literal `javascript:` URL is listed once, in an attribute that runs it, in any case and with
    /// the white space a URL parser removes; a script `src` that is one is a `javascript:` URL and not
    /// also another origin.
    #[test]
    fn a_javascript_url_is_listed_once() {
        for (markup, n) in [
            ("<a href=\"javascript:go()\">x</a>", 1),
            ("<a href=\"JaVaScRiPt:go()\">x</a>", 1),
            ("<a href=\"java&Tab;script:go()\">x</a>", 1),
            ("<a href=\" javascript:go()\">x</a>", 1),
            ("<form action=\"javascript:go()\"></form>", 1),
            ("<button formaction=\"javascript:go()\"></button>", 1),
            ("<iframe src=\"javascript:go()\"></iframe>", 1),
            ("<script src=\"javascript:go()\"></script>", 1),
            ("<link rel=\"stylesheet\" href=\"javascript:go()\">", 1),
            ("<svg><a xlink:href=\"javascript:go()\"></a></svg>", 1),
            ("<a href=\"/javascript:go()\">x</a>", 0),
            ("<a href=\"x/javascript:go()\">x</a>", 0),
            ("<a href=\"https://x/?javascript:go()\">x</a>", 0),
            ("<p title=\"javascript:go()\">x</p>", 0),
        ] {
            let found = listed(markup);
            assert_eq!(found.len(), n, "{markup}: {found:?}");
            assert!(found.iter().all(|k| *k == "javascript_url"), "{markup}");
        }
    }

    /// What is not a code load is not listed, whatever its URL: an image, a frame, a link, a form,
    /// a media element, and `<object>` and `<embed>`, which are plugins and listed as such.
    #[test]
    fn a_url_the_policy_has_no_directive_for_is_not_listed() {
        for markup in [
            "<img src=\"https://x/a.png\">",
            "<img srcset=\"https://x/a.png 2x\">",
            "<iframe src=\"https://x/\"></iframe>",
            "<a href=\"https://x/\">x</a>",
            "<form action=\"https://x/post\"></form>",
            "<video src=\"https://x/a.mp4\"></video>",
            "<source src=\"https://x/a.mp4\">",
            "<track src=\"https://x/a.vtt\">",
            "<meta http-equiv=\"refresh\" content=\"0;url=https://x/\">",
            "<style>@import url(https://x/a.css);</style>",
        ] {
            assert!(listed(markup).is_empty(), "{markup}");
        }
        assert_eq!(listed("<embed src=\"https://x/a.swf\">"), vec!["plugin"]);
    }

    /// The listing names the URL as a browser reads it, and the position is the tag.
    #[test]
    fn a_cross_origin_load_names_its_url_and_its_tag() {
        let text = "<p>a</p><script src=\"&#104;ttps://x.example/a.js\"></script>";
        let found = blocked_constructs(&analyse_template(text).analysis);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].kind.describe(),
            "a script loaded from outside the page's origin, `https://x.example/a.js`"
        );
        assert_eq!(&text[found[0].at..found[0].at + 7], "<script");
        let long = format!(
            "<script src=\"https://x.example/{}\"></script>",
            "a".repeat(200)
        );
        let found = blocked_constructs(&analyse_template(&long).analysis);
        assert!(found[0].kind.describe().ends_with("…`"));
    }

    /// #4787: a `<script>`'s `type` is read as a browser reads it, with character references decoded, so a
    /// JavaScript type written with one is hashed and a data type written with one is not.
    #[test]
    fn an_encoded_script_type_is_read_decoded() {
        for ty in [
            "text/&#106;avascript",
            "text/&#x6A;avascript",
            "&#x74;ext/javascript",
            "application/&#106;avascript",
            "&#109;odule",
            "&#x4D;ODULE",
            "text/javascript&#59; charset=utf-8",
            "&#32;text/javascript&#9;",
            "&#105;mportmap",
        ] {
            let c = of(&format!("<script type=\"{ty}\">run()</script>"));
            assert_eq!(c.scripts, vec!["run()"], "{ty} is JavaScript to a browser");
        }
        for ty in [
            "application/&#106;son",
            "text/&#112;lain",
            "application/ld&#43;json",
            "&#115;peculationrules",
            "text/&#x6A;avascriptx",
            "text/javascript&bogus",
            "text&#47;x-unknown",
        ] {
            let c = of(&format!("<script type=\"{ty}\">data()</script>"));
            assert!(c.scripts.is_empty(), "{ty} is data to a browser: {c:?}");
        }
        // Written plainly they are as they were.
        assert_eq!(
            of("<script type=\"text/javascript\">a()</script>").scripts,
            vec!["a()"]
        );
        assert!(
            of("<script type=\"application/json\">{}</script>")
                .scripts
                .is_empty()
        );
    }

    /// And the listing finds inline speculation rules whose `type` is written with a reference, which a
    /// browser applies `script-src` to just the same.
    #[test]
    fn encoded_speculation_rules_are_listed() {
        for ty in [
            "speculation&#114;ules",
            "&#115;peculationrules",
            "SPECULATION&#x52;ULES",
        ] {
            assert_eq!(
                listed(&format!("<script type=\"{ty}\">{{}}</script>")),
                vec!["speculation_rules"],
                "{ty}"
            );
        }
        assert!(
            listed("<script type=\"speculation&#114;ules\" src=\"/r.json\"></script>").is_empty()
        );
        assert!(listed("<script type=\"speculation&#114;uleX\">{}</script>").is_empty());
    }

    #[test]
    fn script_and_style_text() {
        let c = of("<script>var a = 1;</script><p>x</p><style>p{color:red}</style>");
        assert_eq!(c.scripts, vec!["var a = 1;"]);
        assert_eq!(c.styles, vec!["p{color:red}"]);
    }

    #[test]
    fn data_blocks_and_external_scripts_are_not_code() {
        let c = of(concat!(
            "<script type=\"application/json\">{}</script>",
            "<script type=\"speculationrules\">{}</script>",
            "<script src=\"/a.js\">ignored()</script>",
            "<script type=\"text/plain\">x</script>",
        ));
        assert!(c.scripts.is_empty(), "{c:?}");
    }

    #[test]
    fn code_types() {
        let c = of(concat!(
            "<script type=\"module\">m()</script>",
            "<script type=\" TEXT/JavaScript ; charset=utf-8\">j()</script>",
            "<script type=\"importmap\">{\"imports\":{}}</script>",
            "<script type=\"\">e()</script>",
        ));
        assert_eq!(c.scripts.len(), 4, "{c:?}");
    }

    #[test]
    fn crlf_reads_as_lf() {
        let a = of("<script>a\r\nb\rc</script>");
        assert_eq!(a.scripts, vec!["a\nb\nc"]);
        assert_eq!(a, of("<script>a\nb\nc</script>"));
    }

    #[test]
    fn a_fragment_is_read_the_same() {
        let a = analyse_fragment("<style>b{}</style>");
        assert_eq!(inline_code(&a.analysis.tokens).styles, vec!["b{}"]);
    }

    #[test]
    fn html_ignores_the_self_closing_flag_on_script_and_style() {
        let c = of("<script/>run()</script><style/>p{}</style>");
        assert_eq!(c.scripts, vec!["run()"]);
        assert_eq!(c.styles, vec!["p{}"]);
        // In SVG the flag means no content, so there is nothing to read.
        let c = of("<svg><script/><style/></svg><script>after()</script>");
        assert_eq!(c.scripts, vec!["after()"]);
        assert!(c.styles.is_empty());
    }

    #[test]
    fn href_loads_a_script_only_in_svg() {
        assert_eq!(
            of("<script href=\"x\">run()</script>").scripts,
            vec!["run()"]
        );
        assert!(of("<script src=\"x\">run()</script>").scripts.is_empty());
        assert!(
            of("<svg><script href=\"x\">run()</script></svg>")
                .scripts
                .is_empty()
        );
        assert_eq!(
            of("<svg><script src=\"x\">run()</script></svg>").scripts,
            vec!["run()"]
        );
    }

    #[test]
    fn a_reference_or_nul_in_svg_script_or_style_text_is_refused() {
        for text in [
            "<svg><script>if (a &lt; b) go();</script></svg>",
            "<svg><style>a &amp; b {}</style></svg>",
            "<svg><script>a\0b</script></svg>",
        ] {
            assert!(analyse_template(text).analysis.holes().is_err(), "{text}");
        }
        // Outside script and style, SVG text is as it was.
        assert!(
            analyse_template("<svg><text>a &lt; b</text></svg>")
                .analysis
                .holes()
                .is_ok()
        );
    }

    #[test]
    fn svg_script_is_its_own_text() {
        let c = of("<svg><script>run()</script></svg>");
        assert_eq!(c.scripts, vec!["run()"]);
    }

    #[test]
    fn a_nul_in_script_text_is_refused() {
        let a = analyse_template("<script>a\0b</script>");
        assert!(
            a.analysis.holes().is_err(),
            "a NUL in script text is refused"
        );
        let a = analyse_template("<style>a\0b</style>");
        assert!(
            a.analysis.holes().is_err(),
            "a NUL in style text is refused"
        );
    }
}
