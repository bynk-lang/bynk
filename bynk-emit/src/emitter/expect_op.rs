//! The operator symbols a failed `expect` reports.

use bynk_syntax::ast::BinOp;

/// v0.112: the source operator symbol for a comparison `BinOp`, or `None` for
/// non-comparison operators (which get the source-text-only failure report).
pub(super) fn comparison_op_symbol(op: BinOp) -> Option<&'static str> {
    match op {
        BinOp::Eq => Some("=="),
        BinOp::NotEq => Some("!="),
        BinOp::Lt => Some("<"),
        BinOp::LtEq => Some("<="),
        BinOp::Gt => Some(">"),
        BinOp::GtEq => Some(">="),
        BinOp::Implies
        | BinOp::Or
        | BinOp::And
        | BinOp::Add
        | BinOp::Sub
        | BinOp::Mul
        | BinOp::Div => None,
    }
}
