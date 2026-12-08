//! #3776: the soft `expect` of a `bynk eval` snippet.
//!
//! A case ends at its first failed `expect`: the check throws an `ExpectationError`. A `bynk eval`
//! snippet wants every `expect`'s outcome and the value it ends in, so under the eval build each
//! `expect` statement is wrapped to record its outcome and go on:
//!
//! ```text
//! try { <the check>; console.log(JSON.stringify({ type: "eval-expect", …, passed: true })) }
//! catch (__e) {
//!   if (!(__e instanceof ExpectationError)) { throw __e; }
//!   console.log(JSON.stringify({ type: "eval-expect", …, passed: false, message: __e.message }))
//! }
//! ```
//!
//! Wrapping the check, not rewriting each form that throws (a comparison, an `is`, a snapshot, a
//! `violates` claim whose runtime helper throws), keeps one site for all of them. A fault that is
//! not an expectation still ends the run: it is rethrown, and so is a failed `expect` that binds
//! names for the statements after it. `bynk test` never takes this path.

use bynk_ts::{TsBinaryOp, TsExpr, TsStmt, TsUnaryOp};

use super::super::lower_ctx::LowerCtx;
use super::super::lower_stmt::{Body, Item};
use super::member_node;
use crate::ts_build::{bool_lit, call, ident, member, str_lit};

/// What a recorded outcome names: where the statement starts, and its source.
pub(in crate::emitter) struct Outcome {
    /// `path:line:col` of the statement's first character, unescaped.
    pub location: String,
    /// `expect <predicate>`, as written.
    pub text: String,
    /// Whether a failure ends the run, after it is recorded: the statement binds names (`expect o
    /// is Some(x)`), which would be read off a value that did not match.
    pub ends_run: bool,
}

/// The `eval-expect` line, one NDJSON object on stdout, which the test runner's reader picks up.
fn log_line(entries: Vec<(String, TsExpr)>) -> TsStmt {
    let json = call(
        member(member_node("globalThis", "JSON"), "stringify"),
        vec![TsExpr::object(entries)],
    );
    TsStmt::expr_stmt(
        // #5219: the runner's own line, not a case's log: out through the real console when the run
        // keeps a case's console lines.
        call(
            crate::ts_build::raw_lit(
                "((globalThis as unknown as { __bynkLogSink?: { out(line: string): void } }).__bynkLogSink?.out ?? globalThis.console.log)",
            ),
            vec![json],
        ),
        None,
    )
}

fn entries(outcome: &Outcome, passed: bool) -> Vec<(String, TsExpr)> {
    vec![
        ("type".to_string(), str_lit("eval-expect")),
        ("location".to_string(), str_lit(outcome.location.clone())),
        ("text".to_string(), str_lit(outcome.text.clone())),
        ("passed".to_string(), bool_lit(passed)),
    ]
}

/// Wrap the items of `body` from `first` (the check an `expect` statement lowered to) so a failure
/// is recorded, not thrown. A no-op outside a `bynk eval` snippet.
pub(in crate::emitter) fn soften(body: &mut Body, first: usize, outcome: &Outcome, cx: &LowerCtx) {
    if !cx.soft_expect {
        return;
    }
    let mut check = Vec::new();
    let mut marks = Vec::new();
    for item in body.split_off(first) {
        match item {
            Item::Node(stmt) => check.push(*stmt),
            mark @ Item::Mark(_) => marks.push(mark),
        }
    }
    check.push(log_line(entries(outcome, true)));
    let rethrow = TsStmt::if_stmt(
        TsExpr::Unary {
            op: TsUnaryOp::Not,
            expr: Box::new(TsExpr::Paren(Box::new(TsExpr::Binary {
                op: TsBinaryOp::InstanceOf,
                left: Box::new(ident("__e")),
                right: Box::new(ident("ExpectationError")),
            }))),
        },
        TsStmt::block(vec![TsStmt::throw_stmt(ident("__e"), None)], None),
        None,
    );
    let mut failed = entries(outcome, false);
    failed.push(("message".to_string(), member(ident("__e"), "message")));
    let mut on_failure = vec![rethrow, log_line(failed)];
    if outcome.ends_run {
        on_failure.push(TsStmt::throw_stmt(ident("__e"), None));
    }
    let wrapped = TsStmt::try_catch(
        TsStmt::block(check, None),
        Some("__e"),
        TsStmt::block(on_failure, None),
        None,
    );
    for mark in marks {
        body.push(mark);
    }
    body.push(Item::Node(Box::new(wrapped)));
}
