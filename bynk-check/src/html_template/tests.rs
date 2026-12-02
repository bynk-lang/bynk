//! The tokeniser's contexts and refusals, one case each (typed-HTML §5.2, §5.3,
//! §6). The checker-level fixtures, named after each context and code, live in
//! `bynk-tests`; these pin the tokeniser alone.

use super::tokeniser::{self, Context, Initial, Kind, Token};
use super::*;

/// The outcome of each placeholder in `text`: `Ok(context)` or `Err(kind)`,
/// and the kind of the first markup refusal, if any.
fn judge(text: &str) -> (Vec<Result<Context, Kind>>, Option<Kind>) {
    let a = analyse_template(text);
    let holes = (0..a.split.placeholders.len())
        .map(|n| match a.analysis.holes.get(n).cloned().flatten() {
            Some(Ok(c)) => Ok(c),
            Some(Err(r)) => Err(r.code),
            None => panic!("placeholder {n} of {text:?} was not judged"),
        })
        .collect();
    (holes, a.analysis.markup.first().map(|r| r.code))
}

fn only(text: &str) -> Result<Context, Kind> {
    let (holes, markup) = judge(text);
    assert_eq!(markup, None, "markup refused in {text:?}");
    assert_eq!(holes.len(), 1, "one placeholder in {text:?}");
    holes.into_iter().next().unwrap()
}

fn markup(text: &str) -> Kind {
    judge(text)
        .1
        .unwrap_or_else(|| panic!("expected {text:?} to be refused"))
}

fn attr(element: &str, attr: &str) -> Context {
    Context::Attr {
        element: element.into(),
        attr: attr.into(),
    }
}

#[test]
fn c1_element_text() {
    assert_eq!(only("<p>\\(t)</p>"), Ok(Context::Text));
    assert_eq!(only("\\(t)"), Ok(Context::Text));
    assert_eq!(only("<div><b>x</b> \\(t) &amp; y</div>"), Ok(Context::Text));
    // A `<` that opens no tag is text, and the state does not change.
    assert_eq!(only("a < b \\(t)"), Ok(Context::Text));
    // Static inline SVG with no placeholder keeps working.
    assert_eq!(only("<svg><path d=\"M0\"/></svg>\\(t)"), Ok(Context::Text));
}

#[test]
fn c2_rcdata() {
    let title = Context::Rcdata {
        element: "title".into(),
    };
    assert_eq!(only("<title>\\(t)</title>"), Ok(title.clone()));
    assert_eq!(only("<TITLE>a \\(t) b</Title >"), Ok(title));
    assert_eq!(
        only("<textarea name=\"n\">\\(t)</textarea>"),
        Ok(Context::Rcdata {
            element: "textarea".into()
        })
    );
    // After `</` a value could complete the end tag, so it is refused.
    assert_eq!(
        only("<title></\\(t)</title>"),
        Err(tokeniser::Kind::Unsupported)
    );
    assert_eq!(
        only("<title></ti\\(t)</title>"),
        Err(tokeniser::Kind::Unsupported)
    );
    assert_eq!(
        only("<title><\\(t)</title>"),
        Err(tokeniser::Kind::Unsupported)
    );
}

#[test]
fn c3_quoted_attribute() {
    assert_eq!(only("<img alt=\"\\(a)\">"), Ok(attr("img", "alt")));
    assert_eq!(only("<img alt='\\(a)'>"), Ok(attr("img", "alt")));
    assert_eq!(only("<p class=\"x \\(a) y\">"), Ok(attr("p", "class")));
    assert_eq!(
        only("<meta name=\"d\" content=\"\\(a)\">"),
        Ok(attr("meta", "content"))
    );
}

#[test]
fn c4_unquoted_attribute() {
    assert_eq!(only("<img alt=\\(a)>"), Err(tokeniser::Kind::Unquoted));
    assert_eq!(only("<img alt=x\\(a)>"), Err(tokeniser::Kind::Unquoted));
}

#[test]
fn c8_script() {
    assert_eq!(
        only("<script>var x = \\(a);</script>"),
        Err(tokeniser::Kind::InScript)
    );
    assert_eq!(
        only("<script type=\"module\">\\(a)</script>"),
        Err(tokeniser::Kind::InScript)
    );
    // A placeholder-shaped regular expression in a script is refused too.
    assert_eq!(
        only("<script>/\\(x)/.test(s)</script>"),
        Err(tokeniser::Kind::InScript)
    );
}

