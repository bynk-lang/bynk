//! #4726 (typed HTML, slice 5): what the hole of an `html"…"` fragment accepts, for completion.
//!
//! The spec (§12) says completion inside a hole is "ordinary expression completion, filtered to
//! types the context accepts". The context is found from the **text**, as a placeholder's is in
//! a template ([`crate::templates::placeholder_candidates`]): the buffer a keystroke leaves,
//! `html"<a href=\"\(|)\">"` with an empty hole, does not parse, so the last good round has no
//! record of the hole to read it from. The fragment is cut at its holes, each is replaced by a
//! name, and the tokeniser judges where the one under the cursor sits, exactly as the checker
//! judges it (`checker/fragments.rs`). [`HoleSite::accepts`] is then `templates::treatment`,
//! the one rule the checker itself applies, so an offered item is one the checker accepts.

use crate::html_template::{self, Context, Unit};
use crate::templates::{FieldKind, treatment};
use bynk_syntax::ast::BaseType;

/// A hole of an `html"…"` fragment, as the cursor finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoleSite {
    /// Where the hole sits, or `None` where the markup refuses it or the tokeniser has no
    /// judgement: every item is then offered, so the author still sees what is in scope.
    pub context: Option<Context>,
}

impl HoleSite {
    /// Whether a value of `kind` may fill the hole: the checker's own rule.
    pub fn accepts(&self, kind: &FieldKind) -> bool {
        match &self.context {
            Some(context) => treatment(context, kind).is_ok(),
            None => true,
        }
    }
}

/// One part of an `html"…"` literal as written.
enum Part {
    /// Markup text, its escapes read as the parser reads them.
    Chunk(String),
    /// A hole: the byte offset just after its `\(`.
    Hole(usize),
}

/// The index after the `)` that closes the expression whose `(` was just before `at`, or `None`
/// where the text ends first or the expression cannot be one: a `\"` is the literal's own
/// escaped quote, which a hole's expression never holds, so it ends the search. A string inside
/// the expression is skipped whole.
fn skip_balanced(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let (mut i, mut depth) = (at, 1usize);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if bytes.get(i + 1) == Some(&b'"') => return None,
            b'"' => i = skip_string(text, i + 1)?,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// The index after the `"` that closes the string whose opening quote was just before `at`.
fn skip_string(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = at;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some(i + 1),
            b'\\' if bytes.get(i + 1) == Some(&b'(') => i = skip_balanced(text, i + 2)?,
            b'\\' => i += 2,
            _ => i += 1,
        }
    }
    None
}

/// The cursor's own hole, as typed: the offset its expression starts at, and where the literal
/// goes on after the word being typed there (past a `)` that closes it).
struct Cursor {
    hole: usize,
    resume: usize,
}

/// Whether what follows the word being typed shows the hole is not closed yet: the next
/// character is the literal's own closing or markup, not part of an expression.
fn unclosed(text: &str, resume: usize) -> bool {
    match text[resume..].chars().next() {
        None => true,
        Some(c) => matches!(c, '"' | '\'' | '<' | '>' | '\\' | '\n'),
    }
}

/// The parts of the literal whose body starts at `body`, read to its closing quote (`"""` when
/// `triple`) or, in a buffer being typed, to the end of the text. The cursor's hole, which has
/// no `)` yet in the usual mid-typing buffer, ends where the word being typed does.
fn parts_of(text: &str, body: usize, triple: bool, cursor: &Cursor) -> Vec<Part> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut chunk = String::new();
    let mut i = body;
    while i < bytes.len() {
        if triple && text[i..].starts_with("\"\"\"") {
            break;
        }
        match bytes[i] {
            b'"' if !triple => break,
            b'\\' if bytes.get(i + 1) == Some(&b'(') => {
                if !chunk.is_empty() {
                    parts.push(Part::Chunk(std::mem::take(&mut chunk)));
                }
                parts.push(Part::Hole(i + 2));
                let closed = if i + 2 == cursor.hole && unclosed(text, cursor.resume) {
                    None
                } else {
                    skip_balanced(text, i + 2)
                };
                match closed {
                    Some(next) => i = next,
                    None if i + 2 == cursor.hole => i = cursor.resume,
                    None => return parts,
                }
            }
            b'\\' => {
                // The escaped character may be more than one byte: step past all of it.
                let next = text[i + 1..].chars().next();
                match next {
                    Some('n') => chunk.push('\n'),
                    Some('t') => chunk.push('\t'),
                    Some('r') => chunk.push('\r'),
                    Some(c @ ('\\' | '"')) => chunk.push(c),
                    Some(_) | None => {}
                }
                i += 1 + next.map_or(0, char::len_utf8);
            }
            _ => {
                let c = text[i..].chars().next().unwrap_or(' ');
                chunk.push(c);
                i += c.len_utf8();
            }
        }
    }
    if !chunk.is_empty() {
        parts.push(Part::Chunk(chunk));
    }
    parts
}

/// The tokeniser's units for `parts`, built as the checker builds them (`units_of` in
/// `checker/fragments.rs`): each chunk normalised as a browser would before it tokenises, and a
/// unit for each hole. The index of the hole at `hole_at` comes back with them.
fn units_of(parts: &[Part], hole_at: usize) -> (Vec<Unit>, Option<usize>) {
    let mut units = Vec::new();
    let mut at = 0usize;
    let (mut holes, mut found) = (0usize, None);
    for part in parts {
        match part {
            Part::Chunk(chunk) => {
                for c in html_template::normalise(chunk).chars() {
                    units.push(Unit::Char(c, at));
                    at += c.len_utf8();
                }
            }
            Part::Hole(start) => {
                if *start == hole_at {
                    found = Some(holes);
                }
                units.push(Unit::Hole(holes, at));
                holes += 1;
            }
        }
    }
    (units, found)
}

