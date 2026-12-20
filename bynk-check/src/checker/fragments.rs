//! Typed HTML (#3927, slice 3): the `html"…"` literal and `Html.unsafe`.
//!
//! A fragment is checked exactly as a template is: its markup is tokenised as a browser does
//! ([`crate::html_template`]), each `\(hole)` is given the context it lands in, and the hole's
//! type must be one the context accepts. The one difference is the fragment rule (§5.3): a
//! fragment starts in element text and must end there, so an `Html` value can never leave the
//! page it is placed in inside a tag, an attribute, a comment or raw text.
//!
//! `Html.unsafe(markup, reason)` is the one door that makes `Html` from a `String` without an
//! escape. It is checked here, so that its reason is a literal that is in review, and it is
//! recorded as a [`Callee::HtmlUnsafe`] so that `bynk check --unsafe-html` can list it.

use super::*;
use crate::html_template::{self, At, Unit};
use crate::templates::{self, FieldKind, UnsafeSite};
use std::collections::BTreeMap;

/// The synthetic path an `html"…"` literal is checked under (§14).
pub const LITERAL_ITEM: &str = "bynk.html.typed.literal";

/// The diagnostic code of a reason that is not a non-empty string literal.
pub const UNSAFE_REASON_NOT_LITERAL: &str = "bynk.html.unsafe_reason_not_literal";
/// The diagnostic code of a markup literal passed to `Html.unsafe`.
pub const UNSAFE_LITERAL: &str = "bynk.html.unsafe_literal";

/// The units of a fragment's parts: each chunk's characters, normalised as a browser would
/// before it tokenises (§10), at their offsets in the normalised text, and a hole for each
/// hole. The hole expressions come back alongside, in hole order.
fn units_of(parts: &[InterpPart]) -> (Vec<Unit>, Vec<&Expr>, String) {
    let mut units = Vec::new();
    let mut holes = Vec::new();
    let mut text = String::new();
    for part in parts {
        match part {
            InterpPart::Chunk(chunk) => {
                for c in html_template::normalise(chunk).chars() {
                    units.push(Unit::Char(c, text.len()));
                    text.push(c);
                }
            }
            InterpPart::Hole(hole) => {
                units.push(Unit::Hole(holes.len(), text.len()));
                holes.push(hole.as_ref());
            }
        }
    }
    (units, holes, text)
}

/// A few characters of the fragment's text around byte `at`, for a note: a diagnostic about a
/// fragment's markup points at the literal, and this says where in it.
fn near(text: &str, at: usize) -> String {
    let mut from = at.saturating_sub(24).min(text.len());
    while !text.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = (at + 24).min(text.len());
    while !text.is_char_boundary(to) {
        to += 1;
    }
    text[from..to].replace('\n', " ")
}

/// A type with a JSON codec is data a JSON data block can take (C9); any other is refused wherever it is.
fn data_or_other(ty: TyId, ctx: &Ctx) -> FieldKind {
    let shown = ty.display(ctx.tys);
    let vars = std::collections::HashSet::new();
    if super::codable::json_codable(ty, &ctx.input.types, ctx.tys, &vars) {
        FieldKind::Data(shown)
    } else {
        FieldKind::Other(shown)
    }
}

/// How the type of a hole's expression meets a context.
fn hole_kind(ty: TyId, ctx: &Ctx) -> FieldKind {
    let types = &ctx.input.types;
    match &*ctx.tys.get(ty) {
        Ty::Base(b) if templates::is_scalar(*b) => FieldKind::Scalar(*b),
        Ty::Asset => FieldKind::Asset,
        Ty::Named { name, kind, .. } => match types.get(name) {
            Some(d) if templates::is_html_decl(d) => FieldKind::Html,
            Some(d) if templates::is_href_decl(d) => FieldKind::Href,
            Some(d) if crate::context_checks::secret_kind(d).is_some() => FieldKind::Secret,
            None if matches!(name.as_str(), "Secret" | "Authorization" | "ApiKeyValue") => {
                FieldKind::Secret
            }
            _ => match kind {
                NamedKind::Refined(b) if templates::is_scalar(*b) => FieldKind::Scalar(*b),
                _ => data_or_other(ty, ctx),
            },
        },
        _ => data_or_other(ty, ctx),
    }
}

