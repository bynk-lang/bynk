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
    if let ExprKind::Paren(inner) = &expr.kind {
        return wire(inner, store_map, pre, cx);
    }
    if let Some(structured) = structured(expr, store_map, pre, cx) {
        return structured;
    }
    // A scalar literal, or a negated one.
    pre.lower_node(expr, cx)
}

/// The stored form of an expression that is not a scalar, or `None` for a scalar.
fn structured(expr: &Expr, store_map: bool, pre: &mut Pre, cx: &mut LowerCtx) -> Option<TsExpr> {
    if matches!(expr.kind, ExprKind::None) {
        return Some(tagged("None", Vec::new()));
    }
    if let ExprKind::Some(v) = &expr.kind {
        return Some(tagged(
            "Some",
            vec![("value".to_string(), wire(v, false, pre, cx))],
        ));
    }
    if let ExprKind::Ok(v) = &expr.kind {
        return Some(tagged(
            "Ok",
            vec![("value".to_string(), wire(v, false, pre, cx))],
        ));
    }
    if let ExprKind::Err(v) = &expr.kind {
        return Some(tagged(
            "Err",
            vec![("error".to_string(), wire(v, false, pre, cx))],
        ));
    }
    if let ExprKind::ListLit(items, ..) = &expr.kind {
        return Some(array(items, pre, cx));
    }
    if let ExprKind::AnonRecord { fields, .. } = &expr.kind {
        return Some(TsExpr::object(field_entries(fields, pre, cx)));
    }
    if let ExprKind::Ident(id) = &expr.kind {
        return Some(variant(expr, &id.name, Vec::new(), cx));
    }
    if let ExprKind::RecordConstruction {
        type_name, fields, ..
    } = &expr.kind
    {
        let payload = field_entries(fields, pre, cx);
        return Some(variant(expr, &type_name.name, payload, cx));
    }
    if let ExprKind::MethodCall { receiver, args, .. } = &expr.kind {
        return Some(collection(receiver, args, store_map, pre, cx));
    }
    None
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
fn variant(expr: &Expr, name: &str, payload: Vec<(String, TsExpr)>, cx: &mut LowerCtx) -> TsExpr {
    // The checker records the sum's discriminator on a variant it read against a type. A build that read no
    // lock and holds no declaration of the field leaves it unrecorded: the default key then.
    let key = match cx.commons().callees.get(&expr.id) {
        Some(Callee::SeedVariant {
            discriminator: Some(d),
        }) => d.clone(),
        _ => "kind".to_string(),
    };
    let mut entries = vec![(key, str_lit(name))];
    entries.extend(payload);
    TsExpr::object(entries)
}

/// `List.empty()`, `Set.empty()`, `Map.empty()`, `Set.of([…])`, `Map.of([{ key, value }, …])`.
fn collection(
    receiver: &Expr,
    args: &[Expr],
    store_map: bool,
    pre: &mut Pre,
    cx: &mut LowerCtx,
) -> TsExpr {
    let ExprKind::Ident(kind) = &receiver.kind else {
        unreachable!("the checker admits `List`, `Set` and `Map` constructors only");
    };
    let items: &[Expr] = match args {
        [list] => {
            let ExprKind::ListLit(items, ..) = &list.kind else {
                unreachable!("the checker admits a list literal here");
            };
            items
        }
        _ => &[],
    };
    if kind.name != "Map" {
        return array(items, pre, cx);
    }
    // A map's entries are `{ key: k, value: v }` records.
    let entries: Vec<(&Expr, &Expr)> =
        items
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
                let mut k = k;
                while let ExprKind::Paren(inner) = &k.kind {
                    k = inner;
                }
                let ExprKind::StrLit(key, ..) = &k.kind else {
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
