//! Typed HTML (#3927, slice 3): `html"…"` and `Html.unsafe` as TypeScript.
//!
//! A fragment lowers as a template does (`emitter::templates`): a template literal of its
//! literal markup with each hole written through the escape its context needs, which the checker
//! chose and recorded as `Callee::HtmlLit`. `Html` is a branded `string`, so the result costs
//! nothing at run time. `Html.unsafe(markup, reason)` lowers to `markup`, as the identity: the
//! reason is for review and for `bynk check --unsafe-html`, not for the program.

use bynk_check::checker::Callee;
use bynk_check::templates::Treatment;
use bynk_syntax::ast::{BaseType, Expr, InterpPart};
use bynk_ts::TsExpr;

use super::super::lower_ctx::LowerCtx;
use super::escape_ts_template;
use super::{Lowered, Pre};
use crate::ts_build::{call, ident};

/// A scalar hole's text, as an interpolation hole writes it.
fn text_of(value: TsExpr, base: BaseType, cx: &mut LowerCtx) -> TsExpr {
    match base {
        BaseType::Decimal => {
            cx.note_decimal("__bynkDecimalToString");
            call(ident("__bynkDecimalToString"), vec![value])
        }
        BaseType::Instant => call(ident("__bynkInstantToIso"), vec![value]),
        BaseType::Duration => call(ident("__bynkDurationToString"), vec![value]),
        BaseType::String => value,
        BaseType::Int | BaseType::Bool | BaseType::Float | BaseType::Bytes => {
            call(ident("String"), vec![value])
        }
    }
}

/// Lower the `html"…"` fragment `e`.
pub(super) fn lower_html_lit(e: &Expr, parts: &[InterpPart], cx: &mut LowerCtx) -> Lowered {
    let treatments = match cx.commons().callees.get(&e.id) {
        Some(Callee::HtmlLit(t)) => t.clone(),
        _ => panic!("bynk internal error: an `html\"…\"` fragment reached emission unchecked"),
    };
    let mut pre = Pre::new();
    // The same line breaks the checker tokenised, and a browser reads: CRLF and a lone CR are LF.
    let mut chunks: Vec<String> = vec![String::new()];
    let mut exprs: Vec<TsExpr> = Vec::new();
    let mut holes = treatments.iter();
    for part in parts {
        match part {
            InterpPart::Chunk(text) => {
                let text = bynk_check::html_template::normalise(text);
                if let Some(last) = chunks.last_mut() {
                    last.push_str(&escape_ts_template(&text));
                }
            }
            InterpPart::Hole(hole) => {
                let treatment = holes
                    .next()
                    .expect("bynk internal error: a fragment hole has no treatment");
                if matches!(treatment, Treatment::Json) {
                    // A JSON data block (C9): the value's `Json.encode` text, its markup characters escaped.
                    let json = super::super::lower_call::codec_statics::json_encode(
                        &mut pre, hole, cx, false,
                    )
                    .expect("bynk internal error: a JSON data block's value has no encoding");
                    exprs.push(call(ident("__bynkJsonForHtml"), vec![json]));
                    chunks.push(String::new());
                    continue;
                }
                let value = pre.lower_node(hole, cx);
                exprs.push(match treatment {
                    Treatment::Html => value,
                    Treatment::Text(b) => {
                        let text = text_of(value, *b, cx);
                        call(ident("escapeText"), vec![text])
                    }
                    Treatment::Attr(b) => {
                        let text = text_of(value, *b, cx);
                        call(ident("escapeAttr"), vec![text])
                    }
                    Treatment::Href => call(ident("escapeAttr"), vec![value]),
                    Treatment::UrlPart(b) => {
                        let text = text_of(value, *b, cx);
                        call(
                            ident("escapeAttr"),
                            vec![call(ident("__bynkPercentEncode"), vec![text])],
                        )
                    }
                    Treatment::Asset => call(
                        ident("escapeAttr"),
                        vec![TsExpr::Member {
                            object: Box::new(value),
                            property: "url".to_string(),
                        }],
                    ),
                    Treatment::Json => unreachable!("a JSON data block is lowered above"),
                });
                chunks.push(String::new());
            }
        }
    }
    let literal = TsExpr::template_lit(chunks, exprs);
    pre.finish(TsExpr::As {
        expr: Box::new(literal),
        ty: bynk_ts::TsType::named("Html"),
    })
}
