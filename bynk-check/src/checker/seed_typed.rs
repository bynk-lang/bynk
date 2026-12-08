//! #5157: checking `seed <instance> at <N> { <field>: <value>, … }`.
//!
//! The record is what a build at schema version `N` wrote, so it is checked against the lock's
//! snapshot of that version, not against the agent as it is now: the version must be one the lock
//! holds (`bynk.test.seed_unknown_version`), each field one the snapshot has
//! (`bynk.test.seed_unknown_field`), every field a seed can write written
//! (`bynk.test.seed_missing_field`), and each value of the stored type. A build with no lock has no
//! snapshot to check against (`bynk.test.seed_needs_lock`).
//!
//! The first increment seeds `Cell` and `Map` fields (`bynk.test.seed_unsupported_kind` for the
//! rest), of a base value type: `String`, `Int`, `Float` or `Bool`, with `String` keys
//! (`bynk.test.seed_unsupported_type`). The snapshot's structural type string names no type a case
//! could write a literal of, so a richer value waits on a way to name an old record shape.

use std::collections::HashSet;

use bynk_project::schema_registry::{AgentShape, StoreShape};

use super::seed::Target;
use super::*;

/// Check a typed seed's version and fields against the lock's snapshot.
pub(super) fn check_typed_seed(
    s: &SeedStmt,
    version: &Expr,
    fields: &[FieldInit],
    target: Option<&Target>,
    ctx: &mut Ctx,
) {
    let Some(shape) = snapshot_of(s, version, target, ctx) else {
        // The values are left untyped: with no snapshot to type them against, a `Map.empty()` among
        // them would add an inference error to the one already reported.
        return;
    };
    let mut written: HashSet<&str> = HashSet::new();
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
        if !written.insert(name) {
            ctx.errors.push(CompileError::new(
                "bynk.test.seed_unknown_field",
                field.name.span,
                format!("the field `{name}` is written twice"),
            ));
            continue;
        }
        check_field_value(stored, value, ctx);
    }
    for stored in &shape.fields {
        // A field a typed seed cannot write starts from its default, so leaving it out is not missing.
        if written.contains(stored.name.as_str())
            || !supported_kind(stored)
            || stored_type(stored, ctx).is_err()
        {
            continue;
        }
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
    }
}

/// The lock's snapshot the seed names, or `None` after reporting why there is none.
fn snapshot_of<'a>(
    s: &SeedStmt,
    version: &Expr,
    target: Option<&'a Target>,
    ctx: &mut Ctx,
) -> Option<&'a AgentShape> {
    let target = target?;
    let class = &target.agent.name.name;
    let Some(entry) = target.locks.as_ref().and_then(|l| l.get(class)) else {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_needs_lock",
                s.instance.span,
                format!("a typed `seed` is checked against `bynk.schema.lock`, which holds no history of `{class}`"),
            )
            .with_note("build the project to write the lock, or seed the record as JSON with `raw`"),
        );
        return None;
    };
    let ExprKind::IntLit { value, .. } = &version.kind else {
        ctx.errors.push(CompileError::new(
            "bynk.test.seed_unknown_version",
            version.span,
            "the version of a typed `seed` is an integer literal",
        ));
        return None;
    };
    let wanted = i64::try_from(*value).ok();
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

/// The base type a snapshot's structural rendering names, if it names one.
fn base_of(rendering: &str) -> Option<BaseType> {
    match rendering.trim() {
        "String" => Some(BaseType::String),
        "Int" => Some(BaseType::Int),
        "Float" => Some(BaseType::Float),
        "Bool" => Some(BaseType::Bool),
        _ => None,
    }
}

/// The type a stored field's value has in a case, or why the first increment cannot seed it.
fn stored_type(stored: &StoreShape, ctx: &Ctx) -> Result<TyId, String> {
    let tys = ctx.tys;
    let args: Vec<&str> = stored.ty.split(", ").collect();
    match (stored.kind.as_str(), args.as_slice()) {
        ("Cell", [value]) => base_of(value)
            .map(|b| tys.intern(Ty::Base(b)))
            .ok_or_else(|| {
                format!(
                    "its type `{}` is not a `String`, `Int`, `Float` or `Bool`",
                    stored.ty
                )
            }),
        ("Map", [key, value]) => match (base_of(key), base_of(value)) {
            (Some(BaseType::String), Some(v)) => {
                let k = tys.intern(Ty::Base(BaseType::String));
                let v = tys.intern(Ty::Base(v));
                Ok(tys.intern(Ty::Map(k, v)))
            }
            _ => Err(format!(
                "its type `Map[{}]` has a key that is not a `String` or a value that is not a `String`, `Int`, `Float` or `Bool`",
                stored.ty
            )),
        },
        _ => Err(format!("its type is `{}`", stored.ty)),
    }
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
    let expected = match stored_type(stored, ctx) {
        Ok(t) => t,
        Err(why) => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_unsupported_type",
                    value.span,
                    format!("a typed `seed` cannot write `{name}`: {why}"),
                )
                .with_note("seed the whole record with `raw` instead"),
            );
            return;
        }
    };
    let tys = ctx.tys;
    let Some(actual) = type_of(value, Some(expected), ctx) else {
        return;
    };
    if stored.kind == "Map" && !matches!(&*tys.get(actual), Ty::Map(..)) {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.seed_kind_mismatch",
                value.span,
                format!(
                    "`{name}` is a `Map` field, but this value is a `{}`",
                    actual.display(tys)
                ),
            )
            .with_note(format!(
                "write a `{}`, for example `Map.empty()`",
                expected.display(tys)
            )),
        );
    } else if !compatible(actual, expected, tys) {
        ctx.errors.push(CompileError::new(
            "bynk.types.type_mismatch",
            value.span,
            format!(
                "the seeded field `{name}` has type `{}`, but `{}` is required",
                actual.display(tys),
                expected.display(tys)
            ),
        ));
    }
}
