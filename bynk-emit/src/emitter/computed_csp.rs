//! The computed Content-Security-Policy (typed-HTML track, §12): `security { csp: computed }`.
//!
//! A page's inline scripts and styles are known when the program is built, so the policy lists them
//! by hash instead of allowing inline code wholesale. The text of each `<script>` and `<style>` in
//! the templates and `html"…"` fragments of a service's unit and the commons it `uses`, directly or
//! through another commons, is hashed with SHA-256, as a browser does (the text as parsed, so CRLF
//! already LF). A page's markup can come from no other unit, because `Html` is not data and does not
//! cross a context boundary.

use std::collections::{BTreeSet, HashMap};

use bynk_check::html_template::InlineCode;
use sha2::{Digest, Sha256};

/// `unit` and the commons it `uses`, directly or through another commons: the units whose pages a
/// service of `unit` can serve. Sorted, so the policy is the same on every build.
pub fn reachable_units(unit: &str, unit_uses: &HashMap<String, Vec<String>>) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut work = vec![unit.to_string()];
    while let Some(u) = work.pop() {
        if !seen.insert(u.clone()) {
            continue;
        }
        work.extend(unit_uses.get(&u).into_iter().flatten().cloned());
    }
    seen.into_iter().collect()
}

/// The inline scripts and styles of the pages a context can serve: its own, and those of the commons
/// it `uses`, directly or through another commons.
pub fn closure_inline_code(
    context: &str,
    unit_uses: &HashMap<String, Vec<String>>,
    inline_code: &HashMap<String, InlineCode>,
) -> InlineCode {
    let mut out = InlineCode::default();
    for unit in reachable_units(context, unit_uses) {
        if let Some(c) = inline_code.get(&unit) {
            out.scripts.extend(c.scripts.iter().cloned());
            out.styles.extend(c.styles.iter().cloned());
        }
    }
    out
}

/// `'sha256-<base64>'`, the source expression of one text.
pub fn csp_hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::from("'sha256-");
    out.push_str(&bynk_project::lock::base64_encode(&digest));
    out.push('\'');
    out
}

/// The sorted, de-duplicated hashes of `texts`.
fn hashes<'a>(texts: impl Iterator<Item = &'a String>) -> Vec<String> {
    texts
        .map(|t| csp_hash(t))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The largest computed policy that is sent: 8 KiB, about 150 distinct inline scripts and styles. A
/// header larger than a platform's limit is refused or dropped by it, which would send no policy at
/// all, so a policy over this is a build error (`bynk.http.csp_too_large`).
pub const MAX_POLICY_BYTES: usize = 8 * 1024;

/// The Content-Security-Policy of a page: scripts and styles from the page's own origin or by hash
/// (never inline without one), no plugins, no `<base>`, and `frame_ancestors` as the framing policy.
/// It is the whole policy, so a page that fetches from another origin needs a `csp` written out.
pub fn computed_policy(code: &InlineCode, frame_ancestors: &str) -> String {
    let source = |texts: &[String]| {
        let mut s = String::from("'self'");
        for h in hashes(texts.iter()) {
            s.push(' ');
            s.push_str(&h);
        }
        s
    };
    let mut out = String::from("script-src ");
    out.push_str(&source(&code.scripts));
    out.push_str("; style-src ");
    out.push_str(&source(&code.styles));
    out.push_str("; object-src 'none'; base-uri 'none'; frame-ancestors ");
    out.push_str(frame_ancestors);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_is_the_sha256_of_the_text_in_standard_base64() {
        // `echo -n 'alert(1)' | openssl dgst -sha256 -binary | base64`
        assert_eq!(
            csp_hash("alert(1)"),
            "'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='"
        );
    }

    #[test]
    fn the_closure_follows_uses_through_commons() {
        let uses: HashMap<String, Vec<String>> = [
            ("app.web".to_string(), vec!["app.ui".to_string()]),
            ("app.ui".to_string(), vec!["app.base".to_string()]),
            ("app.other".to_string(), vec!["app.nope".to_string()]),
        ]
        .into();
        assert_eq!(
            reachable_units("app.web", &uses),
            vec!["app.base", "app.ui", "app.web"]
        );
    }

    /// #4873: why a parser's copy of a formatting element needs no accounting of its own. A copy has the
    /// attributes of its source, and this policy allows no inline attribute at all: it sets no
    /// `style-src-attr` or `script-src-attr` (so those fall back to `style-src` and `script-src`), those
    /// hold only `'self'` and hashes, and there is no `'unsafe-inline'` or `'unsafe-hashes'` (the keyword
    /// that lets a hash allow an attribute). So every `style` and `on*` attribute, a copy included, is
    /// blocked, whatever the page's inline code is.
    #[test]
    fn the_policy_allows_no_inline_attribute_whatever_the_inline_code() {
        let none = InlineCode::default();
        let some = InlineCode {
            scripts: vec!["a()".into(), "b()".into()],
            styles: vec!["p{color:red}".into()],
        };
        for code in [&none, &some] {
            for ancestors in ["'none'", "'self'"] {
                let p = computed_policy(code, ancestors);
                for banned in [
                    "style-src-attr",
                    "script-src-attr",
                    "'unsafe-inline'",
                    "'unsafe-hashes'",
                    "'unsafe-eval'",
                ] {
                    assert!(!p.contains(banned), "{banned} in {p}");
                }
                // The only sources of script and style are the page's origin and hashes of its inline code.
                for directive in p
                    .split("; ")
                    .filter(|d| d.starts_with("script-src ") || d.starts_with("style-src "))
                {
                    for source in directive.split(' ').skip(1) {
                        assert!(
                            source == "'self'" || source.starts_with("'sha256-"),
                            "{source} in {p}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_policy_lists_each_text_once_and_sorted() {
        let code = InlineCode {
            scripts: vec!["b()".into(), "a()".into(), "b()".into()],
            styles: vec![],
        };
        let p = computed_policy(&code, "'none'");
        assert!(p.starts_with("script-src 'self' 'sha256-"), "{p}");
        assert_eq!(p.matches("'sha256-").count(), 2, "{p}");
        assert!(
            p.contains(
                "style-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'"
            ),
            "{p}"
        );
    }
}