/// The hole of an `html"…"` fragment the cursor is at the start of, when `offset` is just after
/// `\(` and the start of an expression (a name being typed after it counts); `None` anywhere
/// else, including after `\\(`, which is text.
pub fn hole_site_at(text: &str, offset: usize) -> Option<HoleSite> {
    let before = text.get(..offset)?;
    let is_name = |c: &char| c.is_alphanumeric() || *c == '_';
    let typed: usize = before
        .chars()
        .rev()
        .take_while(is_name)
        .map(char::len_utf8)
        .sum();
    let head = &before[..offset - typed];
    let opener = head.strip_suffix("\\(")?;
    if opener.ends_with('\\') {
        return None;
    }
    let after: usize = text[offset..]
        .chars()
        .take_while(is_name)
        .map(char::len_utf8)
        .sum();
    let mut resume = offset + after;
    if text[resume..].starts_with(')') {
        resume += 1;
    }
    let cursor = Cursor {
        hole: head.len(),
        resume,
    };
    // The nearest `html"` before the hole whose literal reaches it: a farther one may be a string
    // that merely mentions it.
    let starts: Vec<usize> = opener.match_indices("html\"").map(|(i, _)| i).collect();
    let (parts, n) = starts.into_iter().rev().find_map(|start| {
        let word_start = !opener[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
        if !word_start {
            return None;
        }
        let triple = text[start..].starts_with("html\"\"\"");
        let parts = parts_of(text, start + if triple { 7 } else { 5 }, triple, &cursor);
        let (_, found) = units_of(&parts, cursor.hole);
        found.map(|n| (parts, n))
    })?;
    let (units, _) = units_of(&parts, cursor.hole);
    let analysis = html_template::tokeniser::analyse_fragment(&units);
    let context = analysis
        .judgement(n)
        .and_then(|j| j.as_ref())
        .and_then(|j| j.as_ref().ok())
        .cloned();
    Some(HoleSite { context })
}

/// How a local's type, as the editor shows it, meets a hole's context: the scalars, `Html`,
/// `Href`, `Asset` and the secret types by name, a refined or opaque type by `refined` (the
/// builtin base a type of that name is declared over), and any other as data. The editor cannot
/// tell whether a type has a JSON codec, so a type the checker would call `Other` (a function, a
/// capability) is read as data, and a JSON data block offers it though the checker would refuse it. A qualifier
/// (`pkg.Name`) is dropped.
pub fn kind_of_type_name(ty: &str, refined: impl Fn(&str) -> Option<BaseType>) -> FieldKind {
    let name = ty.rsplit('.').next().unwrap_or(ty);
    let base = match name {
        "String" => Some(BaseType::String),
        "Int" => Some(BaseType::Int),
        "Float" => Some(BaseType::Float),
        "Bool" => Some(BaseType::Bool),
        "Decimal" => Some(BaseType::Decimal),
        "Duration" => Some(BaseType::Duration),
        "Instant" => Some(BaseType::Instant),
        _ => None,
    };
    match (name, base) {
        (_, Some(b)) => FieldKind::Scalar(b),
        ("Html", _) => FieldKind::Html,
        ("Href", _) => FieldKind::Href,
        ("Asset", _) => FieldKind::Asset,
        ("Secret" | "Authorization" | "ApiKeyValue", _) => FieldKind::Secret,
        _ => match refined(name) {
            Some(b) if crate::templates::is_scalar(b) => FieldKind::Scalar(b),
            _ => FieldKind::Data(ty.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context_at(text: &str, needle: &str) -> Option<Context> {
        let at = text.find(needle).unwrap() + needle.find("\\(").unwrap() + 2;
        hole_site_at(text, at).and_then(|s| s.context)
    }

    #[test]
    fn a_string_inside_an_earlier_hole_does_not_end_it() {
        // The `)` and `"` inside the first hole's string must not end the hole or the literal.
        let text = "html\"<b>\\(f(\"a)\\\"b\"))</b><i title=\\\"\\(x)\\\">\"";
        assert!(matches!(
            context_at(text, "title=\\\"\\(x)"),
            Some(Context::Attr { .. })
        ));
    }

    #[test]
    fn a_word_that_only_ends_in_html_is_not_a_fragment() {
        let text = "xhtml\"<p>\\(a)</p>\"";
        assert!(hole_site_at(text, text.find("\\(").unwrap() + 2).is_none());
    }

    #[test]
    fn type_names_read_as_their_kind() {
        let refined = |n: &str| (n == "Title").then_some(BaseType::String);
        assert_eq!(
            kind_of_type_name("Int", refined),
            FieldKind::Scalar(BaseType::Int)
        );
        assert_eq!(
            kind_of_type_name("bynk.html.Html", refined),
            FieldKind::Html
        );
        assert_eq!(kind_of_type_name("Href", refined), FieldKind::Href);
        assert_eq!(
            kind_of_type_name("shop.Title", refined),
            FieldKind::Scalar(BaseType::String)
        );
        assert_eq!(
            kind_of_type_name("List[String]", refined),
            FieldKind::Data("List[String]".into())
        );
    }
}
