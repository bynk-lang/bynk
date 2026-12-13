//! #5419: the lowering of a `stub X.withConnection(_) connects { … }` clause, and the unit-tier `Tcp`
//! double it runs on. Split out of `stubs.rs`.

use super::stubs::{iife, lower_stub_value_block};
use super::*;
use crate::emitter::RuntimeUse;
use bynk_check::checker::Types;
use bynk_check::test_suites::{self, ResolvedStub};
use bynk_syntax::ast::{BaseType, CapabilityOp, Expr, ScriptStep, StubClause, StubRhs, TypeRef};
use bynk_ts::{TsExpr, TsStmt, TsType};
use std::sync::Arc;

/// A `Tcp` instance's unit-tier double: the real `WorkersTcp`, whose socket is not there. A test
/// never reaches the network, so a connection no `stub … connects` scripts is the named "not
/// stubbed" error, as for every other capability. `__NAME__` is the instance's name and
/// `__CONFIG__` its destination and limits as the runtime's `TcpConfig`.
pub(super) const TCP_DOUBLE_BODY: &str = r#"  return new bynk_cloudflare__binding.WorkersTcp("__NAME__", __CONFIG__, () => {
    const e = new globalThis.Error("bynk: `__NAME__.withConnection` is not stubbed, and a test never reaches the network — add `stub __NAME__.withConnection(_) connects { … }`");
    (e as { bynkNotStubbed?: boolean }).bynkNotStubbed = true;
    throw e;
  });
"#;

/// The stub class when a clause scripts a connection: told which provider it layers over, so the
/// closure runs on it (`this.__base`).
pub(super) fn with_base(rp: &ResolvedStub, stub: TsExpr, base: &TsExpr) -> TsExpr {
    let scripts = rp
        .clauses
        .iter()
        .any(|c| matches!(c.rhs, StubRhs::Connects(..)));
    if scripts {
        call(ident("__bynkWithBase"), vec![stub, base.clone()])
    } else {
        stub
    }
}

/// What the suite and its target consume, as a stub value's lowering reads it.
type Consumes<'a> = (
    &'a HashMap<String, Vec<String>>,
    &'a HashMap<String, Vec<String>>,
    &'a HashMap<String, HashMap<String, String>>,
);

/// The body of a stub method for a `connects` clause: run the closure on the capability's own
/// provider over a socket whose peer is the script. A step's bytes are the value written in the
/// script, lowered like any stub value.
pub(super) fn connects_stmts(
    (clause, steps, op): (&StubClause, &[ScriptStep], &CapabilityOp),
    fixtures: test_suites::SuiteItems<'_>,
    (target_name, unit_tables): (&str, &HashMap<String, UnitTable>),
    (unit_uses, unit_consumes, unit_consumes_aliases): Consumes<'_>,
    (runtime_use, hidden, tys): (&RuntimeUse, &BTreeMap<String, String>, &Arc<Types>),
) -> Vec<TsStmt> {
    let value = |e: &Expr| {
        let block = lower_stub_value_block(
            e,
            &TypeRef::Base(BaseType::String, e.span),
            &[],
            fixtures,
            target_name,
            unit_tables,
            unit_uses,
            unit_consumes,
            unit_consumes_aliases,
            runtime_use,
            hidden,
            tys,
            None,
        );
        await_expr(iife(block))
    };
    let items = steps
        .iter()
        .map(|s| {
            let mut fields = vec![("kind".to_string(), str_lit(s.keyword()))];
            if let ScriptStep::Read(e, _) | ScriptStep::Write(e, _) = s {
                fields.push(("data".to_string(), value(e)));
            }
            TsExpr::object(fields)
        })
        .collect();
    let closure = op
        .params
        .first()
        .map_or_else(|| "f".to_string(), |p| p.name.name.clone());
    vec![ret(await_expr(call(
        ident("__bynkScriptedConnection"),
        vec![
            member(
                paren(TsExpr::As {
                    expr: Box::new(ident("this")),
                    ty: TsType::named("unknown as { __base: unknown }"),
                }),
                "__base".to_string(),
            ),
            str_lit(clause.capability.name.clone() + "." + &clause.method.name),
            TsExpr::array(items),
            ident(closure),
        ],
    )))]
}
