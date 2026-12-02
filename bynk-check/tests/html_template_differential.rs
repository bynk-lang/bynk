//! The typed-HTML tokeniser's differential test (typed-HTML §11.2, #3927).
//!
//! A `proptest` property generates HTML-like templates with placeholders: elements of every
//! kind the context model treats differently, quoted and unquoted attributes, comments, raw text,
//! foreign content and `<select>`, with placeholders anywhere. Tag names come in any case, and
//! whitespace, raw-text end tags and text include CR, CRLF, tab and form feed, which a browser
//! normalises or treats as whitespace before the tokeniser decides anything. For every template the tokeniser
//! accepts, the oracle (`support/html_oracle.rs`) parses it with `html5ever`, scripting on, and
//! checks that each placeholder is where its context says, and that adversarial values each stay
//! one whole text or attribute value and add no element or attribute.

#[path = "support/html_oracle.rs"]
mod html_oracle;

use proptest::prelude::*;

/// A piece of a generated template.
#[derive(Debug, Clone)]
enum Piece {
    Text(String),
    Hole,
    /// An element, the case of its name, and its attributes, each after its
    /// whitespace, with a value quoted by its quote (a space for unquoted).
    Open(
        String,
        Case,
        Vec<(&'static str, String, Vec<Option<String>>, char)>,
    ),
    Close(String, Case),
    Comment(Vec<Option<String>>),
    /// A raw-text element, its contents, and how its end tag is written.
    Raw(String, Vec<Option<String>>, &'static str),
    /// Markup left unfinished, which what follows could finish: a template may end in one (a
    /// browser reads it as text or recovers), and a fragment may not.
    Dangling(&'static str),
    /// A `<script>` that may be a JSON data block (C9): its open tag, the white space before the body, the body
    /// (mostly the one placeholder that is a block's whole body), the white space after it, and its end tag.
    Script(
        &'static str,
        &'static str,
        Vec<Option<String>>,
        &'static str,
        &'static str,
    ),
    /// Inline code (§12): an open tag of a `<script>` or `<style>`, a static body, and an end tag.
    Code(&'static str, &'static str, &'static str),
    /// Whole markup that mixes HTML and foreign content, so the namespace rules meet each other.
    Mixed(&'static str),
    /// Markup that loads a script or stylesheet, from the page's origin or from outside it (#4744).
    Load(&'static str),
}

/// Loads a computed policy allows and ones it blocks, in the forms a browser reads alike and the compiler
/// must too: schemes in any case, protocol-relative and backslash URLs, `data:` and `blob:`, character
/// references and white space inside the URL, `rel` words, and the elements whose `src` or `href`
/// does not load.
const LOADS: &[&str] = &[
    "<script src=\"https://cdn.example/a.js\"></script>",
    "<script src=\"/a.js\"></script><script src=\"a.js\"></script><script src=\"./a.js\"></script>",
    "<SCRIPT SRC='HTTP://CDN.EXAMPLE/a.js'></SCRIPT>",
    "<script src=//cdn.example/a.js></script>",
    "<script src=\"\\\\cdn.example/a.js\"></script><script src=\"/\\cdn.example/a.js\"></script>",
    "<script src=\"https:cdn.example/a.js\"></script>",
    "<script src=\"data:text/javascript,1\"></script><script src=\"blob:https://x/u\"></script>",
    "<script src=\"&#104;ttps://cdn.example/a.js\"></script>",
    "<script src=\"&sol;&sol;cdn.example/a.js\"></script>",
    "<script src=\" \thttps://cdn.example/a.js\n\"></script>",
    "<script type=\"module\" src=\"https://x/a.js\"></script>",
    "<script type=\"text/&#106;avascript\" src=\"https://x/a.js\"></script>",
    "<script type=\"text/plain\" src=\"https://x/a.js\"></script>",
    "<script type=\"application/json\" src=\"https://x/a.js\"></script>",
    "<script type=\"importmap\" src=\"https://x/a.js\"></script>",
    "<script type=\"speculationrules\" src=\"https://x/a.js\"></script>",
    "<script href=\"https://x/a.js\"></script>",
    "<svg><script href=\"https://x/a.js\"></script></svg>",
    "<svg><script xlink:href=\"//x/a.js\"></script></svg>",
    "<svg><script src=\"https://x/a.js\"></script></svg>",
    "<math><script href=\"https://x/a.js\"></script></math>",
    "<template><script src=\"https://x/a.js\"></script></template>",
    "<link rel=\"stylesheet\" href=\"https://x/a.css\">",
    "<link rel=\"stylesheet\" href=\"/a.css\"><link rel=\"stylesheet\" href=\"a.css\">",
    "<link href=\"//x/a.css\" REL=\"Alternate Stylesheet\">",
    "<link rel=\"style&#115;heet\" href=\"https://x/a.css\">",
    "<link rel=\"preload\" as=\"style\" href=\"https://x/a.css\">",
    "<link rel=\"preload\" as=\"script\" href=\"https://x/a.js\">",
    "<link rel=\"preload\" as=\"image\" href=\"https://x/a.png\">",
    "<link rel=\"preload\" href=\"https://x/a.css\">",
    "<link rel=\"modulepreload\" href=\"https://x/a.js\">",
    "<link rel=\"icon\" href=\"https://x/a.ico\"><link rel=\"canonical\" href=\"https://x/\">",
    "<link rel=\"prefetch\" href=\"https://x/a.css\">",
    "<a href=\"javascript:go()\">x</a><a href=\"JavaScript:go()\">y</a>",
    "<a href=\"java&Tab;script:go()\">x</a><a href=\" javascript:go()\">y</a>",
    "<form action=\"javascript:go()\"></form><button formaction=\"javascript:go()\"></button>",
    "<iframe src=\"javascript:go()\"></iframe><script src=\"javascript:go()\"></script>",
    "<a href=\"https://x/\">x</a><img src=\"https://x/a.png\"><iframe src=\"https://x/\"></iframe>",
    "<style>@import url(https://x/a.css);</style>",
];

/// HTML and SVG or MathML side by side: the self-closing flag and `href` mean one thing in HTML and
/// another in foreign content, and a rule applied to the wrong namespace is caught only here.
const MIXED: &[&str] = &[
    "<svg><script>a()</script></svg><script/>b()</script>",
    "<script/>b()</script><svg><style>p{}</style></svg><style/>q{}</style>",
    "<svg><script/></svg><script>after()</script>",
    "<svg><script href=\"a.js\">x()</script></svg><script href=\"b\">y()</script>",
    "<math><script>m()</script></math><script/>n()</script>",
    "<math><script href=\"a\">m()</script></math><script src=\"b\">n()</script>",
    "<svg><g><script>in_g()</script></g></svg><script>top()</script>",
];

/// The open tags of inline code: scripts a browser runs, scripts it does not, and styles.
const CODE_OPEN: &[&str] = &[
    "<script>",
    "<script type=\"module\">",
    "<script type=\"text/javascript\">",
    "<SCRIPT TYPE='Application/JavaScript'>",
    "<script type=\"importmap\">",
    "<script type=\"application/json\">",
    "<script type=\"speculationrules\">",
    "<script src=\"a.js\">",
    "<script type=\"text/plain\">",
    // #4787: a `type` written with character references, which a browser decodes.
    "<script type=\"text/&#106;avascript\">",
    "<script type=\"&#x6D;odule\">",
    "<SCRIPT TYPE='application/&#x6A;avascript'>",
    "<script type=\"text/javascript&#59; charset=utf-8\">",
    "<script type=\"&#32;text/javascript&#9;\">",
    "<script type=\"&#105;mportmap\">",
    "<script type=\"application/&#106;son\">",
    "<script type=\"text/&#112;lain\">",
    "<script type=\"speculation&#114;ules\">",
    "<script type=\"text/&#106;avascript\" src=\"a.js\">",
    "<style>",
    "<STYLE>",
    "<style media=\"print\">",
    "<svg><script>",
    "<svg><style>",
    "<script/>",
    "<style/>",
    "<script href=\"a.js\">",
    "<svg><script href=\"a.js\">",
    "<svg><script src=\"a.js\">",
    "<svg><script/>",
    "<p style=\"a:b\" onclick=\"go()\">x</p>",
    "<svg><g style=\"a:b\" onload=\"f()\"></g></svg><div style=\"c:d\"></div>",
    "<base href=\"/\"><base target=\"_top\">",
    "<object data=\"a\"></object><embed src=\"b\"><applet code=\"c\"></applet>",
    "<script type=\"speculationrules\">{}</script><script type=\"speculationrules\" src=\"a\"></script>",
    "<svg><object></object><base href=\"x\"></svg>",
];

/// The static text of inline code, in the shapes a parser treats with care.
const CODE_BODY: &[&str] = &[
    "",
    "run();",
    "a\r\nb\rc",
    " \n x = 1 \n ",
    "if (a < b && c > d) {}",
    "<!-- x",
    "<!--<script> y </script> z -->",
    "var s = \"<\\/script>\";",
    "a { color: red } b > c {}",
    "<b>not an element</b>",
    "&amp; &lt;",
    "a &lt; b && c",
];

/// The end tags of inline code.
const CODE_END: &[&str] = &[
    "</script>",
    "</style>",
    "</SCRIPT >",
    "</script\t>",
    "</svg>",
];

/// The open tags of a script that is, or nearly is, a JSON data block.
const SCRIPT_OPEN: &[&str] = &[
    "<script type=\"application/json\">",
    "<script type=\"application/json\">",
    "<SCRIPT TYPE='Application/LD+JSON'>",
    "<script id=\"d\" type=application/json>",
    "<script type=\" application/ld+json \">",
    "<script type=\"application/json\" type=\"x\">",
    "<script type=\"application/json x\">",
    "<script type=\"module\">",
    "<script type=\"importmap\">",
    "<script type=\"speculationrules\">",
    "<script>",
    "<script type=\"application/json\" src=\"a.js\">",
    "<script type=\"application&#47;json\">",
];

/// The end tags of such a script.
const SCRIPT_END: &[&str] = &[
    "</script>",
    "</SCRIPT >",
    "</script\t>",
    "</scripts>",
    "</script x>",
];

/// The ways markup is left open or pending.
const DANGLING: &[&str] = &[
    "<",
    "</",
    "<a",
    "<a b",
    "<a b=\"x",
    "<a b='x",
    "<a b=x",
    "</a",
    "<!",
    "<!-",
    "<!--",
    "<!-- x -",
    "<![CDATA[",
    "<!doctype",
    "<script>",
    "<script>x<!--",
    "<style>x",
    "<title>",
    "<textarea>x",
    "<noscript>",
    "<plaintext>",
    "<svg>",
    "<math>",
    "<select>",
    "<xmp>",
    "&am",
    "&#x3",
    "&",
];

/// How a tag name is written: HTML tag names are case-insensitive.
#[derive(Debug, Clone, Copy)]
enum Case {
    Lower,
    Upper,
    Title,
}

fn cased(name: &str, case: Case) -> String {
    match case {
        Case::Lower => name.to_string(),
        Case::Upper => name.to_ascii_uppercase(),
        Case::Title => {
            let mut c = name.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        }
    }
}

fn case() -> impl Strategy<Value = Case> {
    prop_oneof![3 => Just(Case::Lower), 1 => Just(Case::Upper), 1 => Just(Case::Title)]
}

/// Whitespace as a template might hold it, before input-stream preprocessing.
const WS: &[&str] = &[" ", " ", "\t", "\n", "\r", "\r\n", "\x0C"];

/// The ways a raw-text element's end tag is written (`{}` is its name): all
/// end it but the last two, which a browser reads as text.
const RAW_END: &[&str] = &[
    "</{}>",
    "</{}>",
    "</{U}>",
    "</{T} >",
    "</{}\t>",
    "</{}\r\n>",
    "</{}\r>",
    "</{} x>",
    "</{}/>",
    "</{}x>",
    "</ {}>",
];

const ELEMENTS: &[&str] = &[
    "p", "div", "span", "b", "a", "img", "ul", "li", "table", "tr", "td", "form", "input",
    "button", "label", "section", "template", "select", "option", "svg", "math", "path", "br",
    "h1", "pre", "textarea", "title", "link", "base", "object", "embed", "source", "video",
];
const RAW: &[&str] = &[
    "script", "style", "title", "textarea", "xmp", "iframe", "noembed", "noframes", "noscript",
];
const ATTRS: &[&str] = &[
    "class",
    "id",
    "alt",
    "title",
    "name",
    "value",
    "href",
    "src",
    "style",
    "onclick",
    "data-x",
    "type",
    "rel",
    "content",
    "http-equiv",
    "srcdoc",
    "lang",
    "shadowrootmode",
    "srcset",
    "action",
    "formaction",
    "sandbox",
    "data",
    "ping",
    "poster",
];

fn text() -> impl Strategy<Value = String> {
    proptest::string::string_regex("[a-zA-Z <>&;\"'/=!\\-\\\\(#\n\r\t\x0C]{0,6}").unwrap()
}

fn value_parts() -> impl Strategy<Value = Vec<Option<String>>> {
    prop::collection::vec(
        prop_oneof![3 => text().prop_map(Some), 1 => Just(None)],
        0..3,
    )
}

fn piece() -> impl Strategy<Value = Piece> {
    let attr = (
        prop::sample::select(WS),
        prop::sample::select(ATTRS),
        value_parts(),
        prop::sample::select(&['"', '\'', ' '][..]),
    )
        .prop_map(|(w, n, v, q)| (w, n.to_string(), v, q));
    prop_oneof![
        4 => text().prop_map(Piece::Text),
        3 => Just(Piece::Hole),
        4 => (prop::sample::select(ELEMENTS), case(), prop::collection::vec(attr, 0..3))
            .prop_map(|(e, c, a)| Piece::Open(e.to_string(), c, a)),
        3 => (prop::sample::select(ELEMENTS), case())
            .prop_map(|(e, c)| Piece::Close(e.to_string(), c)),
        1 => value_parts().prop_map(Piece::Comment),
        2 => (prop::sample::select(RAW), value_parts(), prop::sample::select(RAW_END))
            .prop_map(|(e, v, end)| Piece::Raw(e.to_string(), v, end)),
        1 => prop::sample::select(DANGLING).prop_map(Piece::Dangling),
        1 => (
            prop::sample::select(SCRIPT_OPEN),
            prop::sample::select(WS),
            prop_oneof![4 => Just(vec![None]), 1 => value_parts()],
            prop::sample::select(WS),
            prop::sample::select(SCRIPT_END),
        )
            .prop_map(|(o, w1, b, w2, e)| Piece::Script(o, w1, b, w2, e)),
        1 => (
            prop::sample::select(CODE_OPEN),
            prop::sample::select(CODE_BODY),
            prop::sample::select(CODE_END),
        )
            .prop_map(|(o, b, e)| Piece::Code(o, b, e)),
        1 => prop::sample::select(MIXED).prop_map(Piece::Mixed),
        2 => prop::sample::select(LOADS).prop_map(Piece::Load),
    ]
}

fn render(pieces: &[Piece]) -> String {
    let mut n = 0;
    let mut hole = || {
        n += 1;
        format!("\\(v{n})")
    };
    let mut out = String::new();
    let parts = |out: &mut String, parts: &[Option<String>], hole: &mut dyn FnMut() -> String| {
        for p in parts {
            match p {
                Some(t) => out.push_str(t),
                None => out.push_str(&hole()),
            }
        }
    };
    for p in pieces {
        match p {
            Piece::Text(t) => out.push_str(t),
            Piece::Hole => out.push_str(&hole()),
            Piece::Open(e, c, attrs) => {
                out.push('<');
                out.push_str(&cased(e, *c));
                for (ws, name, v, q) in attrs {
                    out.push_str(ws);
                    out.push_str(name);
                    out.push('=');
                    if *q != ' ' {
                        out.push(*q);
                    }
                    parts(&mut out, v, &mut hole);
                    if *q != ' ' {
                        out.push(*q);
                    }
                }
                out.push('>');
            }
            Piece::Close(e, c) => {
                out.push_str("</");
                out.push_str(&cased(e, *c));
                out.push('>');
            }
            Piece::Comment(v) => {
                out.push_str("<!--");
                parts(&mut out, v, &mut hole);
                out.push_str("-->");
            }
            Piece::Dangling(d) => out.push_str(d),
            Piece::Script(open, w1, body, w2, end) => {
                out.push_str(open);
                out.push_str(w1);
                parts(&mut out, body, &mut hole);
                out.push_str(w2);
                out.push_str(end);
            }
            Piece::Mixed(m) | Piece::Load(m) => out.push_str(m),
            Piece::Code(open, body, end) => {
                out.push_str(open);
                out.push_str(body);
                out.push_str(end);
            }
            Piece::Raw(e, v, end) => {
                out.push('<');
                out.push_str(e);
                out.push('>');
                parts(&mut out, v, &mut hole);
                out.push_str(
                    &end.replace("{U}", &cased(e, Case::Upper))
                        .replace("{T}", &cased(e, Case::Title))
                        .replace("{}", e),
                );
            }
        }
    }
    out
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn the_tokeniser_agrees_with_a_browser(pieces in prop::collection::vec(piece(), 0..12)) {
        let text = render(&pieces);
        if let Err(why) = html_oracle::check(&text) {
            prop_assert!(false, "{}", why);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    /// The same property for the body of an `html"…"` fragment, which must also end in the data
    /// state with nothing pending, so that text placed after it, however it was filled, is text.
    #[test]
    fn a_fragment_agrees_with_a_browser(pieces in prop::collection::vec(piece(), 0..12)) {
        let text = render(&pieces);
        if let Err(why) = html_oracle::check_fragment(&text) {
            prop_assert!(false, "{}", why);
        }
    }
}

/// A fragment that ends where a following fragment could finish what it began is refused, and
/// the ones that end in text are accepted.
#[test]
fn a_fragment_ends_in_the_data_state() {
    for text in [
        "<a href=\"/x\"",
        "<a title=\"x",
        "<a b=x",
        "<a",
        "<",
        "</",
        "</a",
        "a <",
        "<!-- x",
        "<!--",
        "<!",
        "<!-",
        "<script>x",
        "<script>x<!--",
        "<style>x",
        "<title>x",
        "<textarea>x",
        "<noscript>",
        "<plaintext>",
        "<svg>",
        "<select>",
        "<xmp>x",
        "<!doctype html",
    ] {
        assert_eq!(html_oracle::check_fragment(text), Ok(false), "{text}");
        let a = bynk_check::html_template::analyse_fragment(text);
        assert!(a.analysis.holes().is_err(), "{text} is refused");
    }
    for text in [
        "",
        "a",
        "a &am",
        "&",
        "<ul>",
        "<p>x",
        "<b><i>x",
        "<p>\\(a)",
        "<a href=\"\\(a)\">x</a>",
        "<table><tr>",
        "<script>x</script>",
        "<!-- x -->",
        "<svg></svg>",
        "<noscript></noscript>",
        "x</p>",
        "a > b",
    ] {
        assert_eq!(html_oracle::check_fragment(text), Ok(true), "{text}");
    }
}

/// The generator reaches accepted templates with placeholders in every accepted context, so the
/// property is not vacuous.
#[test]
fn the_property_checks_every_accepted_context() {
    for text in [
        "<p>\\(a)</p>",
        "<title>\\(a)</title>",
        "<textarea>\\(a)</textarea>",
        "<p class=\"\\(a)\" title='x \\(b)'>t</p>",
        "<select><option>\\(a)</option></select>",
        "<table><tr><td>\\(a)</td></tr></table>",
        "<template><p>\\(a)</p></template>",
        "<svg><path/></svg><p>\\(a)</p>",
        "<a href=\"\\(a)\">x</a>",
        "<a href=\"\\(a)#top\">x</a>",
        "<a href=\"/orders/\\(a)/\\(b)\">x</a>",
        "<a href=\"/x/\\(a)/\\(b)\">x</a>",
        "<a href=\"?q=\\(a)//\\(b)\">x</a>",
        "<form action=\"/\\(a)/login\"></form>",
        "<a href=\"https://example.com/?q=\\(a)\">x</a>",
        "<link rel=\"stylesheet\" href=\"\\(a)\">",
        "<iframe src=\"\\(a)\" sandbox=\"allow-forms\"></iframe>",
        "<script type=\"application/json\">\\(a)</script>",
        "<script type=\"application/json\" id=\"d\">\n\t\\(a)\n</script>",
        "<SCRIPT TYPE=\"Application/LD+JSON\">\\(a)</SCRIPT >",
        "<script type=\" application/ld+json \">\\(a)</script\t>",
    ] {
        assert_eq!(html_oracle::check(text), Ok(true), "{text}");
    }
}

/// A later placeholder after a URL prefix is judged with the ones before it empty, so a template
/// where an empty value would let the next one choose the host is refused, and the property
/// would catch one the tokeniser accepted.
#[test]
fn an_empty_value_cannot_hand_the_host_to_the_next() {
    for text in [
        "<a href=\"/\\(a)/\\(b)\">x</a>",
        "<a href=\"/\\(a)&bsol;\\(b)\">x</a>",
        "<a href=\"/\\(a)&sol;\\(b)\">x</a>",
        "<form action=\"/\\(a)/\\(b)/login\"></form>",
    ] {
        assert_eq!(html_oracle::check(text), Ok(false), "{text}");
    }
}

/// A script is a JSON data block only when its type is exactly one of the two and its body is one
/// placeholder: any other placeholder in a script is refused, so the property has nothing to check.
#[test]
fn only_a_whole_json_body_takes_a_placeholder_in_a_script() {
    for text in [
        "<script>\\(a)</script>",
        "<script type=\"module\">\\(a)</script>",
        "<script type=\"importmap\">\\(a)</script>",
        "<script type=\"speculationrules\">\\(a)</script>",
        "<script type=\"application/json x\">\\(a)</script>",
        "<script type=\"application/json\" type=\"x\">\\(a)</script>",
        "<script type=\"application/json\" src=\"a.js\">\\(a)</script>",
        "<script type=\"application&#47;json\">\\(a)</script>",
        "<script type=\"\\(t)\">\\(a)</script>",
        "<script type=\"application/json\">x\\(a)</script>",
        "<script type=\"application/json\">\\(a)x</script>",
        "<script type=\"application/json\">\\(a)\\(b)</script>",
        "<script type=\"application/json\"><\\(a)</script>",
        "<script type=\"application/json\">\\(a)<!-- </script>",
    ] {
        assert_eq!(html_oracle::check(text), Ok(false), "{text}");
        let a = bynk_check::html_template::analyse_template(text);
        let refused = match a.analysis.holes() {
            Err(_) => true,
            Ok(holes) => holes.iter().any(|h| !matches!(h, Some(Ok(_)))),
        };
        assert!(refused, "{text} is refused");
    }
}

/// The generator is not vacuous: a fair share of what it makes is accepted with placeholders in
/// it, so the property above is checked on real templates, not only on refusals.
#[test]
fn the_generator_reaches_accepted_templates_with_placeholders() {
    use proptest::strategy::ValueTree;
    let mut runner = proptest::test_runner::TestRunner::deterministic();
    let strategy = prop::collection::vec(piece(), 0..12);
    let (mut accepted, total) = (0, 2000);
    for _ in 0..total {
        let text = render(&strategy.new_tree(&mut runner).unwrap().current());
        if text.contains("\\(") && html_oracle::check(&text) == Ok(true) {
            accepted += 1;
        }
    }
    assert!(
        accepted * 10 >= total,
        "only {accepted} of {total} generated templates were accepted with a placeholder"
    );
}

/// The oracle bites (§12): a byte changed in a hashed text, a text dropped from the set, and a
/// text added that is in no element each make the inline-code property fail, so it is not vacuous.
#[test]
fn the_inline_code_property_bites() {
    use bynk_check::html_template::{analyse_template, inline_code};
    let page = "<p>x</p><script>run(1);</script><style>p{color:red}</style>";
    let set = inline_code(&analyse_template(page).analysis.tokens);
    assert_eq!(html_oracle::inline_code_agrees(&set, page), Ok(()));

    let mut changed = set.clone();
    changed.scripts[0] = "run(2);".to_string();
    assert!(html_oracle::inline_code_agrees(&changed, page).is_err());

    let mut dropped = set.clone();
    dropped.styles.clear();
    assert!(html_oracle::inline_code_agrees(&dropped, page).is_err());

    let mut extra = set.clone();
    extra.scripts.push("other()".to_string());
    assert!(html_oracle::inline_code_agrees(&extra, page).is_err());

    // CRLF in the template is LF in the page the browser parses.
    let crlf = page.replace("run(1);", "a\r\nb");
    let set = inline_code(&analyse_template(&crlf).analysis.tokens);
    assert_eq!(set.scripts, vec!["a\nb"]);
}

/// Each mixed shape, on its own, agrees with the browser (the property above reaches them only by
/// chance among the other pieces).
#[test]
fn mixed_html_and_foreign_inline_code_agrees_with_a_browser() {
    for text in MIXED {
        assert_eq!(html_oracle::check(text), Ok(true), "{text}");
    }
}

/// #4787: a script whose `type` is written with character references is the script a browser reads: the
/// hashed set is the set of inline scripts the browser runs, and the listing finds the speculation rules.
#[test]
fn an_encoded_script_type_agrees_with_a_browser() {
    for text in [
        "<script type=\"text/&#106;avascript\">run()</script>",
        "<script type=\"&#x6D;odule\">run()</script>",
        "<SCRIPT TYPE='application/&#x6A;avascript'>run()</SCRIPT>",
        "<script type=\"text/javascript&#59; charset=utf-8\">run()</script>",
        "<script type=\"&#32;text/javascript&#9;\">run()</script>",
        "<script type=\"&#105;mportmap\">{}</script>",
        "<script type=\"application/&#106;son\">{}</script>",
        "<script type=\"text/&#112;lain\">not code</script>",
        "<script type=\"speculation&#114;ules\">{}</script>",
        "<script type=\"text/&#106;avascript\" src=\"a.js\"></script>",
        "<svg><script type=\"text/&#106;avascript\">run()</script></svg>",
    ] {
        assert_eq!(html_oracle::check(text), Ok(true), "{text}");
        assert_eq!(html_oracle::check_fragment(text), Ok(true), "{text}");
    }
}

/// Every load in `LOADS` agrees with a browser, on its own, as a template and as a fragment (#4744).
#[test]
fn script_and_stylesheet_loads_agree_with_a_browser() {
    for text in LOADS {
        assert_eq!(html_oracle::check(text), Ok(true), "{text}");
        assert_eq!(html_oracle::check_fragment(text), Ok(true), "{text}");
    }
}

/// The oracle for loads bites too: the loads and `javascript:` URLs a browser finds are the ones the
/// compiler must list, so dropping one from its list fails the property, for each kind.
#[test]
fn the_cross_origin_listing_property_bites() {
    use bynk_check::html_template::{BlockedKind, analyse_template};
    let page = concat!(
        "<script src=\"https://x/a.js\"></script>",
        "<link rel=\"stylesheet\" href=\"//x/a.css\">",
        "<a href=\"javascript:go()\">x</a>",
    );
    let a = analyse_template(page);
    assert_eq!(html_oracle::blocked_agrees(&a, page, &|_| {}), Ok(()));
    for kind in [
        "cross_origin_script",
        "cross_origin_stylesheet",
        "javascript_url",
    ] {
        let dropped = html_oracle::blocked_agrees(&a, page, &|f| {
            f.retain(|b| b.kind.code() != kind);
        });
        assert!(dropped.is_err(), "dropping {kind} must fail the property");
    }
    // And a kind the page does not hold changes nothing.
    assert_eq!(
        html_oracle::blocked_agrees(&a, page, &|f| f
            .retain(|b| !matches!(b.kind, BlockedKind::BaseHref))),
        Ok(())
    );
}

/// The browser and the `url` crate, with no help from the compiler, find these loads and `javascript:`
/// URLs (an empty compiler list fails the property), and find nothing in the markup beside them (an
/// empty list passes it): the forms the listing's unit tests name are the browser's own reading.
#[test]
fn the_browser_finds_exactly_the_loads_the_listing_names() {
    use bynk_check::html_template::analyse_template;
    let found: &[&str] = &[
        "<script src=\"https://cdn.example/a.js\"></script>",
        "<SCRIPT SRC='HTTP://CDN.EXAMPLE/a.js'></SCRIPT>",
        "<script src=//cdn.example/a.js></script>",
        "<script src=\"\\\\cdn.example/a.js\"></script>",
        "<script src=\"/\\cdn.example/a.js\"></script>",
        "<script src=\"https:cdn.example/a.js\"></script>",
        "<script src=\"data:text/javascript,1\"></script>",
        "<script src=\"blob:https://x/u\"></script>",
        "<script src=\"&#104;ttps://cdn.example/a.js\"></script>",
        "<script src=\"&sol;&sol;cdn.example/a.js\"></script>",
        "<script src=\" \thttps://cdn.example/a.js\n\"></script>",
        "<script type=\"module\" src=\"https://x/a.js\"></script>",
        "<script type=\"text/&#106;avascript\" src=\"https://x/a.js\"></script>",
        "<svg><script href=\"https://x/a.js\"></script></svg>",
        "<svg><script xlink:href=\"//x/a.js\"></script></svg>",
        "<template><script src=\"https://x/a.js\"></script></template>",
        "<link rel=\"stylesheet\" href=\"https://x/a.css\">",
        "<link href=\"//x/a.css\" REL=\"Alternate Stylesheet\">",
        "<link rel=\"style&#115;heet\" href=\"https://x/a.css\">",
        "<link rel=\"preload\" as=\"style\" href=\"https://x/a.css\">",
        "<link rel=\"preload\" as=\"script\" href=\"https://x/a.js\">",
        "<link rel=\"modulepreload\" href=\"https://x/a.js\">",
        "<a href=\"javascript:go()\">x</a>",
        "<a href=\"JavaScript:go()\">x</a>",
        "<a href=\"java&Tab;script:go()\">x</a>",
        "<a href=\" javascript:go()\">x</a>",
        "<form action=\"javascript:go()\"></form>",
        "<button formaction=\"javascript:go()\"></button>",
        "<iframe src=\"javascript:go()\"></iframe>",
        "<script src=\"javascript:go()\"></script>",
    ];
    let not_found: &[&str] = &[
        "<script src=\"/a.js\"></script><script src=\"a.js\"></script><script src=\"./a.js\"></script>",
        "<script src=\"../a.js\"></script><script src=\"?v=2\"></script><script src=\"#top\"></script>",
        "<script src=\"/a:b.js\"></script><script src=\"a/b:c.js\"></script>",
        "<script type=\"text/plain\" src=\"https://x/a.js\"></script>",
        "<script type=\"application/json\" src=\"https://x/a.js\"></script>",
        "<script type=\"importmap\" src=\"https://x/a.js\"></script>",
        "<script type=\"speculationrules\" src=\"https://x/a.js\"></script>",
        "<script href=\"https://x/a.js\"></script>",
        "<svg><script src=\"https://x/a.js\"></script></svg>",
        "<math><script href=\"https://x/a.js\"></script></math>",
        "<link rel=\"stylesheet\" href=\"/a.css\"><link rel=\"stylesheet\" href=\"a.css\">",
        "<link rel=\"preload\" as=\"image\" href=\"https://x/a.png\">",
        "<link rel=\"preload\" href=\"https://x/a.css\">",
        "<link rel=\"icon\" href=\"https://x/a.ico\"><link rel=\"canonical\" href=\"https://x/\">",
        "<link rel=\"prefetch\" href=\"https://x/a.css\">",
        "<a href=\"https://x/\">x</a><img src=\"https://x/a.png\"><iframe src=\"https://x/\"></iframe>",
        "<a href=\"/javascript:go()\">x</a><a href=\"x/javascript:go()\">y</a>",
        "<style>@import url(https://x/a.css);</style>",
    ];
    for page in found {
        let a = analyse_template(page);
        assert_eq!(
            html_oracle::blocked_agrees(&a, page, &|_| {}),
            Ok(()),
            "{page}"
        );
        assert!(
            html_oracle::blocked_agrees(&a, page, &|f| f.clear()).is_err(),
            "the browser finds nothing in {page}"
        );
    }
    for page in not_found {
        let a = analyse_template(page);
        assert_eq!(
            html_oracle::blocked_agrees(&a, page, &|f| f.clear()),
            Ok(()),
            "{page}"
        );
    }
}

/// The listing's own oracle bites (§12): a construct dropped from what the compiler lists makes the
/// property fail, so it is not vacuous.
#[test]
fn the_blocked_listing_property_bites() {
    use bynk_check::html_template::analyse_template;
    let page = "<p style=\"a:b\" onclick=\"go()\">x</p><base href=\"/\"><embed src=\"b\">";
    let a = analyse_template(page);
    assert_eq!(html_oracle::blocked_agrees(&a, page, &|_| {}), Ok(()));
    assert!(
        html_oracle::blocked_agrees(&a, page, &|f| {
            f.pop();
        })
        .is_err()
    );
}

/// #4809: the property fills placeholders with marker strings and looks for them in the browser's
/// tree. A template that already holds one of those strings as its own text, here as part of an
/// attribute value, was found there too, and the property blamed the tokeniser for the
/// placeholder's context: the first scheduled fuzz run on `main` read `zqmark0q` in the literal
/// `type` of a `<scripp>` as the placeholder. The strings are chosen so that they are not in the
/// input, and the tokeniser was right all along: the placeholder is element text.
#[test]
fn a_template_holding_the_oracles_own_marker_text_is_judged_by_its_placeholders() {
    for text in [
        // The fuzz crash, as found (#4809).
        "<scripp type=\"applicazqmark0q/json\">\\(a\\(b)/script>",
        "<p title=\"zqmark0q\">\\(a)</p>",
        "<p>zqmark0q \\(a)</p>",
        "<p title=\"zqmark1q\">\\(a) \\(b)</p>",
        "<a href=\"https://zqhost.example/\\(a)\">x</a>",
        "<p>zqfollow onerror=zqy>zqfollow</p>\\(a)",
        // The same strings spelled with character references, which the browser decodes.
        "<p title=\"zq&#109;ark0q\">\\(a)</p>",
        "<p>zq&#x6d;ark0q \\(a)</p>",
        "<a href=\"//zqho&#115;t.example/\\(a)\">x</a>",
        "<a title=\"zqfollo&#119;\" href=\"/x/\\(a)\">x</a>",
        "<p title=\"zq&#121;\">\\(a)</p>",
    ] {
        assert!(
            html_oracle::check(text).is_ok(),
            "{text}: {:?}",
            html_oracle::check(text)
        );
        assert!(
            html_oracle::check_fragment(text).is_ok(),
            "{text}: {:?}",
            html_oracle::check_fragment(text)
        );
    }
}

/// #4914: every reproducer kept under `fuzz/seeds/template` passes the fuzz target's two invariants: the oracle, as a template and as a
/// fragment, and every refusal points inside the input, on a character boundary. They are the crash inputs of the scheduled fuzz runs of 27 Nov to 1 Dec, each of which
/// already held `zqmark0q`, the oracle's first marker, as its own text (a title, an entity, an
/// attribute value); the oracle now chooses markers the input lacks (#4810), and the checker was
/// right on all of them. The directory is read, so a reproducer added later is checked too.
#[test]
fn every_kept_fuzz_reproducer_passes_the_oracle() {
    use bynk_check::html_template::{At, analyse_fragment, analyse_template};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fuzz/seeds/template");
    let (mut seen, mut accepted) = (0, 0);
    for entry in std::fs::read_dir(&dir).expect("the reproducer directory") {
        let path = entry.expect("an entry").path();
        let bytes = std::fs::read(&path).expect("a reproducer");
        let text = String::from_utf8(bytes).expect("a reproducer is UTF-8, as the target requires");
        // The target's other invariant: every refusal points inside the input, on a character boundary.
        for markup in [
            analyse_template(&text).analysis.markup,
            analyse_fragment(&text).analysis.markup,
        ] {
            for r in &markup {
                if let At::Offset(o) = r.at {
                    assert!(
                        o <= text.len() && text.is_char_boundary(o),
                        "{}: refusal at {o} in {} bytes",
                        path.display(),
                        text.len()
                    );
                }
            }
        }
        match html_oracle::check(&text) {
            Ok(true) => accepted += 1,
            Ok(false) => {}
            Err(why) => panic!("{}: {why}", path.display()),
        }
        assert!(
            html_oracle::check_fragment(&text).is_ok(),
            "{}: {:?}",
            path.display(),
            html_oracle::check_fragment(&text)
        );
        seen += 1;
    }
    assert!(seen >= 6, "expected the kept reproducers, found {seen}");
    assert!(
        accepted >= 1,
        "the oracle judged no reproducer, so the test proves nothing"
    );
}

/// #4873: the tree builder clones a formatting element, attributes and all, when it runs the adoption
/// agency algorithm or reconstructs the active formatting elements. The clone is the same construct
/// as its source and a computed policy blocks it as it blocks the source, so the property counts it
/// once. The first scheduled differential failure on `main` was `<a style=""><form><a>`: the browser's
/// tree holds two `style` attributes, the compiler lists one, and the lists are not wrong.
#[test]
fn a_cloned_formatting_element_is_the_same_construct_as_its_source() {
    let page = "<a style=\"\"><form><a>";
    // The cause, pinned: the browser holds a second `style`, and the compiler lists the one written.
    assert_eq!(html_oracle::browser_style_attributes(page), 2);
    let listed = bynk_check::html_template::blocked_constructs(
        &bynk_check::html_template::analyse_template(page).analysis,
    );
    assert_eq!(listed.len(), 1, "{listed:?}");
    // And the property holds for it, in a template and in a fragment.
    assert_eq!(html_oracle::check(page), Ok(true));
    assert_eq!(html_oracle::check_fragment(page), Ok(true));
}

/// Every formatting element, in the shapes that clone one, for each construct a policy blocks that a
/// formatting element can carry: the property holds, so no clone is read as a missing construct.
#[test]
fn every_formatting_element_clones_without_failing_the_property() {
    const FORMATTING: [&str; 14] = [
        "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt",
        "u",
    ];
    // The adoption agency (a misnested end tag), reconstructing in a new block, and the `<a>` start
    // tag that closes the active `<a>`.
    let shapes = [
        "<X A><form><X>",
        "<p><X A></p><p>t</p>",
        "<X A><p>t</X>u</p>",
        "<X A><div><div><span>t</X>",
        "<X A><table><X>",
        "<X A><li><X>t",
        "<p><X A><div>t</X>u</div>",
    ];
    for name in FORMATTING {
        let mut attrs = vec!["style=\"\"", "onclick=\"x\"", "style=\"a\" onfocus=\"y\""];
        if name == "a" {
            attrs.push("href=\"javascript:x\"");
        }
        for shape in shapes {
            for attr in &attrs {
                let page = shape
                    .replace("<X A>", &format!("<{name} {attr}>"))
                    .replace("<X>", &format!("<{name}>"));
                assert!(
                    html_oracle::check(&page).is_ok(),
                    "{page}: {:?}",
                    html_oracle::check(&page)
                );
                assert!(
                    html_oracle::check_fragment(&page).is_ok(),
                    "{page}: {:?}",
                    html_oracle::check_fragment(&page)
                );
            }
        }
    }
}

/// Two different formatting elements are two constructs, clones or not: collapsing a clone must not
/// hide a distinct one.
#[test]
fn distinct_formatting_constructs_are_not_collapsed() {
    use bynk_check::html_template::analyse_template;
    // Two source tags, a clone of the first between them: the browser holds three, the compiler lists
    // two, and dropping either listed construct must fail the property.
    let distinct = "<a style=\"a\"><form><a style=\"b\">";
    // Two identical source tags are two constructs, not one clone of the other.
    let twin = "<b style=\"\">1</b><b style=\"\">2</b>";
    for page in [distinct, twin, "<a style=\"\"><form><a>"] {
        assert_eq!(html_oracle::check(page), Ok(true), "{page}");
        let analysis = analyse_template(page);
        let err = html_oracle::blocked_agrees(&analysis, page, &|found| found.clear())
            .expect_err("an empty listing does not cover the page");
        assert!(err.contains("the compiler lists"), "{err}");
    }
    for page in [distinct, twin] {
        let analysis = analyse_template(page);
        let err = html_oracle::blocked_agrees(&analysis, page, &|found| {
            found.pop();
        })
        .expect_err("dropping one of two source constructs does not cover the page");
        assert!(err.contains("the compiler lists"), "{err}");
    }
}
