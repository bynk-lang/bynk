//! The envelope-refinement track (S4): the retired closed claim catalogue (`hasClaim`,
//! `claimEquals`), `bynk.actor.claim_predicate_retired`.
//!
//! The catalogue is gone: a refinement actor's `where` is an ordinary expression over `identity`
//! and `claims`. This module is the one place that still names the old calls, to **refuse** them
//! (an error, so nothing is emitted) with a message that says what to write instead.
//!
//! **Fail closed.** The recogniser is broad on purpose. Any call whose callee is `hasClaim` or
//! `claimEquals`, anywhere in the expression, is retired: bare (`hasClaim("a")`), qualified or as a
//! method (`claims.hasClaim("a")`, `lib.claimEquals(…)`), with a literal argument or not, nested in
//! a `match`, a `let`, an `if` or a lambda. A user function of one of those names inside a
//! refinement is refused too, which is acceptable: the names are reserved for the retired
//! vocabulary, and a refused predicate can never admit anyone.
//!
//! The safety rule of the automatic fix is unchanged from the deprecation (ruling Q2 = A):
//! **it is exact or absent, and never widens admission.**
//!
//! - `claimEquals("n", "v")` is exactly `claims.get("n") == Some("v")`: `get` is `Some` only for a
//!   JSON string, and string equality is what the catalogue tested. The fix rewrites each such call
//!   on its own span, parenthesised unless it already stands alone or in brackets, so the
//!   surrounding `&&`, `||`, `!` and brackets are byte-for-byte what the author wrote.
//! - `hasClaim("n")` was JavaScript truthiness over any JSON value, so **no single rewrite is
//!   equivalent** (the type-specific ones are narrower, `has` is wider). A predicate containing any
//!   `hasClaim` therefore gets **no fix at all**, not even for its `claimEquals` operands. The
//!   error names the replacement for each JSON type and leaves the choice to the author.
//! - A predicate that is not built only from the structural combinators and well-formed
//!   `claimEquals` calls (a qualified or method call, a non-literal argument, a name or value that
//!   would need escaping) also gets no fix.

use bynk_syntax::ast::{BinOp, Expr, ExprKind, UnaryOp, expr_children};
use bynk_syntax::error::{Applicability, CompileError};
use bynk_syntax::span::Span;

/// The retired callee names.
const RETIRED: [&str; 2] = ["hasClaim", "claimEquals"];

fn is_retired(name: &str) -> bool {
    RETIRED.contains(&name)
}

/// Whether `e` contains a call to a retired name, anywhere: bare, qualified or as a method.
pub fn mentions_retired_call(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Call { name, .. } if is_retired(&name.name) => true,
        ExprKind::MethodCall { method, .. } if is_retired(&method.name) => true,
        _ => expr_children(e).into_iter().any(mentions_retired_call),
    }
}

fn str_lit(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::StrLit(s, ..) => Some(s.as_str()),
        _ => None,
    }
}

/// What a predicate's retired calls are, for the notes.
#[derive(Default)]
struct Survey {
    /// Each distinct literal `hasClaim` name, in source order.
    has: Vec<String>,
    /// A well-formed `claimEquals` is present.
    equals: bool,
    /// A retired call that is not a plain literal call (qualified, a method, a non-literal
    /// argument, the wrong number of arguments).
    other: bool,
}

