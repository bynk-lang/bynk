//! #5157: checking `seed <instance> at <N> { <field>: <value>, … }`.
//!
//! The record is what a build at schema version `N` wrote, so it is checked against the lock's
//! snapshot of that version, not against the agent as it is now: the version must be one the lock
//! holds (`bynk.test.seed_unknown_version`), each field one the snapshot has
//! (`bynk.test.seed_unknown_field`) and written once (`bynk.resolve.duplicate_field_init`), every
//! field a seed can write written (`bynk.test.seed_missing_field`), and each value of the stored
//! type. A lock that was read but holds no history of the agent is `bynk.test.seed_needs_lock`.
//!
//! A build that did not read a lock at all (an editor session, `bynk lock`) has no snapshot to check
//! against and does not pretend to: the values are typed against the agent as it is declared now, and
//! the version and the field names are left for a build that reads the lock.
//!
//! A typed seed writes `Cell` and `Map` fields (`bynk.test.seed_unsupported_kind` for the rest). The
//! value of each is checked against the structural type the lock records for the field
//! (`seed_wire.rs`): a literal of that type, so a record, a sum variant, an `Option`, a list or a map
//! is written as its stored JSON would be, not as a value of a declared type. A leaf with no literal
//! (`Duration`, `Instant`, `Bytes`, `Decimal`, `()`) is `bynk.test.seed_unsupported_type`, as is a
//! `Cell` holding a `Set` itself and an agent whose current declaration reaches a wire name the lock
//! cannot write unescaped (`struct_ty`'s module doc). Only the structural type is checked: a
//! refinement on the stored type is not, so a seed can write a value the real type would refuse, and
//! the first load then faults as it would for such a record.

use std::collections::HashMap;

use bynk_project::schema_registry::{AgentShape, StoreShape};

use super::seed::Target;
use super::*;
use crate::struct_ty::StructTy;

/// Check a typed seed's version and fields against the lock's snapshot.
pub(super) fn check_typed_seed(
    s: &SeedStmt,
    version: &Expr,
    fields: &[FieldInit],
    target: Option<&Target>,
    ctx: &mut Ctx,
) {
    let Some(target) = target else {
        // The instance named no agent, which is reported already; the values are left untyped.
        return;
    };
    if target.locks.is_none() {
        check_without_lock(fields, target, ctx);
        return;
    }
    if let Some(which) = super::seed_wire::ambiguous_wire_name(&target.agent, &target.types) {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_unsupported_type",
                s.keyword,
                format!(
                    "a typed `seed` cannot write `{}`: {which} holds a character the lock cannot write unescaped",
                    target.agent.name.name
                ),
            )
            .with_note("the lock's type strings would read back as another shape; seed the whole record with `raw`"),
        );
        return;
    }
    let Some(shape) = snapshot_of(s, version, target, ctx) else {
        // The values are left untyped: with no snapshot to type them against, a `Map.empty()` among
        // them would add an inference error to the one already reported.
        return;
    };
    let mut written: HashMap<&str, Span> = HashMap::new();
    for field in fields {
        let Some(value) = &field.value else { continue };
        let name = field.name.name.as_str();
        let Some(stored) = shape.fields.iter().find(|f| f.name == name) else {
            let have: Vec<&str> = shape.fields.iter().map(|f| f.name.as_str()).collect();
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_unknown_field",
                    field.name.span,
                    format!(
                        "version {} of the agent stored no field `{name}`",
                        shape.version
                    ),
                )
                .with_note(format!(
                    "the fields version {} stored are: {}",
                    shape.version,
                    have.join(", ")
                )),
            );
            continue;
        };
        if let Some(prev) = written.get(name) {
            ctx.errors.push(
                CompileError::new(
                    "bynk.resolve.duplicate_field_init",
                    field.name.span,
                    format!("field `{name}` is initialised more than once"),
                )
                .with_label(*prev, "previously initialised here"),
            );
            continue;
        }
        written.insert(name, field.name.span);
        check_field_value(stored, value, ctx);
    }
    let step_reads = migrate_reads(target, shape.version);
    for stored in &shape.fields {
        if written.contains_key(stored.name.as_str()) {
            continue;
        }
        if writable(stored) {
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_missing_field",
                    s.keyword,
                    format!(
                        "the seed does not write the field `{}` version {} stored",
                        stored.name, shape.version
                    ),
                )
                .with_note(format!(
                    "a typed seed writes every field of the version; add `{}: <value>`",
                    stored.name
                )),
            );
        } else if let Some(why) = step_reads.get(stored.name.as_str()) {
            // A field a typed seed cannot write starts from its default when the instance loads. A
            // `migrate` step decodes the old record before that default is merged in, so a field the
            // step reads must be in the record, and the seed cannot write it.
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_unsupported_type",
                    s.keyword,
                    format!(
                        "a typed `seed` cannot write `{}`, which the `migrate from {}` step reads{why}",
                        stored.name, shape.version
                    ),
                )
                .with_note("seed the whole record with `raw` instead"),
            );
        }
    }
}