/// Type `html"…"`: `Html`, with each hole judged by its context. The treatment of each hole
/// is recorded for the emitter as [`Callee::HtmlLit`].
pub(super) fn check_html_literal(expr: &Expr, parts: &[InterpPart], ctx: &mut Ctx) -> Option<TyId> {
    super::calls::refuse_experimental(LITERAL_ITEM, expr.span, ctx);
    let (units, holes, text) = units_of(parts);
    // Type every hole first, so a hole's own error is reported whatever the markup is.
    let kinds: Vec<Option<FieldKind>> = holes
        .iter()
        .map(|h| type_of(h, None, ctx).map(|ty| hole_kind(ty, ctx)))
        .collect();
    let Some(html) = super::template_calls::html_ty(ctx) else {
        ctx.errors.push(
            CompileError::new(
                templates::NEEDS_BYNK_HTML,
                expr.span,
                "an `html\"…\"` fragment needs `uses bynk.html`",
            )
            .with_note("a fragment's value is `Html`, which `bynk.html` declares; add `uses bynk.html` to this unit"),
        );
        return None;
    };
    let analysis = html_template::tokeniser::analyse_fragment(&units);
    let before = ctx.errors.len();
    for r in &analysis.markup {
        let mut err = CompileError::new(
            templates::refusal_code(r.code),
            expr.span,
            r.message.clone(),
        );
        if let At::Offset(o) = r.at {
            err = err.with_note(format!("near `{}`", near(&text, o)));
        }
        if let Some(note) = &r.note {
            err = err.with_note(note.clone());
        }
        ctx.errors.push(err);
    }
    let refused: BTreeMap<usize, &html_template::Refusal> = analysis.refused_holes().collect();
    let judged = analysis.holes().ok();
    let mut treatments = Vec::with_capacity(holes.len());
    for (n, hole) in holes.iter().enumerate() {
        // Hover on the hole says where it sits and what fills it there (§12): the editor's note.
        let note = match (refused.get(&n), judged.as_ref().and_then(|j| j.get(n))) {
            (Some(r), _) => Some(format!("Refused here: {}", r.message)),
            (_, Some(Some(Ok(context)))) => Some(templates::describe_context(context)),
            _ => None,
        };
        if let Some(note) = note {
            // The hole is `\(`, the expression and `)`; the span read is the expression's.
            let span = Span::new(hole.span.start.saturating_sub(2), hole.span.end + 1);
            ctx.refs.record_hole_note(span, note);
        }
        if let Some(r) = refused.get(&n) {
            let mut err = CompileError::new(
                templates::refusal_code(r.code),
                hole.span,
                r.message.clone(),
            );
            if let Some(note) = &r.note {
                err = err.with_note(note.clone());
            }
            ctx.errors.push(err);
            continue;
        }
        // A context is good only in accepted markup.
        let Some(Some(Ok(context))) = judged.and_then(|j| j.get(n).cloned()) else {
            continue;
        };
        let Some(kind) = &kinds[n] else { continue };
        match templates::treatment(&context, kind) {
            Ok(t) => treatments.push(t),
            Err((code, message, note)) => ctx
                .errors
                .push(CompileError::new(code, hole.span, message).with_note(note)),
        }
    }
    if ctx.errors.len() == before {
        ctx.callees.insert(expr.id, Callee::HtmlLit(treatments));
    }
    Some(html)
}

/// The analysis of an `html"…"` fragment, for the constructs a computed policy blocks (§12).
pub fn fragment_analysis(parts: &[InterpPart]) -> html_template::TemplateAnalysis {
    let (units, _, text) = units_of(parts);
    let analysis = html_template::tokeniser::analyse_fragment(&units);
    html_template::TemplateAnalysis {
        split: html_template::placeholders::split(&text),
        analysis,
    }
}

/// The inline code of an `html"…"` fragment (§12), read from the same tokens the checker judged it by.
pub fn fragment_inline_code(parts: &[InterpPart]) -> html_template::InlineCode {
    let (units, _, _) = units_of(parts);
    let analysis = html_template::tokeniser::analyse_fragment(&units);
    html_template::inline_code(&analysis.tokens)
}