fn survey(e: &Expr, out: &mut Survey) {
    match &e.kind {
        ExprKind::Call {
            name,
            type_args,
            args,
            ..
        } if is_retired(&name.name) => {
            match (name.name.as_str(), type_args.is_empty(), args.as_slice()) {
                ("hasClaim", true, [a]) if str_lit(a).is_some() => {
                    let n = str_lit(a).unwrap_or_default().to_string();
                    if !out.has.contains(&n) {
                        out.has.push(n);
                    }
                }
                ("claimEquals", true, [a, b]) if str_lit(a).is_some() && str_lit(b).is_some() => {
                    out.equals = true;
                }
                _ => out.other = true,
            }
        }
        ExprKind::MethodCall { method, .. } if is_retired(&method.name) => out.other = true,
        _ => {}
    }
    for c in expr_children(e) {
        survey(c, out);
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

/// The edits that rewrite `e` exactly, or `false` when it is not built only from `&&`, `||`, `!`,
/// brackets and well-formed plain `claimEquals` calls. `bracketed` is whether `e` is the whole
/// predicate or the direct operand of a bracket, so a call there needs no extra brackets.
fn exact_edits(e: &Expr, bracketed: bool, out: &mut Vec<(Span, String)>) -> bool {
    match &e.kind {
        ExprKind::Paren(inner) => exact_edits(inner, true, out),
        ExprKind::BinOp(BinOp::And | BinOp::Or, l, r) => {
            exact_edits(l, false, out) && exact_edits(r, false, out)
        }
        ExprKind::UnaryOp(UnaryOp::Not, inner) => exact_edits(inner, false, out),
        ExprKind::Call {
            name,
            type_args,
            args,
            ..
        } if name.name == "claimEquals" && type_args.is_empty() => match args.as_slice() {
            [a, b] => match (str_lit(a), str_lit(b)) {
                (Some(n), Some(v)) if plain(n) && plain(v) => {
                    let text = claim_equals_rewrite(n, v);
                    out.push((e.span, if bracketed { text } else { format!("({text})") }));
                    true
                }
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

/// The error for a refinement actor `actor` whose `where` (`predicate`) calls a retired name.
pub fn claim_predicate_retired(actor: &str, predicate: &Expr) -> CompileError {
    let mut found = Survey::default();
    survey(predicate, &mut found);
    let first_has = found.has.first().cloned();
    let mut err = CompileError::new(
        "bynk.actor.claim_predicate_retired",
        predicate.span,
        format!(
            "the claim predicate of `{actor}` uses `hasClaim`/`claimEquals`, which are retired: write an ordinary expression over `claims`"
        ),
    )
    .with_note(
        "an actor refinement's `where` is an ordinary pure `Bool` expression over `identity` and `claims`; \
         the closed vocabulary `hasClaim`/`claimEquals` was deprecated and has been removed",
    );
    if found.other {
        err = err.with_note(
            "a call to `hasClaim` or `claimEquals` in any form (qualified, as a method, or with an argument that is not a \
             string literal) is refused: those names are retired, and no such call can appear in a predicate",
        );
    }
    if found.equals {
        err = err.with_note(
            "`claimEquals(\"n\", \"v\")` is exactly `claims.get(\"n\") == Some(\"v\")`: `get` is `Some` only for a JSON string",
        );
    }
    if let Some(n) = &first_has {
        let each = if found.has.len() > 1 {
            format!(
                "The replacements are written for `{n}`; the same decision applies to each of {}. ",
                found
                    .has
                    .iter()
                    .map(|h| format!("`hasClaim(\"{h}\")`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            String::new()
        };
        err = err.with_note(format!(
            "{each}`hasClaim(\"{n}\")` was true for any truthy JSON value (`true`, a non-empty string, a non-zero number, \
             and every array and object, `[]` and `{{}}` included), so no single rewrite means the same and none is \
             applied for you. Write the test for the claim's actual type, and check the tokens your identity provider issues:\n\
             - a boolean: `claims.getBool(\"{n}\") == Some(true)`\n\
             - a string that is not empty: `claims.get(\"{n}\") is Some(s) && s != \"\"`\n\
             - an array of strings, empty or not: `claims.getList(\"{n}\") is Some(_)`; non-empty: `claims.getList(\"{n}\") is Some(xs) && !xs.isEmpty()`\n\
             - presence alone: `claims.has(\"{n}\")`, which also admits `false`, `0`, `\"\"` and `null`\n\
             A number or an object has no reader; a `hasClaim` inside `!(…)` needs the same decision, and a wrong guess there widens admission."
        ));
    }
    // The automatic fix: exact or absent. Absent when any `hasClaim` (or any other retired form) is
    // present, and when a name or value would need escaping.
    let mut edits = Vec::new();
    if first_has.is_none() && !found.other && exact_edits(predicate, true, &mut edits) {
        err = err.with_suggestion(
            "rewrite `claimEquals` to the ordinary expression `claims.get(…) == Some(…)`",
            edits,
            Applicability::MachineApplicable,
        );
    }
    err
}

#[cfg(test)]
mod tests {
    use super::*;
    use bynk_syntax::ast::{CommonsItem, SourceUnit};

    /// The `where` expression of `actor A = U where <src>`, parsed as the compiler does.
    fn expr(src: &str) -> Expr {
        let text = format!(
            "context t\n\ntype Id = String where NonEmpty\n\nactor U {{ auth = Bearer(secret = \"S\"), identity = Id }}\n\nactor A = U where {src}\n"
        );
        let tokens = bynk_syntax::lexer::tokenize(&text).expect("lex");
        let SourceUnit::Context(c) =
            bynk_syntax::parser::parse_unit(&tokens, &text).expect("parse")
        else {
            panic!("a context");
        };
        c.items
            .into_iter()
            .find_map(|i| match i {
                CommonsItem::Actor(a) if a.name.name == "A" => a.refinement.map(|r| r.predicate),
                _ => None,
            })
            .expect("the refinement")
    }

    #[test]
    fn every_form_of_a_retired_call_is_recognised() {
        for src in [
            "hasClaim(\"a\")",
            "claimEquals(\"a\", \"b\")",
            "claimEquals(\"a\", \"b\") && claims.has(\"c\")",
            "claims.hasClaim(\"a\")",
            "claims.claimEquals(\"a\", \"b\")",
            "lib.hasClaim(\"a\")",
            "hasClaim(name)",
            "hasClaim()",
            "!(claims.has(\"a\") || hasClaim(\"b\"))",
            "match claims.get(\"a\") { Some(s) => hasClaim(s), None => false }",
            "if claims.has(\"a\") { hasClaim(\"a\") } else { false }",
            "claims.get(\"a\") is Some(s) && claims.hasClaim(s)",
        ] {
            assert!(mentions_retired_call(&expr(src)), "`{src}` is retired");
        }
    }

    #[test]
    fn the_replacement_spellings_are_not_retired() {
        for src in [
            "claims.get(\"a\") == Some(\"b\")",
            "claims.getBool(\"a\") == Some(true)",
            "claims.has(\"a\") && identity.length() == 4",
        ] {
            assert!(!mentions_retired_call(&expr(src)), "`{src}` is not retired");
        }
    }

    /// A refinement the checker refused is still an admission at the seam, whichever scheme it
    /// refines, so it can never reach the emitter as an unguarded seam. Parsed without the checker.
    #[test]
    fn a_refused_refinement_still_builds_an_admission_seam() {
        use std::collections::HashMap;
        let source = |base: &str| {
            format!(
                "context t\n\ntype Id = String where NonEmpty\n\n{base}\n\nactor Admin = U where hasClaim(\"admin\")\n\nservice api from http {{\n  on GET(\"/a\") () -> Effect[HttpResult[String]] by Admin {{ Ok(\"a\") }}\n}}\n"
            )
        };
        for (base, bearer) in [
            (
                "actor U { auth = Bearer(secret = \"S\"), identity = Id }",
                true,
            ),
            (
                "actor U { auth = Oidc(issuer = \"https://i.test\", audience = \"a\", jwks = \"https://i.test/jwks\"), identity = Id }",
                false,
            ),
        ] {
            let text = source(base);
            let tokens = bynk_syntax::lexer::tokenize(&text).expect("lex");
            let SourceUnit::Context(c) =
                bynk_syntax::parser::parse_unit(&tokens, &text).expect("parse")
            else {
                panic!("a context");
            };
            let mut actors = HashMap::new();
            let mut handler = None;
            for item in &c.items {
                match item {
                    CommonsItem::Actor(a) => {
                        actors.insert(a.name.name.clone(), a.clone());
                    }
                    CommonsItem::Service(svc) => handler = svc.handlers.first().cloned(),
                    _ => {}
                }
            }
            let handler = handler.expect("a handler");
            let admission = if bearer {
                crate::actors::bearer_seam_for(&handler, &actors)
                    .expect("a bearer seam")
                    .admission
            } else {
                crate::actors::oidc_seam_for(&handler, &actors)
                    .expect("an oidc seam")
                    .admission
            };
            assert_eq!(
                admission.map(|a| a.actor),
                Some("Admin".to_string()),
                "a refused refinement is an admission, never an unguarded seam (bearer: {bearer})"
            );
        }
    }

    #[test]
    fn the_fix_is_exact_or_absent() {
        let fix = |src: &str| {
            let e = expr(src);
            claim_predicate_retired("A", &e)
                .suggestions
                .first()
                .map(|s| s.edits.len())
        };
        assert_eq!(fix("claimEquals(\"a\", \"b\")"), Some(1));
        assert_eq!(
            fix("claimEquals(\"a\", \"b\") || !claimEquals(\"c\", \"d\")"),
            Some(2)
        );
        // Any hasClaim: no fix, even for the exact operands.
        assert_eq!(fix("hasClaim(\"a\")"), None);
        assert_eq!(fix("claimEquals(\"a\", \"b\") && hasClaim(\"c\")"), None);
        assert_eq!(fix("!(claimEquals(\"a\", \"b\") || hasClaim(\"c\"))"), None);
        // Not a plain call: no fix.
        assert_eq!(fix("claims.claimEquals(\"a\", \"b\")"), None);
        assert_eq!(fix("claimEquals(name, \"b\")"), None);
        assert_eq!(fix("claimEquals(\"a\\\"q\", \"b\")"), None);
        // A retired call inside something the fix does not rewrite: no fix.
        assert_eq!(
            fix(
                "claimEquals(\"a\", \"b\") && (match claims.get(\"x\") { Some(s) => hasClaim(s), None => false })"
            ),
            None
        );
    }
}
