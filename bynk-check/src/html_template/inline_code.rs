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
    let Some((_, ty)) = attrs.iter().find(|(n, _)| n == "type") else {
        return true;
    };
    let ty = ty.trim_matches(is_ws).to_ascii_lowercase();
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
        }
    }

    /// The construct as a reader would name it.
    pub fn describe(&self) -> String {
        match self {
            Self::StyleAttribute => "a `style` attribute".to_string(),
            Self::EventHandler(n) => format!("the event handler `{n}`"),
            Self::BaseHref => "a `<base href>`".to_string(),
            Self::Plugin(n) => format!("an `<{n}>` element"),
            Self::SpeculationRules => "inline speculation rules".to_string(),
        }
    }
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
                    && attrs.iter().any(|(a, v)| {
                        a == "type"
                            && v.trim_matches(is_ws)
                                .eq_ignore_ascii_case("speculationrules")
                    })
                {
                    out.push(Blocked {
                        kind: BlockedKind::SpeculationRules,
                        at,
                    });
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
