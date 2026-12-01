//! URL and code-loading attributes (typed-HTML §5.2 C5–C7 and C12, §5.4; the
//! href-type ADR, Decision C).
//!
//! A placeholder in a URL attribute is judged by the attribute's literal value
//! around it, read as the browser reads it: character references decoded and
//! ASCII tab and newline removed, then leading C0 controls and spaces stripped.
//! A value that starts with the placeholder takes an `Href` (C5), and only a
//! literal query or fragment may follow it. A placeholder after a safe literal
//! prefix takes a percent-encoded scalar (C6). A code-loading attribute takes
//! an asset as its whole value (C7), `srcset` takes nothing (C12), and `<base>`
//! takes no placeholder at all.

use super::tokeniser::{At, Context, Kind, Refusal, is_srcset_attribute, is_url_attribute};

/// The parts of a start tag a URL judgement reads.
pub(super) struct TagView<'a> {
    pub element: &'a str,
    /// Each attribute's name and literal value (its holes removed).
    pub attrs: &'a [(String, String)],
    /// Each hole in the tag: its attribute's index, its byte offset in that
    /// attribute's literal value, and the hole's index.
    pub holes: &'a [(usize, usize, usize)],
}

/// The `rel` values that make `<link href>` a navigation rather than a load (§5.2).
const NAVIGATIONAL: &[&str] = &[
    "canonical",
    "alternate",
    "icon",
    "prev",
    "next",
    "author",
    "license",
];

/// The named character references that decode to an ASCII character, which is
/// all a prefix judgement needs: any other reference decodes to a character
/// that is not a URL delimiter. A name without its `;` decodes only for the
/// legacy names, none of which is a delimiter, so such a name is left as text.
const ASCII_REFERENCES: &[(&str, char)] = &[
    ("Tab", '\t'),
    ("NewLine", '\n'),
    ("excl", '!'),
    ("quot", '"'),
    ("QUOT", '"'),
    ("num", '#'),
    ("dollar", '$'),
    ("percnt", '%'),
    ("amp", '&'),
    ("AMP", '&'),
    ("apos", '\''),
    ("lpar", '('),
    ("rpar", ')'),
    ("ast", '*'),
    ("midast", '*'),
    ("plus", '+'),
    ("comma", ','),
    ("period", '.'),
    ("sol", '/'),
    ("colon", ':'),
    ("semi", ';'),
    ("lt", '<'),
    ("LT", '<'),
    ("equals", '='),
    ("gt", '>'),
    ("GT", '>'),
    ("quest", '?'),
    ("commat", '@'),
    ("lsqb", '['),
    ("lbrack", '['),
    ("bsol", '\\'),
    ("rsqb", ']'),
    ("rbrack", ']'),
    ("Hat", '^'),
    ("lowbar", '_'),
    ("UnderBar", '_'),
    ("grave", '`'),
    ("DiacriticalGrave", '`'),
    ("lcub", '{'),
    ("lbrace", '{'),
    ("verbar", '|'),
    ("vert", '|'),
    ("VerticalLine", '|'),
    ("rcub", '}'),
    ("rbrace", '}'),
];

/// `src` as the URL parser sees it: character references decoded, and ASCII
/// tab and newline removed.
pub(super) fn url_text(src: &str) -> String {
    let mut out = attr_text(src);
    out.retain(|c| !matches!(c, '\t' | '\n' | '\r'));
    out
}