/// The codes of a hole-free fragment's markup refusals, for the hint on `Html.unsafe` and for
/// tests of the tokeniser's fragment rule on its own.
pub fn fragment_codes(text: &str) -> Vec<&'static str> {
    let units: Vec<Unit> = html_template::tokeniser::chars(&html_template::normalise(text));
    let analysis = html_template::tokeniser::analyse_fragment(&units);
    analysis
        .markup
        .iter()
        .map(|r| templates::refusal_code(r.code))
        .collect()
}

/// Whether `lit` is, with no holes, a valid fragment.
fn is_valid_fragment(lit: &str) -> bool {
    fragment_codes(lit).is_empty()
}

/// `Html.unsafe(markup, reason)` outside `bynk.html`: the one raw door to `Html`. `None` when the
/// call is not `Html.unsafe` on `bynk.html`'s `Html`, or is inside `bynk.html` itself (whose own
/// one-argument `unsafe` builds `Html`'s other operations).
pub(crate) fn check_html_unsafe(
    receiver: &Expr,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    let ExprKind::Ident(id) = &receiver.kind else {
        return None;
    };
    if method.name != "unsafe"
        || ctx.lookup(id.name.as_str()).is_some()
        || !templates::is_html_type(&id.name, &ctx.input.types)
        || ctx.input.is_local_type(&id.name)
    {
        return None;
    }
    let html = super::template_calls::html_ty(ctx);
    if args.len() != 2 {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Html.unsafe` takes 2 arguments (the markup and the reason), got {}",
                    args.len()
                ),
            )
            .with_note("`Html.unsafe(markup, \"why this markup is trusted\")`"),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(html);
    }
    let string = ctx.tys.intern(Ty::Base(BaseType::String));
    super::calls::check_arg(&args[0], string, "`Html.unsafe`'s markup", ctx);
    let reason = match &args[1].kind {
        ExprKind::StrLit(s, ..) if !s.trim().is_empty() => Some(s.clone()),
        kind => {
            let empty = matches!(kind, ExprKind::StrLit(..));
            let _ = type_of(&args[1], None, ctx);
            ctx.errors.push(
                CompileError::new(
                    UNSAFE_REASON_NOT_LITERAL,
                    args[1].span,
                    if empty {
                        "`Html.unsafe`'s reason is empty"
                    } else {
                        "`Html.unsafe`'s reason must be a string literal"
                    },
                )
                .with_note("the reason is read in review and by `bynk check --unsafe-html`, so it is written at the call, not computed or named elsewhere: `Html.unsafe(rendered, \"markdown the editor wrote, rendered by our own renderer\")`"),
            );
            None
        }
    };
    if let ExprKind::StrLit(markup, ..) = &args[0].kind {
        ctx.errors.push(unsafe_literal_hint(span, &args[0], markup));
    }
    if let Some(reason) = reason {
        ctx.callees
            .insert(expr_id, Callee::HtmlUnsafe(UnsafeSite { span, reason }));
    }
    Some(html)
}

/// The hint on `Html.unsafe("<literal>", …)`: write `html"…"`, which is checked. The fix is
/// machine-applicable when the literal is written as a plain or multi-line string and is a valid
/// fragment as it stands.
fn unsafe_literal_hint(call: Span, markup_arg: &Expr, markup: &str) -> CompileError {
    let mut hint = CompileError::new(
        UNSAFE_LITERAL,
        markup_arg.span,
        "this markup is a literal, so it can be checked: write it as `html\"…\"`",
    )
    .with_note("`html\"…\"` is tokenised at compile time and its holes are escaped for where they sit; `Html.unsafe` is for markup that is only known at run time");
    if is_valid_fragment(markup) {
        hint = hint.with_suggestion(
            "write the literal as `html\"…\"`",
            vec![(
                call,
                format!("html\"{}\"", bynk_syntax::print::escape_string(markup)),
            )],
            Applicability::MachineApplicable,
        );
    }
    hint
}
