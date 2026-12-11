//! #3519 (HTMLRewriter): a CSS selector, checked against the grammar Cloudflare's rewriter
//! (lol-html) accepts, so a selector that the engine would refuse when the stream starts is refused
//! when the program is checked (`bynk.html.selector_invalid`).
//!
//! The accepted grammar is the documented one and no more: a comma-separated list of selectors,
//! each a chain of compound selectors joined by a descendant (whitespace) or child (`>`)
//! combinator. A compound selector is a type (`div`) or `*`, then any of a class (`.a`), an id
//! (`#a`), an attribute test (`[a]`, `[a=v]`, `[a~=v]`, `[a|=v]`, `[a^=v]`, `[a$=v]`, `[a*=v]`,
//! with an optional `i` or `s` flag), `:first-child`, `:first-of-type`, `:nth-child(…)`,
//! `:nth-of-type(…)` and `:not(…)` over one compound selector. The sibling combinators, the
//! pseudo-elements, every other pseudo-class and escapes are refused: a selector the engine does
//! not take is better refused here than rewritten wrongly.

/// Why a selector is refused, and where (a byte offset into the selector).
#[derive(Debug, PartialEq, Eq)]
pub struct SelectorError {
    pub offset: usize,
    pub reason: String,
}

/// `Ok` when `selector` is in the accepted grammar.
pub fn check(selector: &str) -> Result<(), SelectorError> {
    let mut p = Parser {
        s: selector.as_bytes(),
        at: 0,
    };
    p.skip_ws();
    if p.at == p.s.len() {
        return Err(p.err("the selector is empty"));
    }
    loop {
        p.complex()?;
        p.skip_ws();
        match p.peek() {
            None => return Ok(()),
            Some(b',') => {
                p.at += 1;
                p.skip_ws();
                if p.at == p.s.len() {
                    return Err(p.err("a selector is missing after the comma"));
                }
            }
            Some(_) => return Err(p.err("unexpected character")),
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn err(&self, reason: &str) -> SelectorError {
        SelectorError {
            offset: self.at,
            reason: reason.to_string(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.at += 1;
        }
    }

    /// A chain of compound selectors and combinators.
    fn complex(&mut self) -> Result<(), SelectorError> {
        self.compound(true)?;
        loop {
            let before = self.at;
            self.skip_ws();
            let spaced = self.at > before;
            match self.peek() {
                Some(b'>') => {
                    self.at += 1;
                    self.skip_ws();
                    self.compound(true)?;
                }
                Some(b'+' | b'~') => {
                    return Err(self.err(
                        "the sibling combinators `+` and `~` are not supported: use a descendant (a space) or a child (`>`) combinator",
                    ));
                }
                Some(b',') | None => return Ok(()),
                Some(_) if spaced => self.compound(true)?,
                Some(_) => return Err(self.err("unexpected character")),
            }
        }
    }

    /// One compound selector. `top` allows the first piece to be a type or `*`.
    fn compound(&mut self, top: bool) -> Result<(), SelectorError> {
        let start = self.at;
        if top {
            match self.peek() {
                Some(b'*') => self.at += 1,
                Some(b) if is_ident_start(b) => {
                    self.ident()?;
                }
                _ => {}
            }
        }
        loop {
            match self.peek() {
                Some(b'.' | b'#') => {
                    self.at += 1;
                    self.ident()?;
                }
                Some(b'[') => self.attribute()?,
                Some(b':') => self.pseudo()?,
                _ => break,
            }
        }
        if self.at == start {
            return Err(
                self.err("expected a type, `*`, `.class`, `#id`, `[attribute]` or `:pseudo-class`")
            );
        }
        Ok(())
    }

    fn ident(&mut self) -> Result<String, SelectorError> {
        let start = self.at;
        if !self.peek().is_some_and(is_ident_start) {
            return Err(self.err("expected a name"));
        }
        while self.peek().is_some_and(is_ident_char) {
            self.at += 1;
        }
        if self.peek() == Some(b'\\') {
            return Err(self.err("escapes in a selector are not supported"));
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.at]).into_owned())
    }

    fn attribute(&mut self) -> Result<(), SelectorError> {
        self.at += 1; // `[`
        self.skip_ws();
        self.ident()?;
        self.skip_ws();
        match self.peek() {
            Some(b']') => {
                self.at += 1;
                return Ok(());
            }
            Some(b'=') => self.at += 1,
            Some(b'~' | b'|' | b'^' | b'$' | b'*') => {
                self.at += 1;
                if self.peek() != Some(b'=') {
                    return Err(self.err("expected `=` after the attribute operator"));
                }
                self.at += 1;
            }
            _ => return Err(self.err("expected `]` or an attribute operator")),
        }
        self.skip_ws();
        self.value()?;
        let before = self.at;
        self.skip_ws();
        if self.at > before && matches!(self.peek(), Some(b'i' | b'I' | b's' | b'S')) {
            self.at += 1;
            self.skip_ws();
        }
        if self.peek() != Some(b']') {
            return Err(self.err("expected `]` to close the attribute test"));
        }
        self.at += 1;
        Ok(())
    }

    /// An attribute value: a quoted string, or a bare name or number.
    fn value(&mut self) -> Result<(), SelectorError> {
        match self.peek() {
            Some(q @ (b'"' | b'\'')) => {
                self.at += 1;
                while let Some(b) = self.peek() {
                    if b == b'\\' {
                        return Err(self.err("escapes in a selector are not supported"));
                    }
                    self.at += 1;
                    if b == q {
                        return Ok(());
                    }
                }
                Err(self.err("the quoted value is not closed"))
            }
            Some(b) if is_ident_char(b) => {
                while self.peek().is_some_and(is_ident_char) {
                    self.at += 1;
                }
                Ok(())
            }
            _ => Err(self.err("expected an attribute value")),
        }
    }

    fn pseudo(&mut self) -> Result<(), SelectorError> {
        self.at += 1; // `:`
        if self.peek() == Some(b':') {
            return Err(self.err("pseudo-elements are not supported"));
        }
        let name = self.ident()?.to_ascii_lowercase();
        match name.as_str() {
            "first-child" | "first-of-type" => Ok(()),
            "nth-child" | "nth-of-type" => {
                self.expect(b'(')?;
                self.skip_ws();
                self.nth()?;
                self.skip_ws();
                self.expect(b')')
            }
            "not" => {
                self.expect(b'(')?;
                self.skip_ws();
                self.compound(true)?;
                self.skip_ws();
                self.expect(b')')
            }
            other => Err(SelectorError {
                offset: self.at,
                reason: format!(
                    "`:{other}` is not supported: the pseudo-classes are `:first-child`, `:first-of-type`, `:nth-child(…)`, `:nth-of-type(…)` and `:not(…)`"
                ),
            }),
        }
    }

    fn expect(&mut self, b: u8) -> Result<(), SelectorError> {
        if self.peek() == Some(b) {
            self.at += 1;
            Ok(())
        } else {
            Err(self.err(&format!("expected `{}`", b as char)))
        }
    }

    /// `odd`, `even`, an integer, or `an+b` (`2n+1`, `-n+3`, `n`).
    fn nth(&mut self) -> Result<(), SelectorError> {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b' '))
        {
            self.at += 1;
        }
        let text: String = String::from_utf8_lossy(&self.s[start..self.at])
            .split_whitespace()
            .collect();
        if nth_ok(&text.to_ascii_lowercase()) {
            Ok(())
        } else {
            self.at = start;
            Err(self.err("expected `odd`, `even`, a number or `an+b`"))
        }
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'-' || b >= 0x80
}