/// An attribute value as a browser reads it into the DOM: character references decoded (an
/// ASCII one to its character, any other to U+FFFD, which no caller here needs told apart) and
/// nothing removed, so a token list such as `rel` splits where a browser splits it.
pub(super) fn attr_text(src: &str) -> String {
    let mut out = String::new();
    let mut rest = src;
    while let Some(c) = rest.chars().next() {
        if c == '&'
            && let Some((decoded, used)) = reference(&rest[1..])
        {
            out.push(decoded);
            rest = &rest[1 + used..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Whether `value`, a literal URL attribute, names something other than the page's own origin, and the
/// URL as a browser reads it when it does (§12, the `--unsafe-html` listing).
///
/// The page's origin is not known where a template is compiled, so what is asked is whether the URL
/// can only be the origin's own: a relative reference (a path, `./x`, `?q`, `#f`, or nothing) is, and
/// is not listed. Anything else is listed: a scheme (`https:`, `data:`, `blob:`, `javascript:`, and any
/// other, with or without `//`, since `https:x` is a path on an `https` page and a host on any other),
/// or two leading slashes, either of which may be a backslash (`//host`, `\\host`, `/\host`, which the
/// URL parser reads as `//host` for the `http` and `https` pages a browser serves). It is read as the
/// URL parser reads it: references decoded, tab and newline removed, and leading and trailing C0
/// controls and spaces stripped.
pub(super) fn leaves_origin(value: &str) -> Option<String> {
    let text = url_text(value);
    let text = strip_trailing(strip_leading(&text));
    let mut chars = text.chars();
    let slash = |c: char| matches!(c, '/' | '\\');
    let first = chars.next()?;
    if slash(first) {
        return chars.next().is_some_and(slash).then(|| text.to_string());
    }
    // A scheme starts with a letter and goes on with letters, digits, `+`, `-` and `.` up to a `:`.
    if first.is_ascii_alphabetic() {
        for c in chars {
            if c == ':' {
                return Some(text.to_string());
            }
            if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
                return None;
            }
        }
    }
    None
}

/// Whether `url`, as [`leaves_origin`] reads it, is a `javascript:` URL.
pub(super) fn is_javascript_url(url: &str) -> bool {
    url.split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("javascript"))
}

/// The character a reference after `&` decodes to, and how many bytes of
/// `after` it used, when it is one.
fn reference(after: &str) -> Option<(char, usize)> {
    if let Some(num) = after.strip_prefix('#') {
        let (hex, digits) = match num.strip_prefix(['x', 'X']) {
            Some(h) => (true, h),
            None => (false, num),
        };
        let len = digits
            .bytes()
            .take_while(|b| {
                if hex {
                    b.is_ascii_hexdigit()
                } else {
                    b.is_ascii_digit()
                }
            })
            .count();
        if len == 0 {
            return None;
        }
        let value = u32::from_str_radix(&digits[..len], if hex { 16 } else { 10 }).ok();
        let decoded = value
            .filter(|&v| v != 0)
            .and_then(char::from_u32)
            .unwrap_or('\u{FFFD}');
        let mut used = 1 + usize::from(hex) + len;
        if digits[len..].starts_with(';') {
            used += 1;
        }
        return Some((decoded, used));
    }
    let len = after.bytes().take_while(u8::is_ascii_alphanumeric).count();
    if len == 0 || !after[len..].starts_with(';') {
        return None;
    }
    let name = &after[..len];
    let decoded = ASCII_REFERENCES
        .iter()
        .find(|(n, _)| *n == name)
        .map_or('\u{FFFD}', |(_, c)| *c);
    Some((decoded, len + 1))
}

/// Whether `prefix`, read as the browser reads it, keeps a percent-encoded
/// value after it from choosing the host or the scheme (§5.4): a path from
/// `/` (not `//` or `/\`), `./`, `?` or `#`, or `http(s)://`, a host, and then
/// `/`, `?` or `#`.
pub(super) fn safe_prefix(prefix: &str) -> bool {
    if let Some(rest) = prefix.strip_prefix('/') {
        return !rest.starts_with(['/', '\\']);
    }
    if prefix.starts_with("./") || prefix.starts_with(['?', '#']) {
        return true;
    }
    let lower = prefix.to_ascii_lowercase();
    ["http://", "https://"].iter().any(|scheme| {
        lower.strip_prefix(scheme).is_some_and(|rest| {
            rest.find(['/', '?', '#', '\\'])
                .is_some_and(|i| i > 0 && !rest[i..].starts_with('\\'))
        })
    })
}

fn strip_leading(s: &str) -> &str {
    s.trim_start_matches(|c: char| c <= ' ')
}

fn strip_trailing(s: &str) -> &str {
    s.trim_end_matches(|c: char| c <= ' ')
}

impl TagView<'_> {
    fn attr(&self, name: &str) -> Option<(usize, &str)> {
        self.attrs
            .iter()
            .position(|(a, _)| a == name)
            .map(|i| (i, self.attrs[i].1.as_str()))
    }

    fn has_hole(&self, index: usize) -> bool {
        self.holes.iter().any(|(a, _, _)| *a == index)
    }

    /// The literal tokens of attribute `name`, lower-cased, or `None` when it is
    /// absent or holds a placeholder.
    fn tokens(&self, name: &str) -> Option<Vec<String>> {
        let (index, value) = self.attr(name)?;
        if self.has_hole(index) {
            return None;
        }
        Some(
            url_text(value)
                .split_ascii_whitespace()
                .map(str::to_ascii_lowercase)
                .collect(),
        )
    }

    /// `<link href>` navigates rather than loads when every `rel` token is
    /// navigational (so `rel="alternate stylesheet"` loads).
    fn rel_navigational(&self) -> bool {
        self.tokens("rel")
            .is_some_and(|t| !t.is_empty() && t.iter().all(|x| NAVIGATIONAL.contains(&x.as_str())))
    }

    /// `<iframe src>` is a navigation when its literal `sandbox` does not grant
    /// both `allow-scripts` and `allow-same-origin`, which together give no
    /// isolation at all.
    fn sandbox_isolates(&self) -> bool {
        self.tokens("sandbox").is_some_and(|t| {
            !(t.iter().any(|x| x == "allow-scripts") && t.iter().any(|x| x == "allow-same-origin"))
        })
    }

    fn code_loading(&self, attr: &str) -> bool {
        match (self.element, attr) {
            ("script", "src") | ("object", "data") | ("embed", "src") => true,
            ("link", "href") => !self.rel_navigational(),
            ("iframe", "src") => !self.sandbox_isolates(),
            _ => false,
        }
    }
}

/// The context of hole `hole` in attribute `index` of `tag`, when the attribute
/// is a URL, code-loading or `srcset` attribute or the element is `<base>`;
/// `None` for an ordinary attribute.
pub(super) fn classify(
    tag: &TagView<'_>,
    index: usize,
    hole: usize,
) -> Option<Result<Context, Refusal>> {
    let (attr, value) = &tag.attrs[index];
    let element = tag.element;
    let at = At::Hole(hole);
    if element == "base" {
        return Some(Err(Refusal::new(
            Kind::Position,
            at,
            format!("a placeholder cannot be in `<base {attr}>`"),
        )
        .note("`<base>` re-roots every relative URL on the page, so it takes no placeholder; write it literally")));
    }
    if is_srcset_attribute(attr) {
        return Some(Err(Refusal::new(
            Kind::Srcset,
            at,
            format!("a placeholder cannot be in `{attr}`"),
        )
        .note(format!("`{attr}` is a list of URLs and sizes, where a comma in a value changes how it is read; use `src` with an `Href`, or write `{attr}` literally"))));
    }
    let mut here: Vec<(usize, usize)> = tag
        .holes
        .iter()
        .filter(|(a, _, _)| *a == index)
        .map(|(_, at, h)| (*at, *h))
        .collect();
    here.sort_unstable();
    if tag.code_loading(attr) {
        let whole = here.len() == 1 && url_text(value).trim_matches(|c: char| c <= ' ').is_empty();
        return Some(if whole {
            Ok(Context::CodeLoading {
                element: element.to_string(),
                attr: attr.to_string(),
            })
        } else {
            Err(Refusal::new(
                Kind::CodeLoadingNotAsset,
                at,
                format!("`<{element} {attr}>` takes an asset as its whole value"),
            )
            .note(format!("`{attr}` decides what code the page runs, so only an asset the service ships fills it, as `{attr}=\"\\(app)\"`; text around a placeholder could still pick any script on the origin")))
        });
    }
    if !is_url_attribute(attr) {
        return None;
    }
    let (first_at, first) = here[0];
    let prefix = url_text(&value[..first_at]);
    let prefix = strip_leading(&prefix);
    if !prefix.is_empty() {
        // Every placeholder is judged on the literal text before it with the
        // placeholders before it empty, the worst case: a value may be empty,
        // so `/\(a)/\(b)` with `a` empty is `//b`, which makes `b` the host.
        let own_at = here
            .iter()
            .find(|(_, h)| *h == hole)
            .map_or(first_at, |(a, _)| *a);
        let own = url_text(&value[..own_at]);
        let own = strip_leading(&own);
        if own_at != first_at && !safe_prefix(own) {
            return Some(Err(Refusal::new(
                Kind::UrlPrefix,
                at,
                format!("`{own}` is not a safe prefix for a placeholder in `{attr}` when the placeholders before it are empty"),
            )
            .note("a placeholder's value may be empty, so the text before each placeholder is judged with the ones before it removed; there it must still be a path from `/` (not `//` or `/\\`), `./`, `?` or `#`, or `http://` or `https://`, a host and then `/`, `?` or `#`, so no value can choose the host")));
        }
        return Some(if safe_prefix(prefix) {
            Ok(Context::Url {
                element: element.to_string(),
                attr: attr.to_string(),
                whole: false,
            })
        } else {
            Err(Refusal::new(
                Kind::UrlPrefix,
                at,
                format!("`{prefix}` is not a safe prefix for a placeholder in `{attr}`"),
            )
            .note("after a prefix, a placeholder takes a scalar, percent-encoded; the prefix must be a path from `/` (not `//` or `/\\`), `./`, `?` or `#`, or `http://` or `https://`, a host and then `/`, `?` or `#`, so the value can choose neither the host nor the scheme; for a whole URL, pass an `Href` as the whole value"))
        });
    }
    if here.len() > 1 || hole != first {
        return Some(Err(Refusal::new(
            Kind::UrlPrefix,
            at,
            format!("a `{attr}` that starts with an `Href` cannot hold another placeholder"),
        )
        .note("an `Href` can be `/` or a bare word, so a value after it could continue its path into `//host` or a scheme; build the whole URL as one `Href`")));
    }
    let suffix = url_text(&value[first_at..]);
    let suffix = strip_trailing(&suffix);
    if !suffix.is_empty() && !suffix.starts_with(['?', '#']) {
        return Some(Err(Refusal::new(
            Kind::UrlPrefix,
            at,
            format!("text after an `Href` in `{attr}` must start with `?` or `#`"),
        )
        .note("an `Href` can be `/` or a bare word, so text that continued its path could make `//host` or a scheme; only a literal query or fragment may follow it")));
    }
    Some(Ok(Context::Url {
        element: element.to_string(),
        attr: attr.to_string(),
        whole: true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_is_read_as_the_browser_reads_it() {
        assert_eq!(url_text("/&#47;x"), "//x");
        assert_eq!(url_text("/&#x2F;"), "//");
        assert_eq!(url_text("/&sol;"), "//");
        assert_eq!(url_text("/&bsol;"), "/\\");
        assert_eq!(url_text("/\t/\n"), "//");
        assert_eq!(url_text("/&NewLine;/"), "//");
        assert_eq!(url_text("/search?q=a&amp;page="), "/search?q=a&page=");
        // A reference with no `;` is left alone unless it is numeric.
        assert_eq!(url_text("/a?x=1&y="), "/a?x=1&y=");
        assert_eq!(url_text("/&#47"), "//");
        // An unknown name decodes to a character that is no delimiter.
        assert_eq!(url_text("/&frac12;"), "/\u{FFFD}");
    }

    #[test]
    fn safe_prefixes_keep_the_host_and_scheme() {
        for ok in [
            "/",
            "/orders/",
            "./",
            "?q=",
            "#",
            "https://example.com/",
            "HTTP://example.com?",
            "https://example.com#",
        ] {
            assert!(safe_prefix(ok), "{ok}");
        }
        for bad in [
            "//",
            "/\\",
            "https://",
            "https://example.com",
            "https:///",
            "https://a\\",
            "ftp://x/",
            "javascript:",
            "../",
            "x",
            "mailto:",
        ] {
            assert!(!safe_prefix(bad), "{bad}");
        }
    }
}
