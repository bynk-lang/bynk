//! `par { … }` as a statement (#2640): each binding a thunk, joined by `__bynkSettleAll`. Split out
//! of `lower_stmt.rs` to keep it under the module-size ceiling (#5232).

use super::super::lower_ctx::LowerCtx;
use super::super::lower_stmt::{Body, lower_effect_let_value, stmt_item};
use super::super::ts_types::ts_type_ref_to_ts_type;
use super::Pre;
use bynk_syntax::ast::Statement;

/// #2640: `par { let a <- e1  let b <- e2 }` →
/// `const [a, b] = await __bynkSettleAll([() => e1, () => e2]);`.
///
/// Each binding is a thunk and the join calls them in source order, so each
/// effect is issued before the next binding is evaluated and before any is
/// awaited. A thunk that throws synchronously (a refinement or bounds check, a
/// provider that throws before it returns a promise) becomes a rejected entry
/// rather than escaping with an earlier effect left unawaited (ADR 0426), and the
/// first rejection in source order still wins (see `settle.ts`). A binding's
/// hoisted statements sit inside its thunk, so they run at its turn. A `do`
/// binding takes a hole in the pattern. A binding with a type annotation types
/// its thunk's result (`(): Promise<T> => …`), so the destructured name has the
/// type `const x: T = await e` gives it. Every effect is still awaited, so
/// ADR 0426's guarantee holds.
pub(in crate::emitter) fn emit_par(
    body: &mut Body,
    p: &bynk_syntax::ast::ParStmt,
    cx: &mut LowerCtx,
) {
    // `None` for a `do`, which binds nothing; the name (or `_`) for a `let`.
    let mut names: Vec<Option<&bynk_syntax::ast::Ident>> = Vec::new();
    // Each binding's hoisted statements, its value, its annotation, and whether
    // lowering it awaited (1A.14, Decision D of #3715).
    let mut parts: Vec<ParPart> = Vec::new();
    for st in &p.statements {
        let mut pre = Pre::new();
        // Each part has its own flag, as 1A.12 gave each IIFE, so a thunk is
        // `async` because *its* lowering awaited, not because its hoisted text
        // happens to contain `"await "` (a string literal can).
        let saved_await = std::mem::take(&mut cx.emitted_await);
        let (value, annot) = match st {
            Statement::EffectLet(l) => {
                let value = lower_effect_let_value(l, &mut pre, cx);
                names.push(Some(&l.name));
                (value, l.type_annot.as_ref())
            }
            Statement::Do(d) => {
                let value = pre.lower_node(&d.value, cx);
                names.push(None);
                (value, None)
            }
            // The checker refuses every other statement in a `par` block.
            Statement::Let(..)
            | Statement::Expect(..)
            | Statement::Assign(..)
            | Statement::Advance(..)
            | Statement::Seed(..)
            | Statement::Fire(..)
            | Statement::Par(..) => {
                cx.emitted_await = saved_await;
                continue;
            }
        };
        let asynchronous = std::mem::replace(&mut cx.emitted_await, saved_await);
        parts.push(ParPart {
            pre,
            value,
            annot,
            asynchronous,
        });
    }
    // The names are bound only after every value is lowered, so a binding that
    // reads an outer name its own `let` re-binds still sees the outer one.
    let mut pattern: Vec<String> = names
        .iter()
        .map(|n| n.map(|id| cx.bind_local_name(&id.name)).unwrap_or_default())
        .collect();
    while pattern.last().is_some_and(String::is_empty) {
        pattern.pop();
    }
    // T2.2 (R6.4): see the matching note at `EffectLet`.
    cx.emitted_await = true;
    let hoisted = parts.iter().any(|part| !part.pre.is_empty());
    body.push(stmt_item(par_node(parts, &pattern, hoisted)));
}

/// One `par` binding: its hoisted statements, value, annotation, and whether
/// lowering it awaited.
struct ParPart<'a> {
    pre: Pre,
    value: bynk_ts::TsExpr,
    annot: Option<&'a bynk_syntax::ast::TypeRef>,
    asynchronous: bool,
}

/// `par`'s join as a statement node: `const [a, b] = await __bynkSettleAll([…]);`
/// over thunk arrows (an `await …;` with no binding when the pattern is empty). The array is one
/// item per line when any part hoisted, in the printer's own layout (the old text indented items
/// by one column, an odd offset that is normalised here: 1A.14).
fn par_node(parts: Vec<ParPart>, pattern: &[String], hoisted: bool) -> bynk_ts::TsStmt {
    let mut items = Vec::with_capacity(parts.len());
    for part in parts {
        let value = part.value;
        let return_type = part.annot.map(|a| {
            bynk_ts::TsType::named_with_args(
                "globalThis.Promise",
                vec![ts_type_ref_to_ts_type(a, None)],
            )
        });
        let arrow_body = if part.pre.is_empty() {
            bynk_ts::TsArrowBody::Expr(Box::new(value))
        } else {
            let mut stmts = part.pre.ts_stmts();
            stmts.push(bynk_ts::TsStmt::return_stmt(Some(value), None));
            bynk_ts::TsArrowBody::Multiline(stmts)
        };
        items.push(bynk_ts::TsExpr::Arrow {
            params: Vec::new(),
            is_async: part.asynchronous,
            generics: Vec::new(),
            return_type,
            body: Box::new(arrow_body),
        });
    }
    let join = bynk_ts::TsExpr::Await(Box::new(bynk_ts::TsExpr::Call {
        callee: Box::new(bynk_ts::TsExpr::Ident("__bynkSettleAll".to_string())),
        args: vec![if hoisted {
            bynk_ts::TsExpr::LinesArray(items)
        } else {
            bynk_ts::TsExpr::array(items)
        }],
    }));
    if pattern.is_empty() {
        bynk_ts::TsStmt::expr_stmt(join, None)
    } else {
        bynk_ts::TsStmt::const_stmt(
            bynk_ts::TsBindingName::ArrayPattern(pattern.to_vec()),
            None,
            join,
            None,
        )
    }
}
