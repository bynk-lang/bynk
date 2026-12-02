//! The envelope-refinement track (S2): the deprecation of the closed claim catalogue
//! (`hasClaim`, `claimEquals`), `bynk.actor.claim_predicate_deprecated`.
//!
//! The catalogue still compiles and still lowers exactly as before; this module only builds the
//! warning and its guidance. The safety rule is the track's (§9.2, ruling Q2 = A): **the automatic
//! fix is exact or absent, and never widens admission.**
//!
//! - `claimEquals("n", "v")` is exactly `claims.get("n") == Some("v")`: `get` is `Some` only for a
//!   JSON string, and string equality is what the catalogue tested. The fix rewrites each such call
//!   on its own span, parenthesised unless it already stands alone or in brackets, so the
//!   surrounding `&&`, `||`, `!` and brackets are byte-for-byte what the author wrote.
//! - `hasClaim("n")` is JavaScript truthiness over any JSON value, so **no single rewrite preserves
//!   it** (the type-specific ones are narrower, `has` is wider). A predicate containing any
//!   `hasClaim` therefore gets **no fix at all**, not even for its `claimEquals` operands: a partial
//!   fix would leave source that stops compiling in the removal release. The warning names the
//!   replacement for each JSON type and leaves the choice to the author.

use bynk_syntax::ast::{BinOp, Expr, ExprKind, UnaryOp};
use bynk_syntax::error::{Applicability, CompileError};
use bynk_syntax::span::Span;

/// One catalogue call found in a predicate.
enum Leaf {
    /// `hasClaim("name")`.
    Has { name: String },
    /// `claimEquals("name", "value")`, at `span`, with the text its fix would write when it is
    /// exactly rewritable.
    Equals {
        span: Span,
        name: String,
        value: String,
        /// Whether the call must be parenthesised: it is neither the whole predicate nor already
        /// inside brackets.
        needs_parens: bool,
    },
}

fn str_lit(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::StrLit(s) => Some(s.as_str()),
        _ => None,
    }
}

/// Collect the catalogue calls of `e` in source order. `bracketed` is whether `e` is the whole
/// predicate or the direct operand of a bracket, so a call there needs no extra brackets.
fn collect(e: &Expr, bracketed: bool, out: &mut Vec<Leaf>) {
    match &e.kind {
        ExprKind::Paren(inner) => collect(inner, true, out),
        ExprKind::BinOp(BinOp::And | BinOp::Or, l, r) => {
            collect(l, false, out);
            collect(r, false, out);
        }
        ExprKind::UnaryOp(UnaryOp::Not, inner) => collect(inner, false, out),
        ExprKind::Call { name, args, .. } => match (name.name.as_str(), args.as_slice()) {
            ("hasClaim", [a]) => {
                if let Some(n) = str_lit(a) {
                    out.push(Leaf::Has {
                        name: n.to_string(),
                    });
                }
            }
            ("claimEquals", [a, b]) => {
                if let (Some(n), Some(v)) = (str_lit(a), str_lit(b)) {
                    out.push(Leaf::Equals {
                        span: e.span,
                        name: n.to_string(),
                        value: v.to_string(),
                        needs_parens: !bracketed,
                    });
                }
            }
            _ => {}
        },
        _ => {}
    }
}

/// Whether `s` can be written in a Bynk string literal exactly as it is, so the rewrite never has
/// to escape (and so never has to guess an escape's meaning): no quote, backslash, interpolation
/// brace, dollar or control character.
fn plain(s: &str) -> bool {
    s.chars()
        .all(|c| !(c == '"' || c == '\\' || c == '$' || c == '{' || c == '}' || c.is_control()))
}

/// The exact rewrite of `claimEquals(name, value)`.
pub fn claim_equals_rewrite(name: &str, value: &str) -> String {
    format!("claims.get(\"{name}\") == Some(\"{value}\")")
}

/// The warning for a refinement actor `actor` whose `where` parsed as the closed catalogue
/// (`predicate`).
pub fn claim_predicate_deprecated(actor: &str, predicate: &Expr) -> CompileError {
    let mut leaves = Vec::new();
    collect(predicate, true, &mut leaves);
    // Every distinct `hasClaim` name, in source order: the guidance below applies to each.
    let mut has_names: Vec<&str> = Vec::new();
    for l in &leaves {
        if let Leaf::Has { name } = l
            && !has_names.contains(&name.as_str())
        {
            has_names.push(name.as_str());
        }
    }
    let first_has = has_names.first().map(|n| n.to_string());
    let mut err = CompileError::new(
        "bynk.actor.claim_predicate_deprecated",
        predicate.span,
        format!(
            "the claim predicate of `{actor}` uses `hasClaim`/`claimEquals`, which are deprecated: write an ordinary expression over `claims`"
        ),
    )
    .with_note(
        "an actor refinement's `where` is now an ordinary pure `Bool` expression over `identity` and `claims`; \
         the closed catalogue still works for now and is removed in a later release",
    );
    if leaves.iter().any(|l| matches!(l, Leaf::Equals { .. })) {
        err = err.with_note(
            "`claimEquals(\"n\", \"v\")` is exactly `claims.get(\"n\") == Some(\"v\")`: `get` is `Some` only for a JSON string",
        );
    }
    if let Some(n) = &first_has {
        let each = if has_names.len() > 1 {
            format!(
                "The replacements are written for `{n}`; the same decision applies to each of {}. ",
                has_names
                    .iter()
                    .map(|h| format!("`hasClaim(\"{h}\")`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            String::new()
        };
        err = err.with_note(format!(
            "{each}`hasClaim(\"{n}\")` is true for any truthy JSON value (`true`, a non-empty string, a non-zero number, \
             and every array and object, `[]` and `{{}}` included), so no single rewrite means the same and none is \
             applied for you. Write the test for the claim's actual type, and check the tokens your identity provider issues:\n\
             - a boolean: `claims.getBool(\"{n}\") == Some(true)`\n\
             - a string that is not empty: `claims.get(\"{n}\") is Some(s) && s != \"\"`\n\
             - an array of strings, empty or not: `claims.getList(\"{n}\") is Some(_)`; non-empty: `claims.getList(\"{n}\") is Some(xs) && !xs.isEmpty()`\n\
             - presence alone: `claims.has(\"{n}\")`, which also admits `false`, `0`, `\"\"` and `null`\n\
             A number or an object has no reader; a `hasClaim` inside `!(…)` needs the same decision, and a wrong guess there widens admission."
        ));
    }
    // The automatic fix: exact or absent. Absent when any `hasClaim` is present, and when a name or
    // value would need escaping.
    let exact = first_has.is_none()
        && !leaves.is_empty()
        && leaves.iter().all(|l| match l {
            Leaf::Equals { name, value, .. } => plain(name) && plain(value),
            Leaf::Has { .. } => false,
        });
    if exact {
        let edits: Vec<(Span, String)> = leaves
            .iter()
            .filter_map(|l| match l {
                Leaf::Equals {
                    span,
                    name,
                    value,
                    needs_parens,
                } => {
                    let text = claim_equals_rewrite(name, value);
                    Some((
                        *span,
                        if *needs_parens {
                            format!("({text})")
                        } else {
                            text
                        },
                    ))
                }
                Leaf::Has { .. } => None,
            })
            .collect();
        err = err.with_suggestion(
            "rewrite `claimEquals` to the ordinary expression `claims.get(…) == Some(…)`",
            edits,
            Applicability::MachineApplicable,
        );
    }
    err
}
