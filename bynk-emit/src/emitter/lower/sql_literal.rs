//! Typed SQL (the sql-prefix track): `sql"…"` as TypeScript.
//!
//! A `Sql` is a frozen `{chunks, holes}` object (`runtime/src/sql.ts`): the literal text between
//! the holes, and each hole's value tagged with the kind the checker chose and recorded as
//! `Callee::SqlLit`. It is read out only at a consuming call, where `__bynkSqlLower` writes the
//! statement for the backend. The TypeScript type of `Sql` is an opaque `string`, so the object
//! stands behind a cast, as `Html` does.

use bynk_check::checker::Callee;
use bynk_check::checker::sql_literal::{Backend, SqlHole};
use bynk_syntax::ast::{Expr, InterpPart};
use bynk_ts::{TsExpr, TsType};

use super::super::lower_ctx::LowerCtx;
use super::{Lowered, Pre};
use crate::ts_build::{bool_lit, call, ident, str_lit};

/// The runtime kind a hole of this type is tagged with.
fn kind(hole: &SqlHole) -> &'static str {
    match hole {
        SqlHole::Text => "text",
        SqlHole::Integer => "int",
        SqlHole::Real => "real",
        SqlHole::Boolean => "bool",
        SqlHole::Numeric => "decimal",
        SqlHole::Timestamp => "instant",
        SqlHole::Blob => "bytes",
        SqlHole::Value(_) => "explicit",
        SqlHole::Optional(inner) => kind(inner),
    }
}

/// `q.asD1()`, `q.asPostgres()` or `q.asMySql()`: the statement record for that backend, its text
/// numbered as the backend does and its bound values of the backend's family.
pub(super) fn as_statement(q: TsExpr, backend: Backend) -> TsExpr {
    call(ident("__bynkSqlLower"), vec![q, str_lit(backend.tag())])
}

/// Lower the `sql"…"` literal `e`.
pub(super) fn lower_sql_lit(e: &Expr, parts: &[InterpPart], cx: &mut LowerCtx) -> Lowered {
    let kinds = match cx.commons().callees.get(&e.id) {
        Some(Callee::SqlLit(k)) => k.clone(),
        _ => panic!("bynk internal error: a `sql\"…\"` literal reached emission unchecked"),
    };
    let mut pre = Pre::new();
    let mut chunks: Vec<String> = vec![String::new()];
    let mut holes: Vec<TsExpr> = Vec::new();
    let mut kinds = kinds.iter();
    for part in parts {
        match part {
            InterpPart::Chunk(text) => {
                if let Some(last) = chunks.last_mut() {
                    last.push_str(text);
                }
            }
            InterpPart::Hole(hole) => {
                let k = kinds
                    .next()
                    .expect("bynk internal error: a `sql` hole has no kind");
                let value = pre.lower_node(hole, cx);
                let mut entries = vec![
                    ("kind".to_string(), str_lit(kind(k))),
                    ("value".to_string(), value),
                ];
                if matches!(k, SqlHole::Optional(_)) {
                    entries.push(("opt".to_string(), bool_lit(true)));
                }
                holes.push(TsExpr::object(entries));
                chunks.push(String::new());
            }
        }
    }
    let chunks = TsExpr::Array {
        items: chunks.into_iter().map(str_lit).collect(),
        multiline: false,
    };
    let holes = TsExpr::Array {
        items: holes,
        multiline: false,
    };
    let built = call(ident("__bynkSql"), vec![chunks, holes]);
    pre.finish(TsExpr::As {
        expr: Box::new(TsExpr::As {
            expr: Box::new(built),
            ty: TsType::named("unknown"),
        }),
        ty: TsType::named("Sql"),
    })
}
