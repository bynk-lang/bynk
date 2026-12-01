//! #3927 (typed HTML, slice 5): the hover notes of the two typed-HTML forms the binding index
//! cannot speak for.
//!
//! A placeholder in a template file is a reference to its field, so the index already hovers it
//! as the field; [`with_placeholder_note`] adds where the placeholder sits and what fills it
//! there. `Html.unsafe(markup, reason)` is a call the checker special-cases, so it is read off
//! the tokens: [`unsafe_hover_at`] answers with the reason it was given, the thing a reviewer
//! reads (`bynk check --unsafe-html` lists the same).

use std::path::Path;

use bynk_check::index::{ProjectIndex, TemplateScope};
use bynk_syntax::lexer::{Token, TokenKind, tokenize};

use crate::completion::{Completion, CompletionKind};

/// `content` with the note on the hole of an `html"…"` fragment at `offset` of `rel`, from the
/// round's index: where the hole sits and what fills it there. Hover on the hole's expression is
/// the expression's own, so the note follows it; with none, the note is the hover.
pub fn with_hole_note(
    content: Option<String>,
    index: &ProjectIndex,
    rel: &Path,
    offset: usize,
) -> Option<String> {
    // The innermost hole: a fragment inside a hole's expression has holes of its own, whose spans
    // lie inside the outer hole's, and the smallest span is the one the cursor is in.
    let Some((_, _, note)) = index
        .hole_notes
        .iter()
        .filter(|(p, span, _)| p == rel && span.range().contains(&offset))
        .min_by_key(|(_, span, _)| span.range().len())
    else {
        return content;
    };
    Some(match content {
        Some(c) => format!("{c}\n\n---\n\n{note}"),
        None => note.clone(),
    })
}

/// The completions just after `\(` in a template file (§12): the fields the placeholder's context
/// accepts, or, in a code-loading attribute, the assets in scope. `None` anywhere else.
pub fn placeholder_completions(
    text: &str,
    offset: usize,
    scope: &TemplateScope,
) -> Option<Vec<Completion>> {
    let candidates = bynk_check::templates::placeholder_candidates(text, offset, scope)?;
    Some(
        candidates
            .into_iter()
            .map(|c| {
                let kind = if c.asset {
                    CompletionKind::Constant
                } else {
                    CompletionKind::Field
                };
                Completion::item(c.name, kind, Some(c.detail))
            })
            .collect(),
    )
}

/// #4726: the in-scope locals a hole of an `html"…"` fragment accepts. `site` is the hole the
/// cursor is at ([`bynk_check::fragment_holes::hole_site_at`]); each local's type, as the editor
/// shows it, is judged by the checker's own rule for what fills the hole's context, with a refined
/// type read through `index` to the scalar it is declared over. A type that is data, which may be
/// reached through a member, is offered in every context.
pub fn locals_for_hole<'a>(
    site: &bynk_check::fragment_holes::HoleSite,
    in_scope: impl IntoIterator<Item = &'a bynk_check::locals::LocalBinding>,
    index: &ProjectIndex,
) -> Vec<&'a bynk_check::locals::LocalBinding> {
    let refined = |name: &str| {
        index
            .refinements
            .iter()
            .find(|e| e.ty.name == name)
            .map(|e| e.base)
    };
    in_scope
        .into_iter()
        .filter(|b| {
            let kind = bynk_check::fragment_holes::kind_of_type_name(&b.ty, refined);
            // A record, a list or any other data may be reached through a member (`\(item.name)`),
            // so it is offered wherever it is written; a scalar, `Html` or `Href` is itself the
            // value, and the checker's rule judges it.
            matches!(kind, bynk_check::templates::FieldKind::Data(_)) || site.accepts(&kind)
        })
        .collect()
}

/// `content`, the hover the index gave for a placeholder, with where the placeholder sits and
/// what fills it there. Only on a placeholder the index knows (`is_template`: there is a symbol at the
/// offset; `\(x)` in an `.html` file no `template` names is text), and only on a placeholder; any other hover is
/// returned unchanged. When the index had nothing, the note is the hover.
pub fn with_placeholder_note(
    content: Option<String>,
    path: Option<&Path>,
    doc: Option<(&str, usize)>,
    is_template: bool,
) -> Option<String> {
    let (Some(path), Some((text, offset))) = (path, doc) else {
        return content;
    };
    if !is_template || path.extension().and_then(|e| e.to_str()) != Some("html") {
        return content;
    }
    let Some(note) = bynk_check::templates::describe_placeholder_at(text, offset) else {
        return content;
    };
    Some(match content {
        Some(c) => format!("{c}\n\n---\n\n{note}"),
        None => note,
    })
}