/// A seed in a build that read no lock: each value is typed against the agent as it is declared now,
/// so a correct seed raises nothing, and a field this version of the agent does not declare is typed
/// as written. The version and the field names are checked by a build that reads the lock.
fn check_without_lock(fields: &[FieldInit], target: &Target, ctx: &mut Ctx) {
    let tys = ctx.tys;
    for field in fields {
        let Some(value) = &field.value else { continue };
        let declared = target
            .agent
            .store_fields
            .iter()
            .find(|f| f.name.name == field.name.name);
        let expected = declared.and_then(|f| {
            let arg = |i: usize| {
                f.kind
                    .args
                    .get(i)
                    .and_then(|a| resolve_type_ref(a, &target.types, tys))
            };
            match f.kind.head.name.as_str() {
                "Cell" => arg(0),
                "Map" => Some(tys.intern(Ty::Map(arg(0)?, arg(1)?))),
                _ => None,
            }
        });
        let _ = type_of(value, expected, ctx);
    }
}

/// The fields the `migrate` step that reads version `version` decodes from the old record, each with
/// why leaving it out would fault: the old type declares it and it has no zero value, which the load
/// would otherwise merge in only after the step has read it.
fn migrate_reads(target: &Target, version: i64) -> HashMap<String, String> {
    let mut out = HashMap::new();
    // The step a stored version loads through is the nearest one at or above it.
    let Some(step) = target
        .agent
        .migrations
        .iter()
        .filter(|m| m.from >= version)
        .min_by_key(|m| m.from)
    else {
        return out;
    };
    let Some(TypeRef::Named(old)) = step.old.as_ref().map(|o| &o.type_ref) else {
        return out;
    };
    let Some(decl) = target.types.get(&old.name) else {
        return out;
    };
    let TypeBody::Record(record) = &decl.body else {
        return out;
    };
    for field in &record.fields {
        if !super::refinements::is_zeroable(
            &field.type_ref,
            field.refinement.as_ref(),
            &target.types,
        ) {
            out.insert(
                field.name.name.clone(),
                format!(
                    ", and `{}` has no zero value to fall back on",
                    field.name.name
                ),
            );
        }
    }
    out
}

/// The lock's snapshot the seed names, or `None` after reporting why there is none.
fn snapshot_of<'a>(
    s: &SeedStmt,
    version: &Expr,
    target: &'a Target,
    ctx: &mut Ctx,
) -> Option<&'a AgentShape> {
    let class = &target.agent.name.name;
    let Some(entry) = target.locks.as_ref().and_then(|l| l.get(class)) else {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_needs_lock",
                s.instance.span,
                format!("a typed `seed` is checked against the schema lock, which holds no history of `{class}`"),
            )
            .with_note("the lock was read but does not record this agent; seed the record as JSON with `raw`"),
        );
        return None;
    };
    let ExprKind::IntLit { value, .. } = &version.kind else {
        // The parser admits only an integer literal here.
        return None;
    };
    let wanted = Some(*value);
    let found = entry
        .shapes
        .iter()
        .find(|shape| Some(shape.version) == wanted);
    if found.is_none() {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_unknown_version",
                version.span,
                format!("the lock holds no version {value} of `{class}`"),
            )
            .with_note(format!(
                "versions {} to {} are recorded; a version below {} has been dropped, and none above {} has been built",
                entry.floor, entry.version, entry.floor, entry.version
            )),
        );
    }
    found
}