/// Each placeholder's outcome in `text`, with the refusal itself.
fn script_holes(text: &str) -> Vec<Option<Result<Context, tokeniser::Refusal>>> {
    analyse_template(text).analysis.holes
}

#[test]
fn c9_json_data_block() {
    // The two types, ASCII case aside and trimmed, and the whole body one placeholder.
    for t in [
        "<script type=\"application/json\">\\(a)</script>",
        "<script type=\"application/ld+json\">\\(a)</script>",
        "<SCRIPT TYPE=\"Application/JSON\">\\(a)</SCRIPT >",
        "<script type=' application/json\t'>\\(a)</script>",
        "<script id=d type=application/json>\\(a)</script>",
        "<script type=\"application/json\">\n\t\\(a)\r\n</script>",
        "<script type=\"application/json\">\\(a)</script\t>",
    ] {
        assert_eq!(only(t), Ok(Context::JsonData), "{t}");
    }
}

#[test]
fn c9_refuses_all_but_a_whole_body_of_a_json_data_block() {
    for t in [
        // Not a data block: no `type`, another type, or a type with more in it.
        "<script>\\(a)</script>",
        "<script type=\"module\">\\(a)</script>",
        "<script type=\"importmap\">\\(a)</script>",
        "<script type=\"speculationrules\">\\(a)</script>",
        "<script type=\"text/javascript\">\\(a)</script>",
        "<script type=\"application/json x\">\\(a)</script>",
        "<script type=\"application/json; charset=utf-8\">\\(a)</script>",
        "<script type=\"application/vnd.api+json\">\\(a)</script>",
        "<script type=\"application&#47;json\">\\(a)</script>",
        "<script type=\"\">\\(a)</script>",
        // A `src` loads a resource, so the body is not the data.
        "<script type=\"application/json\" src=\"a.json\">\\(a)</script>",
        // A placeholder in the `type`, so what the script is cannot be known.
        "<script type=\"\\(t)\">\\(a)</script>",
        // Not the whole body.
        "<script type=\"application/json\">x\\(a)</script>",
        "<script type=\"application/json\">\\(a)x</script>",
        "<script type=\"application/json\">\\(a)\\(b)</script>",
        "<script type=\"application/json\">{\"a\":\\(a)}</script>",
        "<script type=\"application/json\"><\\(a)</script>",
        "<script type=\"application/json\">\\(a)<!-- </script>",
    ] {
        let hs = script_holes(t);
        assert!(
            hs.iter()
                .any(|h| matches!(h, Some(Err(r)) if r.code == Kind::InScript)),
            "{t}: {hs:?}"
        );
    }
}

/// A second `type` is a repeated attribute, which the tokeniser refuses wherever it is: a browser reads
/// only the first, so a `<script type="application/json" type="module">` would be read two ways.
#[test]
fn c9_refuses_a_second_type() {
    for t in [
        "<script type=\"application/json\" type=\"module\">\\(a)</script>",
        "<script type=\"module\" type=\"application/json\">\\(a)</script>",
        "<script TYPE=\"application/json\" type=\"module\">x</script>",
    ] {
        let a = analyse_template(t);
        let first = a.analysis.markup.first();
        assert!(
            first.is_some_and(|r| r.code == Kind::Unsupported && r.message.contains("is repeated")),
            "{t}: {first:?}"
        );
    }
}

#[test]
fn c9_says_why_a_script_is_not_a_json_data_block() {
    let why = |t: &str| match script_holes(t).into_iter().flatten().next() {
        Some(Err(r)) => r.note.unwrap_or_default(),
        other => panic!("{t}: {other:?}"),
    };
    assert!(why("<script>\\(a)</script>").contains("no `type`"));
    assert!(
        why("<script type=\"application/json x\">\\(a)</script>").contains("application/json x")
    );
    assert!(why("<script type=\"application/json\" src=\"x\">\\(a)</script>").contains("`src`"));
    assert!(why("<script type=\"application/json\">x\\(a)</script>").contains("whole body"));
}

