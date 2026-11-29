//! Typed HTML (#3927, slice 4): `Page(html)` and `PageError(status, html)`.
//!
//! A page is an `HttpResult` whose body is markup the compiler checked. The body is an `Html` and
//! nothing else: not a `String`, not `Bytes`, and the content type is not an argument, so a page
//! can never carry unescaped text and never answer as another type. `PageError` takes its status
//! as `RawError` does, an `ErrorStatus` name resolved here, so an error page is always 4xx or 5xx.

use super::*;

/// The synthetic path `Page` and `PageError` are checked under (§14): behind `bynk.html.typed`.
pub const PAGE_ITEM: &str = "bynk.html.typed.page";

/// The diagnostic code of a `PageError` whose first argument is not an `ErrorStatus` name.
pub const PAGE_ERROR_STATUS: &str = "bynk.http.page_error_status";

/// Type `Page(html)` or `PageError(status, html)`: an `HttpResult`.
pub(super) fn check_page_variant(
    span: Span,
    variant: HttpVariant,
    args: &[Expr],
    expected_t: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    super::calls::refuse_experimental(PAGE_ITEM, span, ctx);
    let with_status = variant.payload == HttpVariantPayload::PageError;
    let want = if with_status { 2 } else { 1 };
    let shape = if with_status {
        "2 arguments (an `ErrorStatus` and an `Html` page)"
    } else {
        "1 argument (an `Html` page)"
    };
    if args.len() != want {
        ctx.errors.push(CompileError::new(
            "bynk.types.variant_arity",
            span,
            format!(
                "`HttpResult.{}` expects {shape}, but {} given",
                variant.name,
                crate::arity_text::count_given(args.len())
            ),
        ));
        for (i, a) in args.iter().enumerate() {
            // A status name in first place is read, not typed (as `RawError`'s is).
            if with_status && i == 0 && bynk_syntax::ast::raw_error_status(a).is_some() {
                continue;
            }
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    if with_status && bynk_syntax::ast::raw_error_status(&args[0]).is_none() {
        ctx.errors.push(
            CompileError::new(
                PAGE_ERROR_STATUS,
                args[0].span,
                "`PageError`'s status must be an `ErrorStatus` name, such as `NotFound` or `ErrorStatus.Conflict`",
            )
            .with_note(format!(
                "the error statuses are the 4xx and 5xx `HttpResult` variants: {}",
                HTTP_VARIANTS
                    .iter()
                    .filter(|v| bynk_syntax::ast::error_status(v.name).is_some())
                    .map(|v| format!("`{}` ({})", v.name, v.status))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        );
    }
    let Some(html) = super::template_calls::html_ty(ctx) else {
        ctx.errors.push(
            CompileError::new(
                crate::templates::NEEDS_BYNK_HTML,
                span,
                format!("`{}` needs `uses bynk.html`", variant.name),
            )
            .with_note("a page's body is `Html`, which `bynk.html` declares; add `uses bynk.html` to this unit"),
        );
        // Still type the body, so its own errors are reported.
        let _ = type_of(&args[want - 1], None, ctx);
        return None;
    };
    let body = &args[want - 1];
    let got = type_of(body, Some(html), ctx)?;
    if !compatible(got, html, ctx.tys) {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.argument_mismatch",
                body.span,
                format!(
                    "`HttpResult.{}` expects an `Html` page, but got `{}`",
                    variant.name,
                    got.display(ctx.tys)
                ),
            )
            .with_note("a page is markup the compiler checked: write it as `html\"…\"`, fill a `template`, or show text with `Html.text(s)`; no other type converts to `Html`"),
        );
        return None;
    }
    let t_ty = expected_t.unwrap_or(ctx.tys.intern(Ty::Unit));
    Some(ctx.tys.intern(Ty::HttpResult(t_ty, None)))
}
