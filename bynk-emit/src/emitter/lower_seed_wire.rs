//! #5191: lowering the value of a typed `seed` field to the JSON the agent's storage holds.
//!
//! The checker read each value against the lock's structural type (`checker/seed_wire.rs`), so what
//! reaches here is a literal of that type, and the stored shape follows from the syntax alone: a
//! record is an object, an `Option`/`Result` is tagged `{ kind: … }`, a list or set is an array, a
//! `Cell`'s map an array of `[key, value]` pairs and a `store Map` an object keyed by the key text, and
//! a sum variant an object tagged under its discriminator (the checker recorded which, as
//! `Callee::SeedVariant`). A scalar lowers as it does anywhere else.

use bynk_check::checker::Callee;
use bynk_syntax::ast::{Expr, ExprKind};
use bynk_ts::TsExpr;

use crate::ts_build::str_lit;

use super::lower::Pre;
use super::lower_ctx::LowerCtx;

/// The stored JSON value (as a JS value `JSON.stringify` writes) of one seeded field.
pub(super) fn lower_wire(expr: &Expr, pre: &mut Pre, cx: &mut LowerCtx) -> TsExpr {
    let store_map = matches!(
        cx.commons().callees.get(&expr.id),
        Some(Callee::SeedStoreMap)
    );
    wire(expr, store_map, pre, cx)
}

fn wire(expr: &Expr, store_map: bool, pre: &mut Pre, cx: &mut LowerCtx) -> TsExpr {
    match &expr.kind {
        ExprKind::Paren(inner) => wire(inner, store_map, pre, cx),
        ExprKind::None => tagged("None", Vec::new()),
        ExprKind::Some(v) => tagged("Some", vec![("value".to_string(), wire(v, false, pre, cx))]),
        ExprKind::Ok(v) => tagged("Ok", vec![("value".to_string(), wire(v, false, pre, cx))]),
        ExprKind::Err(v) => tagged("Err", vec![("error".to_string(), wire(v, false, pre, cx))]),
        ExprKind::ListLit(items, ..) => array(items, pre, cx),
        ExprKind::AnonRecord { fields, .. } => TsExpr::object(field_entries(fields, pre, cx)),
        ExprKind::Ident(id) => variant(expr, &id.name, Vec::new(), cx),
        ExprKind::RecordConstruction {
            type_name, fields, ..
        } => {
            let payload = field_entries(fields, pre, cx);
            variant(expr, &type_name.name, payload, cx)
        }
        ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } => collection(receiver, &method.name, args, store_map, pre, cx),
        // A scalar literal, or a negated one.
        _ => pre.lower_node(expr, cx),
    }
}

fn field_entries(
    fields: &[bynk_syntax::ast::FieldInit],
    pre: &mut Pre,
    cx: &mut LowerCtx,
) -> Vec<(String, TsExpr)> {
    fields
        .iter()
        .filter_map(|f| {
            let value = f.value.as_ref()?;
            Some((f.name.name.clone(), wire(value, false, pre, cx)))
        })
        .collect()
}

fn array(items: &[Expr], pre: &mut Pre, cx: &mut LowerCtx) -> TsExpr {
    TsExpr::Array {
        items: items.iter().map(|i| wire(i, false, pre, cx)).collect(),
        multiline: false,
    }
}

/// `{ kind: "<tag>", … }`, the stored form of `Option` and `Result`.
fn tagged(tag: &str, rest: Vec<(String, TsExpr)>) -> TsExpr {
    let mut entries = vec![("kind".to_string(), str_lit(tag))];
    entries.extend(rest);
    TsExpr::object(entries)
}

/// A sum variant: tagged under the sum's discriminator with the variant's wire name.
fn variant(
    expr: &Expr,
    name: &str,
    payload: Vec<(String, TsExpr)>,
    cx: &mut LowerCtx,
) -> TsExpr {
    let key = match cx.commons().callees.get(&expr.id) {
        Some(Callee::SeedVariant { discriminator }) => {
            discriminator.clone().unwrap_or_else(|| "kind".to_string())
        }
        _ => unreachable!("the checker records a seeded variant's discriminator"),
    };
    let mut entries = vec![(key, str_lit(name))];
    entries.extend(payload);
    TsExpr::object(entries)
}

/// `List.empty()`, `Set.empty()`, `Map.empty()`, `Set.of([…])`, `Map.of([{ key, value }, …])`.
fn collection(
    receiver: &Expr,
    method: &str,
    args: &[Expr],
    store_map: bool,
    pre: &mut Pre,
    cx: &mut LowerCtx,
) -> TsExpr {
    let ExprKind::Ident(kind) = &receiver.kind else {
        unreachable!("the checker admits `List`, `Set` and `Map` constructors only");
    };
    let items: &[Expr] = match args {
        [list] => match &list.kind {
            ExprKind::ListLit(items, ..) => items,
            _ => unreachable!("the checker admits a list literal here"),
        },
        _ => &[],
    };
    if kind.name != "Map" {
        let _ = method;
        return array(items, pre, cx);
    }
    // A map's entries are `{ key: k, value: v }` records.
    let entries: Vec<(&Expr, &Expr)> = items
        .iter()
        .map(|entry| {
            let (ExprKind::AnonRecord { fields, .. }
            | ExprKind::RecordConstruction { fields, .. }) = &entry.kind
            else {
                unreachable!("the checker admits a `{{ key, value }}` entry here");
            };
            let part = |name: &str| {
                fields
                    .iter()
                    .find(|f| f.name.name == name)
                    .and_then(|f| f.value.as_ref())
                    .unwrap_or_else(|| unreachable!("the checker requires `{name}`"))
            };
            (part("key"), part("value"))
        })
        .collect();
    if store_map {
        // An object keyed by the key's text; the checker admits string literal keys here.
        let props = entries
            .into_iter()
            .map(|(k, v)| {
                let ExprKind::StrLit(key) = &k.kind else {
                    unreachable!("the checker admits a string literal key here");
                };
                (key.clone(), wire(v, false, pre, cx))
            })
            .collect();
        TsExpr::object(props)
    } else {
        let pairs = entries
            .into_iter()
            .map(|(k, v)| TsExpr::Array {
                items: vec![wire(k, false, pre, cx), wire(v, false, pre, cx)],
                multiline: false,
            })
            .collect();
        TsExpr::Array {
            items: pairs,
            multiline: false,
        }
    }
}