#[test]
fn c10_style() {
    assert_eq!(
        only("<style>p { color: \\(c) }</style>"),
        Err(tokeniser::Kind::InStyle)
    );
    assert_eq!(
        only("<p style=\"color: \\(c)\">"),
        Err(tokeniser::Kind::InStyle)
    );
}

#[test]
fn c11_code_attributes() {
    assert_eq!(
        only("<a onclick=\"\\(a)\">"),
        Err(tokeniser::Kind::InCodeAttribute)
    );
    assert_eq!(
        only("<iframe srcdoc=\"\\(a)\"></iframe>"),
        Err(tokeniser::Kind::InCodeAttribute)
    );
    assert_eq!(
        only("<meta http-equiv=\"refresh\" content=\"\\(a)\">"),
        Err(tokeniser::Kind::InCodeAttribute)
    );
    // `http-equiv` after `content` still counts.
    assert_eq!(
        only("<meta content=\"\\(a)\" http-equiv=\"refresh\">"),
        Err(tokeniser::Kind::InCodeAttribute)
    );
    assert_eq!(
        only("<script type=\"\\(a)\"></script>"),
        Err(tokeniser::Kind::InCodeAttribute)
    );
    assert_eq!(
        only("<link rel=\"\\(a)\">"),
        Err(tokeniser::Kind::InCodeAttribute)
    );
}

fn url(element: &str, attr: &str, whole: bool) -> Context {
    Context::Url {
        element: element.into(),
        attr: attr.into(),
        whole,
    }
}

fn code(element: &str, attr: &str) -> Context {
    Context::CodeLoading {
        element: element.into(),
        attr: attr.into(),
    }
}

#[test]
fn c5_whole_url() {
    assert_eq!(only("<a href=\"\\(h)\">"), Ok(url("a", "href", true)));
    assert_eq!(only("<img src='\\(h)'>"), Ok(url("img", "src", true)));
    assert_eq!(
        only("<form action=\"\\(h)\">"),
        Ok(url("form", "action", true))
    );
    assert_eq!(
        only("<button formaction=\"\\(h)\">"),
        Ok(url("button", "formaction", true))
    );
    assert_eq!(
        only("<img data-src=\"\\(h)\">"),
        Ok(url("img", "data-src", true))
    );
    // Surrounding spaces are stripped by the URL parser.
    assert_eq!(only("<a href=\" \\(h) \">"), Ok(url("a", "href", true)));
    // Only a literal query or fragment may follow an `Href`.
    assert_eq!(
        only("<a href=\"\\(h)#reviews\">"),
        Ok(url("a", "href", true))
    );
    assert_eq!(only("<a href=\"\\(h)?tab=1\">"), Ok(url("a", "href", true)));
    for t in [
        "<a href=\"\\(h)/x\">",
        "<a href=\"\\(h):x\">",
        "<a href=\"\\(h)&#47;x\">",
    ] {
        assert_eq!(only(t), Err(Kind::UrlPrefix), "{t}");
    }
    assert_eq!(
        judge("<a href=\"\\(base)/\\(path)\">").0,
        vec![Err(Kind::UrlPrefix), Err(Kind::UrlPrefix)]
    );
    assert_eq!(
        judge("<a href=\"\\(h)?q=\\(x)\">").0,
        vec![Err(Kind::UrlPrefix), Err(Kind::UrlPrefix)]
    );
}