/// The hover on `unsafe` in `Html.unsafe(markup, reason)` at `offset`: what the call is, and the
/// reason it gives. `None` anywhere else.
pub fn unsafe_hover_at(source: &str, offset: usize) -> Option<String> {
    let tokens = tokenize(source).ok()?;
    let text = |t: &Token| source.get(t.span.start..t.span.end).unwrap_or("");
    let at = tokens.iter().position(|t| {
        t.kind == TokenKind::Ident
            && text(t) == "unsafe"
            && (t.span.start..=t.span.end).contains(&offset)
    })?;
    let (receiver, dot, open) = (
        tokens.get(at.checked_sub(2)?)?,
        tokens.get(at.checked_sub(1)?)?,
        tokens.get(at + 1)?,
    );
    if text(receiver) != "Html" || dot.kind != TokenKind::Dot || open.kind != TokenKind::LParen {
        return None;
    }
    // The reason is the string literal that is the last argument: read to the matching `)`.
    let mut depth = 0usize;
    let mut last_arg: Vec<&Token> = Vec::new();
    for t in &tokens[at + 1..] {
        match t.kind {
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            TokenKind::Comma if depth == 1 => last_arg.clear(),
            _ if depth >= 1 => last_arg.push(t),
            _ => {}
        }
    }
    let reason = match last_arg.as_slice() {
        [t] if t.kind == TokenKind::StrLit => {
            let lit = text(t);
            lit.strip_prefix('"')
                .and_then(|l| l.strip_suffix('"'))
                .map(|r| format!("Reason given: `{}`", r.replace('`', "'")))
        }
        _ => None,
    }
    .unwrap_or_else(|| "No reason is written here as a string literal.".to_string());
    Some(format!(
        "```bynk\nHtml.unsafe(markup: String, reason: String) -> Html\n```\n\nThe one door that makes `Html` from a `String` without escaping it. The markup is trusted as written, so it is reviewed: `bynk check --unsafe-html` lists every call with its reason.\n\n{reason}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_is_shown_on_unsafe() {
        let src =
            "fn f(m: String) -> Html {\n  Html.unsafe(m, \"rendered by our own markdown\")\n}\n";
        let at = src.find("unsafe").unwrap() + 2;
        let h = unsafe_hover_at(src, at).expect("a hover");
        assert!(
            h.contains("Reason given: `rendered by our own markdown`"),
            "{h}"
        );
    }

    #[test]
    fn a_reason_that_is_not_a_literal_is_said_so() {
        let src = "fn f(m: String, r: String) -> Html { Html.unsafe(m, r) }\n";
        let at = src.find("unsafe").unwrap();
        assert!(unsafe_hover_at(src, at).unwrap().contains("No reason"));
    }

    #[test]
    fn other_unsafe_is_not_html_unsafe() {
        let src = "fn f() -> Int { Foo.unsafe(1, \"x\") }\n";
        assert!(unsafe_hover_at(src, src.find("unsafe").unwrap()).is_none());
    }

    #[test]
    fn a_note_only_for_html_files() {
        let note = with_placeholder_note(
            Some("field".into()),
            Some(Path::new("embeds/p.html")),
            Some(("<h1>\\(title)</h1>", 6)),
            true,
        )
        .unwrap();
        assert!(note.starts_with("field\n\n---\n\nElement text"), "{note}");
        let unchanged = with_placeholder_note(
            Some("field".into()),
            Some(Path::new("src/p.bynk")),
            Some(("<h1>\\(title)</h1>", 6)),
            true,
        );
        assert_eq!(unchanged.as_deref(), Some("field"));
        // An `.html` file no `template` names: `\(x)` there is text.
        let plain = with_placeholder_note(
            Some("field".into()),
            Some(Path::new("static/p.html")),
            Some(("<h1>\\(title)</h1>", 6)),
            false,
        );
        assert_eq!(plain.as_deref(), Some("field"));
    }
}
