//! #5157: lowering `seed <instance> raw <json>` in a test `case`.

use super::lower::Pre;
use super::lower_ctx::LowerCtx;
use super::lower_stmt::{Body, do_item};

/// Write the instance's stored record before the case first touches it
/// (`testgen/test_runtime/agent_seed.ts`). The instance is built as the case's own `Agent(key)`
/// is; its first call then loads the record through the real `loadState`.
pub(super) fn lower_seed(body: &mut Body, s: &bynk_syntax::ast::SeedStmt, cx: &mut LowerCtx) {
    let mut pre = Pre::new();
    let instance = pre.lower_node(&s.instance, cx);
    let json = match &s.body {
        bynk_syntax::ast::SeedBody::Raw { json, .. } => pre.lower_node(json, cx),
    };
    body.extend(pre.items());
    cx.emitted_await = true;
    body.push(do_item(bynk_ts::TsExpr::Call {
        callee: Box::new(bynk_ts::TsExpr::Ident("__bynkSeedAgent".to_string())),
        args: vec![instance, json],
    }));
}