#[test]
fn c6_partial_url() {
    for t in [
        "<a href=\"/orders/\\(id)\">",
        "<a href=\"/\\(id)\">",
        "<a href=\"./\\(id)\">",
        "<a href=\"?q=\\(id)\">",
        "<a href=\"#\\(id)\">",
        "<a href=\"https://example.com/u/\\(id)\">",
        "<a href=\"HTTP://example.com?q=\\(id)\">",
        "<a href=\"/search?q=a&amp;page=\\(id)\">",
        "<a href=\"/a?x=1&y=\\(id)\">",
    ] {
        assert_eq!(only(t), Ok(url("a", "href", false)), "{t}");
    }
    assert_eq!(
        judge("<a href=\"/u/\\(a)/\\(b)/edit\">").0,
        vec![Ok(url("a", "href", false)), Ok(url("a", "href", false))]
    );
    // A later placeholder is judged with the ones before it empty: `/\(a)/\(b)`
    // with `a` empty is `//b`, so `b` would choose the host.
    for t in [
        "<a href=\"/\\(a)/\\(b)\">",
        "<a href=\"/\\(a)&bsol;\\(b)\">",
        "<a href=\"/\\(a)&sol;\\(b)\">",
        "<a href=\"/\\(a)&#47;\\(b)\">",
        "<a href=\"/\\(a)\\(b)/\\(c)\">",
    ] {
        let (got, _) = judge(t);
        assert_eq!(got[0], Ok(url("a", "href", false)), "{t:?}");
        assert!(got[1..].contains(&Err(Kind::UrlPrefix)), "{t:?}: {got:?}");
    }
    assert_eq!(
        judge("<a href=\"/x/\\(a)/\\(b)\">").0,
        vec![Ok(url("a", "href", false)), Ok(url("a", "href", false))]
    );
    assert_eq!(
        judge("<a href=\"?q=\\(a)//\\(b)\">").0,
        vec![Ok(url("a", "href", false)), Ok(url("a", "href", false))]
    );
    for t in [
        "<a href=\"https://\\(x)\">",
        "<a href=\"https://example.com\\(x)\">",
        "<a href=\"//\\(x)\">",
        "<a href=\"/&#47;\\(x)\">",
        "<a href=\"/&#92;\\(x)\">",
        "<a href=\"/&sol;\\(x)\">",
        "<a href=\"/\n/\\(x)\">",
        "<a href=\"/\t/\\(x)\">",
        "<a href=\" //\\(x)\">",
        "<a href=\"javascript:\\(x)\">",
        "<a href=\"ftp://h/\\(x)\">",
        "<a href=\"x\\(x)\">",
        "<a href=\"../\\(x)\">",
    ] {
        assert_eq!(only(t), Err(Kind::UrlPrefix), "{t:?}");
    }
}

#[test]
fn c7_code_loading() {
    assert_eq!(
        only("<script src=\"\\(app)\"></script>"),
        Ok(code("script", "src"))
    );
    assert_eq!(
        only("<link rel=\"stylesheet\" href=\"\\(css)\">"),
        Ok(code("link", "href"))
    );
    assert_eq!(only("<link href=\"\\(css)\">"), Ok(code("link", "href")));
    assert_eq!(
        only("<link rel=\"alternate stylesheet\" href=\"\\(css)\">"),
        Ok(code("link", "href"))
    );
    assert_eq!(
        only("<object data=\"\\(x)\"></object>"),
        Ok(code("object", "data"))
    );
    assert_eq!(only("<embed src=\"\\(x)\">"), Ok(code("embed", "src")));
    // A navigational `rel` makes `<link href>` an ordinary URL.
    assert_eq!(
        only("<link rel=\"canonical\" href=\"\\(h)\">"),
        Ok(url("link", "href", true))
    );
    assert_eq!(
        only("<link href=\"\\(h)\" REL=\"Alternate Icon\">"),
        Ok(url("link", "href", true))
    );
    for t in [
        "<script src=\"/static/\\(name).js\"></script>",
        "<script src=\"\\(a)\\(b)\"></script>",
        "<link rel=\"stylesheet\" href=\"/css/\\(x)\">",
        "<script src=\"\\(app)?v=1\"></script>",
    ] {
        assert_eq!(judge(t).0[0], Err(Kind::CodeLoadingNotAsset), "{t}");
    }
}

#[test]
fn iframe_src_is_pinned_in_four_cases() {
    // No `sandbox`: code-loading.
    assert_eq!(
        only("<iframe src=\"\\(x)\"></iframe>"),
        Ok(code("iframe", "src"))
    );
    // A literal `sandbox` that isolates: an ordinary URL.
    assert_eq!(
        only("<iframe src=\"\\(x)\" sandbox=\"allow-forms\"></iframe>"),
        Ok(url("iframe", "src", true))
    );
    assert_eq!(
        only("<iframe sandbox src=\"\\(x)\"></iframe>"),
        Ok(url("iframe", "src", true))
    );
    // Scripts and the same origin together give no isolation: code-loading.
    assert_eq!(
        only("<iframe src=\"\\(x)\" sandbox=\"allow-scripts allow-same-origin\"></iframe>"),
        Ok(code("iframe", "src"))
    );
    // A placeholder in `sandbox` is refused, and makes `src` code-loading.
    assert_eq!(
        judge("<iframe src=\"\\(x)\" sandbox=\"\\(s)\"></iframe>").0,
        vec![Ok(code("iframe", "src")), Err(Kind::InCodeAttribute)]
    );
}

