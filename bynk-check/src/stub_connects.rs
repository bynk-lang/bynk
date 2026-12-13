//! #5419: the checks on a `connects { … }` script, the right-hand side of a `stub` for a scoped
//! operation (`bynk_std::SCOPED_CLOSURE_OPS`). The script is checked as written: the operation is
//! scoped, a step's value is `String` or `Bytes`, and nothing follows a step that ends the script.

use std::sync::Arc;

use crate::checker::Types;
use crate::resolver::ResolvedCommons;
use crate::test_suites::{ResolvedStub, stub_value_typechecks};
use bynk_syntax::CompileError;
use bynk_syntax::ast::{BaseType, CapabilityOp, ScriptStep, StubClause, TypeRef};

pub(crate) fn connects_errors(
    clause: &StubClause,
    steps: &[ScriptStep],
    op: &CapabilityOp,
    rp: &ResolvedStub,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) -> Vec<CompileError> {
    let mut errors = Vec::new();
    // A capability instance (`capability Cache = Tcp …`) is the base capability's operations.
    let base = rp
        .cap_decl
        .derived
        .as_ref()
        .map_or(rp.cap_decl.name.name.as_str(), |d| d.base.name.as_str());
    let scoped = bynk_std::SCOPED_CLOSURE_OPS
        .iter()
        .any(|(cap, name)| *cap == base && *name == op.name.name);
    if !scoped {
        errors.push(
            CompileError::new(
                "bynk.stub.connects_not_scoped",
                clause.rhs.span(),
                format!(
                    "`connects` scripts a connection, but `{}.{}` does not hand its closure one",
                    rp.cap, op.name.name
                ),
            )
            .with_note(
                "`connects` is for an operation that runs a closure on a scoped resource, such as `Tcp.withConnection`; a capability's other operations end `returns <value>`, `fails` or `never`",
            ),
        );
    }
    let mut ended: Option<&ScriptStep> = None;
    for step in steps {
        if let Some(end) = ended {
            errors.push(
                CompileError::new(
                    "bynk.stub.step_after_terminal",
                    step.span(),
                    format!(
                        "`{}` ends the script, so no step can follow it",
                        end.keyword()
                    ),
                )
                .with_note(
                    "`reset`, `close` and `hang` end the connection; move the steps that should run first above it",
                ),
            );
            // One refusal for the steps after the end, not one per step.
            break;
        }
        if step.is_terminal() {
            ended = Some(step);
        }
        if let ScriptStep::Read(e, _) | ScriptStep::Write(e, _) = step {
            let string = TypeRef::Base(BaseType::String, e.span);
            let bytes = TypeRef::Base(BaseType::Bytes, e.span);
            if !stub_value_typechecks(e, &string, resolved, tys)
                && !stub_value_typechecks(e, &bytes, resolved, tys)
            {
                errors.push(
                    CompileError::new(
                        "bynk.stub.step_type",
                        e.span,
                        format!("`{}` takes a `String` or `Bytes`", step.keyword()),
                    )
                    .with_note("write the text, or `Bytes` for data that is not text"),
                );
            }
        }
    }
    errors
}
