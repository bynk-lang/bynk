//! #5157: lowering `seed <instance> raw <json>` in a test `case`.

use bynk_check::checker::Callee;

use crate::ts_build::{ident, member};

use super::lower::Pre;
use super::lower_ctx::LowerCtx;
use super::lower_stmt::{Body, do_item};

/// Write the instance's stored record before the case first touches it
/// (`testgen/test_runtime/agent_seed.ts`). The instance is built as the case's own `Agent(key)`
/// is; its first call then loads the record through the real `loadState`.
pub(super) fn lower_seed(body: &mut Body, s: &bynk_syntax::ast::SeedStmt, cx: &mut LowerCtx) {
    let mut pre = Pre::new();
    // #5157: a `system` case's `seed <participant>.<Agent>(key)` names no value to build: the record
    // goes into the participant's own Durable Object namespace, under the key's serialised form.
    let seeded_in = match cx.commons().callees.get(&s.instance.id).cloned() {
        Some(Callee::AgentSeed {
            participant,
            binding,
            jurisdiction,
        }) => Some((participant, binding, jurisdiction)),
        _ => None,
    };
    if let Some((participant, binding, jurisdiction)) = seeded_in {
        let bynk_syntax::ast::ExprKind::MethodCall { args, .. } = &s.instance.kind else {
            unreachable!("the checker records `AgentSeed` on a qualified instance only");
        };
        let key = pre.lower_node(&args[0], cx);
        let json = lower_record(&s.body, &mut pre, cx);
        let ns = super::test_scaffold_ns(&participant);
        let namespace = member(member(ident("deps"), format!("env_{ns}")), &binding);
        body.extend(pre.items());
        cx.emitted_await = true;
        body.push(do_item(bynk_ts::TsExpr::Call {
            callee: Box::new(bynk_ts::TsExpr::Ident("__bynkSeedAgentIn".to_string())),
            args: vec![
                namespace,
                key,
                json,
                // #3819: a pinned agent is reached through the restricted view of the namespace.
                jurisdiction.map_or_else(super::internal_fault::undefined_node, |j| {
                    crate::ts_build::str_lit(&j)
                }),
            ],
        }));
        return;
    }
    let instance = pre.lower_node(&s.instance, cx);
    let json = lower_record(&s.body, &mut pre, cx);
    body.extend(pre.items());
    cx.emitted_await = true;
    body.push(do_item(bynk_ts::TsExpr::Call {
        callee: Box::new(bynk_ts::TsExpr::Ident("__bynkSeedAgent".to_string())),
        args: vec![instance, json],
    }));
}

/// The stored record as JSON text: a `raw` seed's own string, or a typed seed's fields stamped with
/// the version they were written at (`__bynkSeedRecord`, which writes a `Map` as the object a build
/// stored).
fn lower_record(
    body: &bynk_syntax::ast::SeedBody,
    pre: &mut Pre,
    cx: &mut LowerCtx,
) -> bynk_ts::TsExpr {
    match body {
        bynk_syntax::ast::SeedBody::Raw { json, .. } => pre.lower_node(json, cx),
        bynk_syntax::ast::SeedBody::Typed {
            version, fields, ..
        } => {
            let version = pre.lower_node(version, cx);
            let entries = fields
                .iter()
                .filter_map(|f| {
                    let value = f.value.as_ref()?;
                    Some((
                        f.name.name.clone(),
                        super::lower_seed_wire::lower_wire(value, pre, cx),
                    ))
                })
                .collect();
            bynk_ts::TsExpr::Call {
                callee: Box::new(bynk_ts::TsExpr::Ident("__bynkSeedRecord".to_string())),
                args: vec![version, bynk_ts::TsExpr::object(entries)],
            }
        }
    }
}
