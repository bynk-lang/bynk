//! The printer's tests, one file per concern. All but `source_map` mirror the printer module of
//! the same name. The builders that more than one file uses are here.

mod compact;
mod decl;
mod expr;
mod multiline;
mod precedence;
mod source_map;
mod stmt;
mod types;

use crate::program::{
    TsArrowBody, TsBinaryOp, TsBindingName, TsDecl, TsExpr, TsLit, TsParam, TsStmt, TsSwitchCase,
    TsType,
};
use bynk_syntax::span::Span;

/// `(a) => { <stmts> }` with a braced `if` first, a `const` and a `return`: the shape of the ICU
/// `select` arm. A body none of the compact forms holds on one line.
fn flat_probe_body() -> Vec<TsStmt> {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    vec![
        TsStmt::if_stmt(
            id("c"),
            TsStmt::block(
                vec![TsStmt::return_stmt(
                    Some(TsExpr::Lit(TsLit::Str("x".to_string()))),
                    None,
                )],
                None,
            ),
            None,
        ),
        TsStmt::const_stmt(
            TsBindingName::Ident("t".to_string()),
            Some(TsType::named("string")),
            id("a"),
            None,
        ),
        TsStmt::return_stmt(Some(id("t")), None),
    ]
}

fn arrow_over(body: TsArrowBody) -> TsExpr {
    TsExpr::Arrow {
        params: vec![TsParam::new("a".to_string(), None)],
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(body),
    }
}

fn id(name: &str) -> TsExpr {
    TsExpr::Ident(name.to_string())
}

fn sp(start: usize) -> Option<Span> {
    Some(Span::new(start, start + 1))
}

/// Each reported offset is the start of the statement's own line, before
/// its indentation.
fn line_at(text: &str, offset: usize) -> &str {
    text[offset..].lines().next().expect("a line")
}

fn multiline_arrow(is_async: bool, stmts: Vec<TsStmt>) -> TsExpr {
    TsExpr::Arrow {
        params: Vec::new(),
        is_async,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Multiline(stmts)),
    }
}

fn iife(arrow: TsExpr) -> TsExpr {
    TsExpr::Call {
        callee: Box::new(TsExpr::Paren(Box::new(arrow))),
        args: Vec::new(),
    }
}

fn case(labels: Vec<TsExpr>, body: Vec<TsStmt>, span: Option<Span>) -> TsSwitchCase {
    let default = labels.is_empty();
    TsSwitchCase {
        labels,
        body,
        default_braced: default,
        case_braced: true,
        span,
    }
}

fn lit(s: &str) -> TsExpr {
    TsExpr::Lit(TsLit::Str(s.to_string()))
}

fn function(body: Vec<TsStmt>) -> TsDecl {
    TsDecl::Function {
        name: "f".to_string(),
        generics: Vec::new(),
        params: Vec::new(),
        return_type: None,
        body,
        is_async: false,
        inline: false,
    }
}

fn num(n: &str) -> TsExpr {
    TsExpr::Lit(TsLit::Num(n.to_string()))
}

fn lt(a: TsExpr, b: TsExpr) -> TsExpr {
    TsExpr::Binary {
        op: TsBinaryOp::LessThan,
        left: Box::new(a),
        right: Box::new(b),
    }
}