#[test]
fn c12_srcset_and_base() {
    assert_eq!(only("<img srcset=\"\\(h)\">"), Err(Kind::Srcset));
    assert_eq!(only("<link imagesrcset=\"\\(h)\">"), Err(Kind::Srcset));
    assert_eq!(only("<base href=\"\\(h)\">"), Err(Kind::Position));
    assert_eq!(only("<base target=\"\\(h)\">"), Err(Kind::Position));
}

#[test]
fn c13_positions() {
    for t in [
        "<\\(n)>",
        "<p\\(n)>",
        "<p \\(n)=\"x\">",
        "<p a\\(n)=\"x\">",
        "</p\\(n)>",
        "<p a=\"x\"\\(n)>",
        "<!-- \\(n) -->",
        "<!doctype \\(n)>",
        "<svg><text>\\(n)</text></svg>",
        "<svg width=\"\\(n)\"></svg>",
        "<math><mrow>\\(n)</mrow></math>",
        "<svg><![CDATA[\\(n)]]></svg>",
    ] {
        // The placeholder is refused; the markup around it may be too.
        assert_eq!(judge(t).0, vec![Err(tokeniser::Kind::Position)], "{t}");
    }
}

#[test]
fn c14_raw_text() {
    for t in [
        "<xmp>\\(n)</xmp>",
        "<iframe>\\(n)</iframe>",
        "<noembed>\\(n)</noembed>",
        "<noframes>\\(n)</noframes>",
        "<plaintext>\\(n)",
        "<noscript>\\(n)</noscript>",
    ] {
        assert_eq!(only(t), Err(tokeniser::Kind::InRawText), "{t}");
    }
    // A `<noscript>` left open.
    assert_eq!(markup("<noscript><p>x</p>"), tokeniser::Kind::InRawText);
}

#[test]
fn foreign_content_balances_within_one_piece() {
    // The three-fragment case: each piece alone.
    assert_eq!(markup("<svg>"), tokeniser::Kind::ForeignUnbalanced);
    assert_eq!(markup("</svg>"), tokeniser::Kind::ForeignUnbalanced);
    assert_eq!(
        markup("<math><mi>x</mi></math>"),
        tokeniser::Kind::ForeignUnbalanced
    );
    assert_eq!(
        markup("<svg><foreignObject></foreignObject></svg>"),
        tokeniser::Kind::ForeignUnbalanced
    );
    assert_eq!(markup("<svg><p></svg>"), tokeniser::Kind::ForeignUnbalanced);
    assert_eq!(markup("<svg><g></svg>"), tokeniser::Kind::ForeignUnbalanced);
    // Inside foreign content `<script>` does not switch the tokeniser.
    assert_eq!(
        judge("<svg><script>a</script></svg><p>\\(t)</p>").0,
        vec![Ok(Context::Text)]
    );
}

#[test]
fn select_holds_options_only() {
    assert_eq!(
        only("<select><option>\\(t)</option></select>"),
        Ok(Context::SelectText)
    );
    assert_eq!(
        markup("<select><xmp></xmp></select>"),
        tokeniser::Kind::Unsupported
    );
    assert_eq!(
        markup("<select><option>a</option>"),
        tokeniser::Kind::Unsupported
    );
}

#[test]
fn error_recovery_that_changes_a_context_is_refused() {
    for t in [
        "<p a=\"1\" a=\"2\">",
        "<p a<b=\"1\">",
        "<!-- never closed",
        "<!-->",
        "<!-- a --!> b -->",
        "<script>a</scriptx></script>",
        "<script><!-- a</script>",
        "<?php ?>",
        "</>",
        "</ x>",
        "<!x>",
        "<![CDATA[x]]>",
        "<p",
        "<p a=\"x",
        "<title>x",
        "<frameset></frameset>",
        "</p class=\"x\">",
        "<!doctype html public \"x\">",
    ] {
        assert_eq!(markup(t), tokeniser::Kind::Unsupported, "{t}");
    }
}