fn is_ident_char(b: u8) -> bool {
    is_ident_start(b) || b.is_ascii_digit()
}

/// The text of an `:nth-…(…)` argument, spaces removed and lower-cased.
fn nth_ok(t: &str) -> bool {
    if t == "odd" || t == "even" {
        return true;
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let int = |s: &str| digits(s.strip_prefix(['+', '-']).unwrap_or(s));
    match t.split_once('n') {
        None => int(t),
        Some((a, b)) => {
            let a_ok = a.is_empty() || a == "+" || a == "-" || int(a);
            let b_ok = b.is_empty() || (b.starts_with(['+', '-']) && digits(&b[1..]));
            a_ok && b_ok
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_documented_grammar_is_accepted() {
        for ok in [
            "*",
            "div",
            "a[href]",
            "a[href^=\"http://\"]",
            "a[href^='http://']",
            "[data-x=1]",
            "[lang|=en i]",
            "[class~=wide s]",
            "p.intro#top",
            "ul > li",
            "nav a",
            "li:first-child",
            "li:nth-child(2n+1)",
            "li:nth-child(odd)",
            "li:nth-of-type(-n+3)",
            "li:nth-of-type( 2 )",
            "p:first-of-type",
            "a:not([href])",
            "div:not(.a)",
            "h1, h2 , h3",
            "body > div.card a[target=_blank]",
        ] {
            assert_eq!(check(ok), Ok(()), "{ok}");
        }
    }

    #[test]
    fn what_the_engine_does_not_take_is_refused_with_a_reason() {
        let reason = |s: &str| check(s).expect_err(s).reason;
        assert!(reason("").contains("empty"));
        assert!(reason("   ").contains("empty"));
        assert!(reason("a + b").contains("sibling"));
        assert!(reason("a ~ b").contains("sibling"));
        assert!(reason("a:hover").contains(":hover"));
        assert!(reason("li:last-child").contains(":last-child"));
        assert!(reason("a::before").contains("pseudo-elements"));
        assert!(reason("a[href").contains("]"));
        assert!(reason("a[href^]").contains("="));
        assert!(reason("a[href=\"x]").contains("not closed"));
        assert!(reason("li:nth-child(x)").contains("odd"));
        assert!(reason("a,").contains("comma"));
        assert!(reason("a >").contains("expected"));
        assert!(reason("a\\b").contains("escapes") || reason("a\\b").contains("unexpected"));
        assert!(reason("a{").contains("unexpected"));
    }

    #[test]
    fn the_offset_points_at_the_fault() {
        assert_eq!(check("a:hover").unwrap_err().offset, 7);
        assert_eq!(check("a b +c").unwrap_err().offset, 4);
    }
}
