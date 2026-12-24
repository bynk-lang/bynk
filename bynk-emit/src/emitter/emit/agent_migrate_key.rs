//! #5600: how a `migrate from N` step reads an old `store Map`'s non-scalar key. The entry is stored
//! under the key's canonical encoding, which the runtime's `storeKeyWire` reads back by the shape
//! built here: where the key's type holds a `Decimal` or a `Bytes`, whose encodings look like any
//! other string.

use crate::emitter::RuntimeUse;
use crate::emitter::serialisation::{self, inner_ts_name};
use crate::ts_build::{arrow, call, ident, str_lit};
use bynk_check::wire::{record_inst_fields, sum_inst_variants};
use bynk_syntax::ast::{BaseType, TypeBody, TypeDecl, TypeRef};
use bynk_ts::TsExpr;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// `__bynkStoreKeyWire(<enc>, <shape>, <types>, (__key) => <serialise __key>)`: the wire form
/// of the key of type `k` stored as `enc`.
pub(super) fn stored_key_wire(
    k: &TypeRef,
    enc: TsExpr,
    types: &HashMap<String, Arc<TypeDecl>>,
    ru: &RuntimeUse,
) -> TsExpr {
    let mut named = BTreeMap::new();
    let shape = key_shape(k, types, &mut named);
    let table = named
        .into_iter()
        .map(|(name, shape)| (name, shape.unwrap_or_else(plain)))
        .collect();
    call(
        ident("__bynkStoreKeyWire"),
        vec![
            enc,
            shape,
            TsExpr::object(table),
            arrow(
                vec![bynk_ts::TsParam::new("__key", None)],
                serialisation::serialise_expr(k, &ident("__key"), ru),
            ),
        ],
    )
}

fn plain() -> TsExpr {
    str_lit("v")
}

/// The named types met, by codec name: `None` while a type's own shape is being built, so a
/// recursive type meets itself as a reference and the walk ends.
type Named = BTreeMap<String, Option<TsExpr>>;

fn key_shape(t: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>, named: &mut Named) -> TsExpr {
    let one = |key: &str, shape: TsExpr| TsExpr::object(vec![(key.to_string(), shape)]);
    match t {
        TypeRef::Base(b, _) => base_shape(*b),
        TypeRef::List(a, _) => one("l", key_shape(a, types, named)),
        TypeRef::Option(a, _) => {
            let value = one("value", key_shape(a, types, named));
            one("t", one("Some", value))
        }
        TypeRef::Named(id) => named_shape(t, &id.name, &[], types, named),
        TypeRef::App { name, args, .. } => named_shape(t, &name.name, args, types, named),
        // Not `Key`, so no store `Map` is keyed by one (`bynk.store.unkeyable_key`).
        TypeRef::Result(..)
        | TypeRef::Effect(..)
        | TypeRef::HttpResult(..)
        | TypeRef::QueueResult(_)
        | TypeRef::Asset(_)
        | TypeRef::RequestHeaders(_)
        | TypeRef::RequestQuery(_)
        | TypeRef::RequestCookies(_)
        | TypeRef::TokenClaims(_)
        | TypeRef::BoundaryRejection(_)
        | TypeRef::Map(..)
        | TypeRef::Set(..)
        | TypeRef::Query(..)
        | TypeRef::Stream(..)
        | TypeRef::Connection(..)
        | TypeRef::History(..)
        | TypeRef::ValidationError(_)
        | TypeRef::DecodeError(_)
        | TypeRef::Unit(_)
        | TypeRef::Fn(..) => plain(),
    }
}

fn base_shape(b: BaseType) -> TsExpr {
    match b {
        BaseType::Decimal => str_lit("d"),
        BaseType::Bytes => str_lit("b"),
        BaseType::Int
        | BaseType::Float
        | BaseType::Bool
        | BaseType::String
        | BaseType::Duration
        | BaseType::Instant => plain(),
    }
}

/// A named type's shape: its base's or its collection's, or a reference to its row in the table.
fn named_shape(
    t: &TypeRef,
    name: &str,
    args: &[TypeRef],
    types: &HashMap<String, Arc<TypeDecl>>,
    named: &mut Named,
) -> TsExpr {
    let Some(decl) = types.get(name) else {
        return plain();
    };
    match &decl.body {
        TypeBody::Refined { base, .. } | TypeBody::Opaque { base, .. } => return base_shape(*base),
        TypeBody::RefinedCollection { shape, .. } => return key_shape(shape, types, named),
        TypeBody::Record(_) | TypeBody::Sum(_) => {}
    }
    let row = inner_ts_name(t);
    if !named.contains_key(&row) {
        named.insert(row.clone(), None);
        let mut fields = |fs: Vec<(String, TypeRef)>| {
            TsExpr::object(
                fs.into_iter()
                    .map(|(f, t)| (f, key_shape(&t, types, named)))
                    .collect(),
            )
        };
        let shape = if let Some(fs) = record_inst_fields(name, args, types) {
            TsExpr::object(vec![("f".to_string(), fields(fs))])
        } else {
            let variants = sum_inst_variants(name, args, types).unwrap_or_default();
            let rows = variants.into_iter().map(|(v, p)| (v, fields(p))).collect();
            TsExpr::object(vec![("t".to_string(), TsExpr::object(rows))])
        };
        named.insert(row.clone(), Some(shape));
    }
    TsExpr::object(vec![("n".to_string(), str_lit(row))])
}
