//! The per-clause pieces of a stub class (#4382): how a clause is matched against a call's
//! arguments and type arguments, and how its reply is encoded for the call site. Split out of
//! `stubs.rs`, which is the emission itself.

use super::*;
use crate::emitter::emit::test_scaffold_ns as test_ns;
use bynk_check::checker::Types;
use bynk_check::test_suites::ResolvedStub;
use bynk_syntax::ast::{ArgPattern, CapabilityOp, StubClause, TypeRef};
use bynk_ts::{TsExpr, TsStmt};
use std::sync::Arc;

/// #3945: `__tk && (the key matches)`: the clause answers the call made at its type arguments,
/// or at a longer resolved list that starts with them (#4382).
pub(super) fn type_key_cond(
    type_args: &[bynk_syntax::ast::TypeRef],
    key_types: &HashMap<String, Arc<bynk_syntax::ast::TypeDecl>>,
    tys: &Arc<Types>,
) -> TsExpr {
    and_expr(
        ident("__tk"),
        crate::ts_build::type_key_matches(
            member(ident("__tk"), "__bynkTypeKey"),
            &bynk_check::checker::capability_type_key(type_args, key_types, tys),
        ),
    )
}

/// The call's arguments, aliased ahead of every clause block: a clause binds its suite's
/// test-only commons, whose names may equal a parameter's, and the match test must compare the
/// argument, not that name. Only parameters some clause tests by value are aliased.
pub(super) fn alias_tested_args(
    body: &mut Vec<TsStmt>,
    rp: &ResolvedStub,
    clause_idxs: &[usize],
    op: &CapabilityOp,
) {
    for (i, param) in op.params.iter().enumerate() {
        let tested = clause_idxs
            .iter()
            .any(|&c| matches!(rp.clauses[c].args.get(i), Some(ArgPattern::Value(_))));
        if tested {
            body.push(const_(arg_alias(i), ident(param.name.name.clone())));
        }
    }
}

/// The alias of the call's `i`th argument.
pub(super) fn arg_alias(i: usize) -> String {
    ["__arg_", &i.to_string()].concat()
}

/// #4382: [`encoded_reply_payload`] for a clause of `rp`, against the operation as declared.
pub(super) fn clause_reply_payload(
    rp: &ResolvedStub,
    clause: &StubClause,
    clause_op: &CapabilityOp,
) -> Option<TypeRef> {
    let declared = rp
        .cap_decl
        .ops
        .iter()
        .find(|o| o.name.name == clause.method.name)
        .unwrap_or(clause_op);
    encoded_reply_payload(declared, clause_op)
}

/// #4382: the payload type a stubbed operation's reply travels as plain JSON in, when the
/// operation is a typed read (its `Effect[P]` reply mentions one of its `Codable` type
/// parameters, the rule the call site decodes by). The call site decodes that reply whole with
/// the codec of `P`, so a stub's value must be encoded with the same one. `clause_op` is the
/// operation with the clause's written type arguments substituted, so the payload is concrete;
/// `None` when the reply is not encoded, or a type parameter is still open.
fn encoded_reply_payload(orig: &CapabilityOp, clause_op: &CapabilityOp) -> Option<TypeRef> {
    use bynk_check::checker::codable::{mentions_any, typed_read_policy};
    typed_read_policy(orig)?;
    let TypeRef::Effect(payload, _) = &clause_op.return_type else {
        return None;
    };
    let open: Vec<String> = clause_op
        .type_params
        .iter()
        .map(|tp| tp.name.name.clone())
        .collect();
    (!mentions_any(payload, &open)).then(|| (**payload).clone())
}

/// #5205: the public types of each context the target consumes (adapters are bound by the caller),
/// less the names the method already binds, renamed as the target's `consumes` renames them.
pub(super) fn bind_consumed_context_types(
    body: &mut Vec<TsStmt>,
    taken: &mut HashSet<String>,
    owning_unit: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_consumes: &HashMap<String, Vec<String>>,
) {
    let consumed = unit_consumes
        .get(owning_unit)
        .map_or(&[][..], |c| c.as_slice());
    for q in consumed {
        let Some(table) = unit_tables.get(q) else {
            continue;
        };
        if table.kind == Some(UnitKind::Adapter) {
            continue;
        }
        let renames: HashMap<String, String> = unit_tables
            .get(owning_unit)
            .into_iter()
            .flat_map(|t| &t.consumed_type_aliases)
            .filter(|(_, a)| a.target == *q)
            .map(|(alias, a)| (a.original.clone(), alias.clone()))
            .collect();
        let types = aliased_types(table, |n| {
            // #4784: a first-party type of a platform type's name, which the target's braces
            // leave out, is the name's meaning, as the case runner has it.
            is_public_type(table, n)
                && !displaced_by_selected(unit_tables, owning_unit, consumed, q, n)
                && (renames.contains_key(n) || !taken.contains(n))
        });
        let names: Vec<String> = types.iter().map(|(n, _)| n.clone()).collect();
        if names.is_empty() {
            continue;
        }
        taken.extend(names.iter().map(|n| renames.get(n).unwrap_or(n).clone()));
        let declared: HashSet<String> = renames
            .keys()
            .filter(|o| names.contains(*o) && taken.insert((*o).clone()))
            .cloned()
            .collect();
        body.extend(emit_ns_destructure_renamed(
            &test_ns(q),
            &names,
            &types,
            &renames,
            &declared,
        ));
    }
}