#[test]
fn a_placeholder_cannot_continue_a_character_reference() {
    assert_eq!(only("<p>&\\(t)</p>"), Err(tokeniser::Kind::Unsupported));
    assert_eq!(only("<p>&am\\(t)</p>"), Err(tokeniser::Kind::Unsupported));
    assert_eq!(only("<p a=\"&#\\(t)\">"), Err(tokeniser::Kind::Unsupported));
    // A finished reference is plain text.
    assert_eq!(only("<p>&amp; \\(t)</p>"), Ok(Context::Text));
}

#[test]
fn a_literal_backslash_paren_is_text() {
    let (holes, markup) = judge("<p>\\(x^2\\) &#92;(name) \\\\(name)</p>");
    assert!(holes.is_empty());
    assert_eq!(markup, None);
}

#[test]
fn tokens_are_what_a_browser_tokenises() {
    let a = tokeniser::tokenise(
        &tokeniser::chars("<!doctype html><p class=\"a\" id=x>t<!--c--></p><br/>"),
        Initial::Data,
    );
    assert!(a.markup.is_empty());
    assert_eq!(
        a.tokens,
        vec![
            Token::Doctype("html".into()),
            Token::StartTag {
                name: "p".into(),
                attrs: vec![("class".into(), "a".into()), ("id".into(), "x".into())],
                self_closing: false
            },
            Token::Chars("t".into()),
            Token::Comment("c".into()),
            Token::EndTag("p".into()),
            Token::StartTag {
                name: "br".into(),
                attrs: vec![],
                self_closing: true
            },
        ]
    );
}

#[test]
fn line_breaks_are_normalised_before_tokenising() {
    // A browser's input-stream preprocessing turns CRLF and a lone CR into LF
    // before it tokenises (§10), so each CR below is whitespace to it.
    for nl in ["\r", "\r\n"] {
        let t = |s: &str| s.replace('|', nl);
        assert_eq!(only(&t("<script|>\\(a)</script>")), Err(Kind::InScript));
        assert_eq!(
            only(&t("<a x|onclick=\"\\(a)\">")),
            Err(Kind::InCodeAttribute)
        );
        assert_eq!(
            only(&t("<a href=\"x\"|onclick=\"\\(a)\">")),
            Err(Kind::InCodeAttribute)
        );
        // The attribute is `href`, a URL attribute, not `x\rhref`.
        assert_eq!(only(&t("<a x|href=\"\\(a)\">")), Ok(url("a", "href", true)));
        assert_eq!(only(&t("<a href=\"/|/\\(a)\">")), Err(Kind::UrlPrefix));
        assert_eq!(
            only(&t("<title|>\\(a)</title>")),
            Ok(Context::Rcdata {
                element: "title".into()
            })
        );
        assert_eq!(only(&t("<style|>\\(a)</style>")), Err(Kind::InStyle));
        assert_eq!(
            only(&t("<noscript|>\\(a)</noscript>")),
            Err(Kind::InRawText)
        );
        assert_eq!(only(&t("<plaintext|>\\(a)")), Err(Kind::InRawText));
        assert_eq!(
            only(&t("<select|><option>\\(a)</option></select>")),
            Ok(Context::SelectText)
        );
        assert_eq!(
            markup(&t("<select|><xmp></xmp></select>")),
            Kind::Unsupported
        );
        assert_eq!(judge(&t("<svg|>\\(a)</svg>")).0, vec![Err(Kind::Position)]);
        // An attribute's name ends at the line break.
        assert_eq!(only(&t("<p|class=\"\\(a)\">")), Ok(attr("p", "class")));
        // A raw-text end tag may end with a line break before `>`.
        assert_eq!(
            only(&t("<textarea>x</textarea|><p>\\(a)</p>")),
            Ok(Context::Text)
        );
    }
}