/// Whether a seed can write a field of this kind: `Cell` and `Map` in this increment.
fn supported_kind(stored: &StoreShape) -> bool {
    matches!(stored.kind.as_str(), "Cell" | "Map")
}

/// A stored field's type as the lock records it, read structurally: a `Cell`'s `ty` is one type, a
/// `store Map`'s is `K, V`, whose keys are text.
fn stored_struct(stored: &StoreShape) -> Result<StructTy, String> {
    let unread = |e: crate::struct_ty::StructTyError| {
        format!("the lock's type `{}` cannot be read: {e}", stored.ty)
    };
    match stored.kind.as_str() {
        "Cell" => match crate::struct_ty::parse(&stored.ty).map_err(unread)? {
            // A `Cell` holding a set keeps it as a native `Set`, which JSON cannot write; a set inside a
            // record or a list is stored as an array, which can be.
            StructTy::Set(_) => Err("a `Cell` holding a `Set` is stored as a native set, which a seed's JSON cannot write".to_string()),
            ty => Ok(ty),
        },
        "Map" => match crate::struct_ty::parse_list(&stored.ty).map_err(unread)?.as_slice() {
            [k @ StructTy::Base(BaseType::String), v] => {
                Ok(StructTy::Map(Box::new(k.clone()), Box::new(v.clone())))
            }
            _ => Err(format!(
                "its type `Map[{}]` has a key that is not a `String`",
                stored.ty
            )),
        },
        _ => Err(format!("its type is `{}`", stored.ty)),
    }
}

/// Whether a typed seed can write the field: a kind it writes, of a type every leaf of which has a
/// literal.
fn writable(stored: &StoreShape) -> bool {
    supported_kind(stored)
        && stored_struct(stored).is_ok_and(|t| super::seed_wire::unsupported_leaf(&t).is_none())
}

/// Whether the expression is a literal of some type other than a map.
fn is_non_map_literal(value: &Expr) -> bool {
    matches!(
        value.kind,
        ExprKind::StrLit(_)
            | ExprKind::IntLit { .. }
            | ExprKind::FloatLit { .. }
            | ExprKind::BoolLit(_)
            | ExprKind::ListLit(..)
            | ExprKind::AnonRecord { .. }
            | ExprKind::None
            | ExprKind::Some(_)
            | ExprKind::Ok(_)
            | ExprKind::Err(_)
            | ExprKind::UnitLit
    )
}

/// Check one written field's value against the stored field.
fn check_field_value(stored: &StoreShape, value: &Expr, ctx: &mut Ctx) {
    let name = &stored.name;
    if !supported_kind(stored) {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_unsupported_kind",
                value.span,
                format!("`{name}` is a `{}` field, which a typed `seed` cannot write yet", stored.kind),
            )
            .with_note("a typed seed writes `Cell` and `Map` fields; leave this one out, and it starts empty, or seed the whole record with `raw`"),
        );
        return;
    }
    let unsupported = |why: String, ctx: &mut Ctx| {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_unsupported_type",
                value.span,
                format!("a typed `seed` cannot write `{name}`: {why}"),
            )
            .with_note("leave the field out and it starts from its default, or seed the whole record with `raw`"),
        );
    };
    let ty = match stored_struct(stored) {
        Ok(t) => t,
        Err(why) => return unsupported(why, ctx),
    };
    if let Some(leaf) = super::seed_wire::unsupported_leaf(&ty) {
        return unsupported(format!("it holds {leaf}"), ctx);
    }
    if stored.kind == "Map" {
        ctx.callees.insert(value.id, Callee::SeedStoreMap);
        if is_non_map_literal(value) {
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_kind_mismatch",
                    value.span,
                    format!("`{name}` is a `Map` field, but this value is not a map"),
                )
                .with_note("write a `Map`, for example `Map.empty()` or `Map.of([{ key: \"a\", value: 1 }])`"),
            );
            return;
        }
    }
    super::seed_wire::check_value(value, &ty, ctx);
}