#[test]
fn offsets_stay_offsets_into_the_file_as_written() {
    let a = analyse_template("<p>\r\n\r\n<\\(n)>");
    assert_eq!(a.split.placeholders[0].start, 8);
    let r = a.analysis.refused_holes().next().unwrap().1;
    assert_eq!(r.at, At::Hole(0));
    let a = analyse_template("\r\n<!-- x");
    assert_eq!(a.analysis.markup[0].at, At::Offset(2));
    // The pieces are normalised, ready to emit.
    let a = analyse_template("<p>a\r\nb\rc\\(t)\r</p>");
    assert_eq!(a.split.pieces[0].1, "<p>a\nb\nc");
    assert_eq!(a.split.pieces[1].1, "\n</p>");
}

#[test]
fn a_carriage_return_that_reaches_the_tokeniser_is_refused() {
    let a = tokeniser::analyse(&tokeniser::chars("<script\r>x</script>"));
    assert_eq!(a.markup[0].code, Kind::Unsupported);
    assert!(a.holes().is_err());
}

#[test]
fn a_hole_is_not_accepted_in_refused_markup() {
    let a = analyse_template("<p>\\(t)</p><!-- never closed");
    assert!(a.analysis.holes().is_err());
    assert_eq!(a.analysis.refused_holes().count(), 0);
}

#[test]
fn declarative_shadow_root_attributes_decide_the_template() {
    for a in [
        "shadowrootmode",
        "shadowrootdelegatesfocus",
        "shadowrootclonable",
        "shadowrootserializable",
    ] {
        assert_eq!(
            only(&format!("<template {a}=\"\\(a)\"></template>")),
            Err(Kind::InCodeAttribute),
            "{a}"
        );
    }
    // Static, they are ordinary markup.
    assert_eq!(
        only("<template shadowrootmode=\"open\"><p>\\(t)</p></template>"),
        Ok(Context::Text)
    );
}

/// The kind of the first markup refusal of `text` read as a fragment, if any.
fn fragment(text: &str) -> Option<Kind> {
    analyse_fragment(text)
        .analysis
        .markup
        .first()
        .map(|r| r.code)
}

#[test]
fn a_fragment_ends_in_the_data_state() {
    // Left inside a tag, an attribute, a comment or raw text, a fragment would let what follows
    // it finish the construct, so none of these is a fragment (§5.3).
    for t in [
        "<a",
        "<a href=\"x\"",
        "<a title=\"x",
        "<a b=x",
        "<!-- x",
        "<!doctype html",
        "</a",
        "<script>x",
        "<style>x",
        "<title>x",
        "<textarea>x",
        "<plaintext>",
        "<plaintext>x",
        "a <",
        "a </",
    ] {
        assert_eq!(fragment(t), Some(Kind::FragmentUnclosed), "{t}");
    }
    // Foreign content, `<noscript>` and `<select>` keep their own refusals.
    assert_eq!(fragment("<svg>"), Some(Kind::ForeignUnbalanced));
    assert_eq!(fragment("</svg>"), Some(Kind::ForeignUnbalanced));
    assert_eq!(fragment("<noscript>"), Some(Kind::InRawText));
    // A fragment may leave an element open, and end in text.
    for t in [
        "",
        "a",
        "<ul>",
        "<p>x",
        "<b><i>x",
        "<table><tr>",
        "a & b",
        "&am",
        "a > b",
    ] {
        assert_eq!(fragment(t), None, "{t}");
    }
}

#[test]
fn a_template_may_end_where_a_fragment_may_not() {
    // A template is a whole page, so a `<plaintext>` that runs to its end is a page.
    assert_eq!(judge("<p>x</p><plaintext>y").1, None);
    assert_eq!(
        fragment("<p>x</p><plaintext>y"),
        Some(Kind::FragmentUnclosed)
    );
}

#[test]
fn a_fragment_judges_its_holes_as_a_template_does() {
    let a = analyse_fragment("<p class=\"\\(a)\">\\(b)</p><a href=\"/x/\\(c)\">y</a>");
    let holes = a.analysis.holes().expect("accepted");
    assert_eq!(holes.len(), 3);
    assert!(matches!(holes[0], Some(Ok(Context::Attr { .. }))));
    assert_eq!(holes[1], Some(Ok(Context::Text)));
    assert!(matches!(
        holes[2],
        Some(Ok(Context::Url { whole: false, .. }))
    ));
}
