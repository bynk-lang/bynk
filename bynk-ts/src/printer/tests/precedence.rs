//! Where an operand needs brackets, and where a chain prints flat.

use super::id;
use crate::printer::{print, print_expr, print_stmt};
use crate::program::{
    TsArrowBody, TsBinaryOp, TsBindingName, TsExpr, TsLit, TsParam, TsProgram, TsStmt, TsType,
    TsUnaryOp,
};

/// Review of #1314, finding 2: nothing checked operator-precedence
/// parenthesisation outside `As` — a `Binary` nested as the operand of
/// `Unary`/`Member`/`Await` printed with no parens at all, silently
/// changing what the text parses back to. Three of the review's own
/// examples, pinned directly.
#[test]
fn parenthesises_a_binary_operand_of_unary_member_and_await() {
    let bin = || TsExpr::Binary {
        op: TsBinaryOp::NullishCoalescing,
        left: Box::new(TsExpr::Ident("a".to_string())),
        right: Box::new(TsExpr::Ident("b".to_string())),
    };

    let mut not_program = TsProgram::new();
    not_program.push(TsStmt::expr_stmt(
        TsExpr::Unary {
            op: TsUnaryOp::Not,
            expr: Box::new(bin()),
        },
        None,
    ));
    assert_eq!(
        print(&not_program, "x.bynk", "", "x.ts").text,
        "!(a ?? b);\n"
    );

    let mut member_program = TsProgram::new();
    member_program.push(TsStmt::expr_stmt(
        TsExpr::Member {
            object: Box::new(bin()),
            property: "c".to_string(),
        },
        None,
    ));
    assert_eq!(
        print(&member_program, "x.bynk", "", "x.ts").text,
        "(a ?? b).c;\n"
    );

    let mut await_program = TsProgram::new();
    await_program.push(TsStmt::expr_stmt(TsExpr::Await(Box::new(bin())), None));
    assert_eq!(
        print(&await_program, "x.bynk", "", "x.ts").text,
        "await (a ?? b);\n"
    );
}

/// `TsUnaryOp::Neg` (1A.3, #3696): `-x`, a bracketed binary operand, and a
/// negated negation as `-(-x)` rather than the decrement `--x`.
#[test]
fn negation_prints_with_brackets_where_needed() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let neg = |e: TsExpr| TsExpr::Unary {
        op: TsUnaryOp::Neg,
        expr: Box::new(e),
    };
    assert_eq!(print_expr(&neg(id("x"))), "-x");
    let diff = TsExpr::Binary {
        op: TsBinaryOp::Add,
        left: Box::new(id("a")),
        right: Box::new(id("b")),
    };
    assert_eq!(print_expr(&neg(diff)), "-(a + b)");
    assert_eq!(print_expr(&neg(neg(id("x")))), "-(-x)");
}

/// A postfix `!` over an `await` or a unary operand is bracketed: `await x!` would assert
/// `x`, and `!x!` would negate `x!` (1A.23 review, #3779).
#[test]
fn a_non_null_assertion_brackets_await_and_unary_operands() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let awaited = TsExpr::Await(Box::new(id("x")));
    assert_eq!(
        print_expr(&TsExpr::NonNull(Box::new(awaited))),
        "(await x)!"
    );
    let negated = TsExpr::Unary {
        op: TsUnaryOp::Not,
        expr: Box::new(id("x")),
    };
    assert_eq!(print_expr(&TsExpr::NonNull(Box::new(negated))), "(!x)!");
}

/// `TsExpr::NullishAssign` (1A.36b-1): `target ??= value`, the accessor a cached
/// constant is built from, bracketed as an assignment is wherever it is an operand.
#[test]
fn a_nullish_assignment_prints_and_brackets() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let cached = TsExpr::NullishAssign {
        target: Box::new(id("__const_N")),
        value: Box::new(TsExpr::object(vec![("v".to_string(), id("n"))])),
    };
    assert_eq!(print_expr(&cached), "__const_N ??= { v: n }");
    let read = TsExpr::Member {
        object: Box::new(TsExpr::Paren(Box::new(cached.clone()))),
        property: "v".to_string(),
    };
    assert_eq!(print_expr(&read), "(__const_N ??= { v: n }).v");
    let operand = TsExpr::Binary {
        op: TsBinaryOp::Or,
        left: Box::new(cached),
        right: Box::new(id("x")),
    };
    assert_eq!(print_expr(&operand), "(__const_N ??= { v: n }) || x");
}

/// `TsExpr::Assign` (1A.18b, #3719): an assignment expression, bracketed by
/// the builder where it is a member object (`(h[k] = h[k] ?? []).push(u)`),
/// and by the printer wherever it is an operand.
#[test]
fn an_assignment_expression_prints_and_brackets() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let slot = || TsExpr::Index {
        object: Box::new(id("h")),
        index: Box::new(id("k")),
    };
    let assign = TsExpr::Assign {
        target: Box::new(slot()),
        value: Box::new(TsExpr::Binary {
            op: TsBinaryOp::NullishCoalescing,
            left: Box::new(slot()),
            right: Box::new(TsExpr::array(vec![])),
        }),
    };
    assert_eq!(print_expr(&assign), "h[k] = h[k] ?? []");
    let push = TsExpr::Call {
        callee: Box::new(TsExpr::Member {
            object: Box::new(TsExpr::Paren(Box::new(assign.clone()))),
            property: "push".to_string(),
        }),
        args: vec![id("u")],
    };
    assert_eq!(print_expr(&push), "(h[k] = h[k] ?? []).push(u)");
    // Bare as an object, the printer brackets it.
    let bare = TsExpr::Member {
        object: Box::new(assign.clone()),
        property: "length".to_string(),
    };
    assert_eq!(print_expr(&bare), "(h[k] = h[k] ?? []).length");
    let sum = TsExpr::Binary {
        op: TsBinaryOp::Add,
        left: Box::new(id("a")),
        right: Box::new(assign),
    };
    assert_eq!(print_expr(&sum), "a + (h[k] = h[k] ?? [])");
}

/// Review of #1314, finding 2's fourth example: a right-nested `Binary`
/// (`a ?? (b ?? c)`, as built) must not print as the bare `a ?? b ?? c`
/// that a naive left-to-right walk would produce — that text parses
/// back as `(a ?? b) ?? c`, a different tree than what was built.
#[test]
fn parenthesises_a_nested_binary_operand_of_another_binary() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::NullishCoalescing,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::NullishCoalescing,
                left: Box::new(TsExpr::Ident("b".to_string())),
                right: Box::new(TsExpr::Ident("c".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a ?? (b ?? c);\n");
}

/// `??` is left-associative, so a left-nested chain prints flat and reparses as the tree it
/// was built from, while a right-nested one keeps its brackets (1B.5d: a driver's secret read
/// `(__bynkEnv["K"] ?? process.env["K"] ?? "")`).
#[test]
fn a_left_nested_nullish_chain_prints_flat() {
    let id = |s: &str| TsExpr::Ident(s.to_string());
    let nullish = |l: TsExpr, r: TsExpr| TsExpr::Binary {
        op: TsBinaryOp::NullishCoalescing,
        left: Box::new(l),
        right: Box::new(r),
    };
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        nullish(nullish(id("a"), id("b")), id("c")),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a ?? b ?? c;\n");
}

/// #2955: `*`/`**` sit above `+`, so a `**` right operand of `*` prints
/// flat (the `Decimal` range check's `c * 10n ** BigInt(s)`), a `+`
/// operand of `*` gets parens, and a same-operator `**` chain keeps them.
#[test]
fn multiplication_and_exponentiation_precedence() {
    let bin = |op, l: TsExpr, r: TsExpr| TsExpr::Binary {
        op,
        left: Box::new(l),
        right: Box::new(r),
    };
    let id = |s: &str| TsExpr::Ident(s.to_string());
    let cases = [
        (
            bin(
                TsBinaryOp::Mul,
                id("a"),
                bin(TsBinaryOp::Exp, id("b"), id("c")),
            ),
            "a * b ** c",
        ),
        (
            bin(
                TsBinaryOp::Mul,
                bin(TsBinaryOp::Add, id("a"), id("b")),
                id("c"),
            ),
            "(a + b) * c",
        ),
        (
            bin(
                TsBinaryOp::Exp,
                id("a"),
                bin(TsBinaryOp::Exp, id("b"), id("c")),
            ),
            "a ** (b ** c)",
        ),
        (
            bin(
                TsBinaryOp::GreaterThanEq,
                bin(TsBinaryOp::Mul, id("a"), id("b")),
                bin(TsBinaryOp::Mul, id("c"), id("d")),
            ),
            "a * b >= c * d",
        ),
    ];
    for (expr, want) in cases {
        assert_eq!(crate::print_expr(&expr), want);
    }
}

/// Slice 1A.5 (#3703), Decision C: the precedence/associativity audit for
/// every operator Bynk's value operators lower to, against TypeScript's
/// table. `+`/`-` share a tier and `*`/`/` the tier above; all four are
/// left-associative (left nesting flat, right nesting bracketed);
/// relational binds tighter than equality; unary binds tighter than any
/// binary and brackets a binary operand.
#[test]
fn value_operator_precedence_and_associativity_audit() {
    let bin = |op, l: TsExpr, r: TsExpr| TsExpr::Binary {
        op,
        left: Box::new(l),
        right: Box::new(r),
    };
    let un = |op, e: TsExpr| TsExpr::Unary {
        op,
        expr: Box::new(e),
    };
    let id = |s: &str| TsExpr::Ident(s.to_string());
    use TsBinaryOp::*;
    let cases = [
        (bin(Sub, bin(Sub, id("a"), id("b")), id("c")), "a - b - c"),
        (bin(Sub, id("a"), bin(Sub, id("b"), id("c"))), "a - (b - c)"),
        (bin(Add, id("a"), bin(Add, id("b"), id("c"))), "a + (b + c)"),
        (bin(Add, bin(Add, id("a"), id("b")), id("c")), "a + b + c"),
        (bin(Add, bin(Sub, id("a"), id("b")), id("c")), "a - b + c"),
        (bin(Add, id("a"), bin(Sub, id("b"), id("c"))), "a + (b - c)"),
        (bin(Sub, id("a"), bin(Mul, id("b"), id("c"))), "a - b * c"),
        (bin(Mul, bin(Add, id("a"), id("b")), id("c")), "(a + b) * c"),
        (bin(Mul, id("a"), bin(Add, id("b"), id("c"))), "a * (b + c)"),
        (bin(Mul, bin(Div, id("a"), id("b")), id("c")), "a / b * c"),
        (bin(Div, bin(Mul, id("a"), id("b")), id("c")), "a * b / c"),
        (bin(Div, id("a"), bin(Mul, id("b"), id("c"))), "a / (b * c)"),
        (bin(Div, id("a"), bin(Div, id("b"), id("c"))), "a / (b / c)"),
        (bin(Mul, bin(Mul, id("a"), id("b")), id("c")), "a * b * c"),
        (
            bin(
                StrictEq,
                bin(LessThan, id("a"), id("b")),
                bin(LessThan, id("c"), id("d")),
            ),
            "a < b === c < d",
        ),
        (
            bin(LessThan, bin(StrictEq, id("a"), id("b")), id("c")),
            "(a === b) < c",
        ),
        (
            bin(Add, id("a"), bin(LessThan, id("b"), id("c"))),
            "a + (b < c)",
        ),
        (
            un(TsUnaryOp::Not, bin(StrictEq, id("a"), id("b"))),
            "!(a === b)",
        ),
        (un(TsUnaryOp::Neg, bin(Mul, id("a"), id("b"))), "-(a * b)"),
        (bin(Mul, un(TsUnaryOp::Neg, id("a")), id("b")), "-a * b"),
        (bin(Sub, id("a"), un(TsUnaryOp::Neg, id("b"))), "a - -b"),
    ];
    for (expr, want) in cases {
        assert_eq!(crate::print_expr(&expr), want);
    }
}

/// #2955 review: `!a ** b` and `await a ** b` are JS syntax errors, so a
/// unary or `await` left operand of `**` is parenthesized; on the right
/// it needs none.
#[test]
fn exponentiation_parenthesizes_a_unary_left_operand() {
    let not_a = TsExpr::Unary {
        op: TsUnaryOp::Not,
        expr: Box::new(TsExpr::Ident("a".to_string())),
    };
    let exp = |l: TsExpr, r: TsExpr| TsExpr::Binary {
        op: TsBinaryOp::Exp,
        left: Box::new(l),
        right: Box::new(r),
    };
    let b = || TsExpr::Ident("b".to_string());
    assert_eq!(crate::print_expr(&exp(not_a.clone(), b())), "(!a) ** b");
    assert_eq!(crate::print_expr(&exp(b(), not_a)), "b ** !a");
    let await_a = TsExpr::Await(Box::new(TsExpr::Ident("a".to_string())));
    assert_eq!(crate::print_expr(&exp(await_a, b())), "(await a) ** b");
}

/// Review of #1322, finding 1: `Arrow` was missing from every
/// parenthesisation rule. Not reachable through any real `bynk-emit`
/// content today (the one grounded `Arrow` site is an object-property
/// value, rendered through the depth-unaware `render_expr` with no
/// operand context) — these three tests pin the fix directly against
/// hand-built trees, the same way #1314's own precedence tests did
/// before any real content exercised them.
#[test]
fn parenthesises_an_arrow_used_as_a_call_callee() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Call {
            callee: Box::new(TsExpr::Arrow {
                params: vec![TsParam::new("x".to_string(), None)],
                is_async: false,
                generics: Vec::new(),
                return_type: None,
                body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::Ident("x".to_string())))),
            }),
            args: vec![TsExpr::Lit(TsLit::Num("1".to_string()))],
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "((x) => x)(1);\n");
}

#[test]
fn parenthesises_an_arrow_used_as_a_binary_operand() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::NullishCoalescing,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Arrow {
                params: vec![TsParam::new("x".to_string(), None)],
                is_async: false,
                generics: Vec::new(),
                return_type: None,
                body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::Ident("y".to_string())))),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a ?? ((x) => y);\n");
}

#[test]
fn parenthesises_an_arrow_used_as_an_as_operand() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::As {
            expr: Box::new(TsExpr::Arrow {
                params: vec![TsParam::new("x".to_string(), None)],
                is_async: false,
                generics: Vec::new(),
                return_type: None,
                body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::Ident("y".to_string())))),
            }),
            ty: TsType::named("Handler"),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "((x) => y) as Handler;\n");
}

/// #1321's own real gap: with only `??` in the algebra, a nested
/// `Binary` operand of another `Binary` was always parenthesized,
/// regardless of operator (see `parenthesises_a_nested_binary_operand_
/// of_another_binary`, unchanged). `workers.rs`'s own real content
/// nests a *strictly higher precedence* comparison inside `||`/`&&`
/// (`__authz === null || !__authz.startsWith(...)`) and the byte-golden
/// fixtures have no parens around it — this pins that the printer
/// omits them precisely in that case, not more broadly.
#[test]
fn a_strictly_higher_precedence_comparison_needs_no_parens_inside_or_or_and() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::Or,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::StrictEq,
                left: Box::new(TsExpr::Ident("a".to_string())),
                right: Box::new(TsExpr::Lit(TsLit::Null)),
            }),
            right: Box::new(TsExpr::Unary {
                op: TsUnaryOp::Not,
                expr: Box::new(TsExpr::Ident("b".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a === null || !b;\n");
}

/// Review-anticipated gap (matching #1322 finding 1's own class): a
/// `Conditional` used as a binary operand, an `as`-operand, or a call
/// callee all need parens — closed proactively in this same slice
/// rather than left for a review round to re-find.
#[test]
fn parenthesises_a_conditional_used_as_a_binary_operand_and_an_as_operand() {
    let cond = || TsExpr::Conditional {
        test: Box::new(TsExpr::Ident("a".to_string())),
        consequent: Box::new(TsExpr::Ident("b".to_string())),
        alternate: Box::new(TsExpr::Ident("c".to_string())),
    };
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::NullishCoalescing,
            left: Box::new(TsExpr::Ident("x".to_string())),
            right: Box::new(cond()),
        },
        None,
    ));
    program.push(TsStmt::expr_stmt(
        TsExpr::As {
            expr: Box::new(cond()),
            ty: TsType::named("string"),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "x ?? (a ? b : c);\n\n(a ? b : c) as string;\n"
    );
}

/// #1323's own real correction: `Await` no longer auto-parenthesizes
/// under `As` — `workers_entry.rs`'s own real `await request.json() as
/// JsonValue` has no parens (`as` binds looser than `await`, so none
/// are grammatically needed; P7.8's original "always parenthesize"
/// reasoning conflated one file's own real text with a grammar
/// requirement).
#[test]
fn an_await_used_as_an_as_operand_no_longer_needs_parens() {
    let mut program = TsProgram::new();
    program.push(TsStmt::const_stmt(
        TsBindingName::Ident("args".to_string()),
        None,
        TsExpr::As {
            expr: Box::new(TsExpr::Await(Box::new(TsExpr::Call {
                callee: Box::new(TsExpr::Member {
                    object: Box::new(TsExpr::Ident("request".to_string())),
                    property: "json".to_string(),
                }),
                args: vec![],
            }))),
            ty: TsType::named("JsonValue"),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "const args = await request.json() as JsonValue;\n"
    );
}

/// #1323's own real gap: an explicit `Paren` always prints its own
/// literal parens, even when the wrapped expression's own precedence
/// would not otherwise need any — `workers_entry.rs`'s CORS-preflight
/// guard wraps its path-match condition in `(...)` unconditionally,
/// even for a single equality check with nothing lower-precedence than
/// the outer `&&` inside it (which the ordinary precedence-derived
/// rules correctly do NOT parenthesize on their own).
#[test]
fn an_explicit_paren_always_prints_regardless_of_the_inner_expressions_own_precedence() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::And,
            left: Box::new(TsExpr::Ident("method".to_string())),
            right: Box::new(TsExpr::Paren(Box::new(TsExpr::Binary {
                op: TsBinaryOp::StrictEq,
                left: Box::new(TsExpr::Ident("path".to_string())),
                right: Box::new(TsExpr::Lit(TsLit::Str("/foo".to_string()))),
            }))),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "method && (path === \"/foo\");\n");
}

/// #1323's own real gap: a 3-term `||` chain of the *same* operator
/// prints flat, matching `emit_call_handler_dispatch`'s own real
/// `typeof args !== "object" || args === null || Array.isArray(args)`
/// — the pre-#1323 "always parenthesize equal precedence" rule would
/// have wrongly added parens around the first two terms.
#[test]
fn a_three_term_or_chain_of_the_same_operator_prints_flat() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::Or,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::Or,
                left: Box::new(TsExpr::Binary {
                    op: TsBinaryOp::StrictNotEq,
                    left: Box::new(TsExpr::Unary {
                        op: TsUnaryOp::Typeof,
                        expr: Box::new(TsExpr::Ident("args".to_string())),
                    }),
                    right: Box::new(TsExpr::Lit(TsLit::Str("object".to_string()))),
                }),
                right: Box::new(TsExpr::Binary {
                    op: TsBinaryOp::StrictEq,
                    left: Box::new(TsExpr::Ident("args".to_string())),
                    right: Box::new(TsExpr::Lit(TsLit::Null)),
                }),
            }),
            right: Box::new(TsExpr::Call {
                callee: Box::new(TsExpr::Member {
                    object: Box::new(TsExpr::Ident("Array".to_string())),
                    property: "isArray".to_string(),
                }),
                args: vec![TsExpr::Ident("args".to_string())],
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "typeof args !== \"object\" || args === null || Array.isArray(args);\n"
    );
}

/// Arc C, step (11) (#1388): `TsBinaryOp::Add`'s own real, dominant real
/// site — a message template's own literal/placeholder segments,
/// left-folded via `.join(" + ")` — needs the identical flat-chain
/// treatment `||`/`&&` already established, joining the same
/// associativity exemption in `render_binary_operand`, not a
/// bespoke third rule.
#[test]
fn a_three_term_add_chain_of_the_same_operator_prints_flat() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::Add,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::Add,
                left: Box::new(TsExpr::Lit(TsLit::Str("a".to_string()))),
                right: Box::new(TsExpr::Lit(TsLit::Str("b".to_string()))),
            }),
            right: Box::new(TsExpr::Lit(TsLit::Str("c".to_string()))),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "\"a\" + \"b\" + \"c\";\n");
}

/// Review of #1389, finding 1: unlike `||`/`&&` (semantically
/// associative — flattening either side is safe), `+` is only
/// grammatically left-associative — `1 + (2 + "3")` and `(1 + 2) + "3"`
/// disagree once a number joins the chain. A right-nested `Add` must
/// keep its parens, matching every other non-`Or`/`And` same-operator
/// chain's own treatment (`a_right_nested_strict_eq_chain_keeps_its_
/// parens`/`a_right_nested_greater_than_chain_keeps_its_parens`).
#[test]
fn a_right_nested_add_chain_keeps_its_parens() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::Add,
            left: Box::new(TsExpr::Lit(TsLit::Num("1".to_string()))),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::Add,
                left: Box::new(TsExpr::Lit(TsLit::Num("2".to_string()))),
                right: Box::new(TsExpr::Lit(TsLit::Str("3".to_string()))),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "1 + (2 + \"3\");\n");
}

/// `Add`'s own new `binary_precedence` entry (higher than
/// `GreaterThan`, matching real JS/TS) — a nested `Add` under a
/// `GreaterThan` needs no parens (`+` binds tighter), the reverse
/// direction does.
#[test]
fn add_binds_tighter_than_greater_than_on_both_sides() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::GreaterThan,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::Add,
                left: Box::new(TsExpr::Ident("a".to_string())),
                right: Box::new(TsExpr::Ident("b".to_string())),
            }),
            right: Box::new(TsExpr::Ident("c".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a + b > c;\n");
}

/// The reverse nesting: a `GreaterThan` operand under an outer `Add`
/// needs its parens (`+` binds tighter, so `Add`'s own precedence check
/// against a lower-precedence `GreaterThan` operand must still fire).
#[test]
fn greater_than_nested_under_add_keeps_its_parens() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::Add,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::GreaterThan,
                left: Box::new(TsExpr::Ident("b".to_string())),
                right: Box::new(TsExpr::Ident("c".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a + (b > c);\n");
}

/// Review of #1324, finding 1: the same-operator flattening #1323 added
/// for `||`/`&&` was wrongly applied to every operator, including
/// non-associative ones — a right-nested `StrictEq` inside `StrictEq`
/// must keep its parens (`a === b === c` parses as `(a === b) === c`,
/// not the tree's real `a === (b === c)`).
#[test]
fn a_right_nested_strict_eq_chain_keeps_its_parens() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::StrictEq,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::StrictEq,
                left: Box::new(TsExpr::Ident("b".to_string())),
                right: Box::new(TsExpr::Ident("c".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a === (b === c);\n");
}

/// Same finding, for the new `GreaterThan` operator: `a > b > c` parses
/// as `(a > b) > c` (a boolean compared against `c`), not the tree's
/// real `a > (b > c)` — a right-nested chain must keep its parens.
#[test]
fn a_right_nested_greater_than_chain_keeps_its_parens() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::GreaterThan,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::GreaterThan,
                left: Box::new(TsExpr::Ident("b".to_string())),
                right: Box::new(TsExpr::Ident("c".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a > (b > c);\n");
}

/// A left-nested same-operator chain also keeps its parens for a
/// non-associative operator (unlike the `||`/`&&` case above) —
/// `(a === b) === c` reads the same as `a === b === c` would parse, so
/// this is really about `render_binary_operand` not silently dropping
/// parens it should keep, not about a left/right asymmetry.
#[test]
fn a_left_nested_strict_eq_chain_keeps_its_parens() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::StrictEq,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::StrictEq,
                left: Box::new(TsExpr::Ident("a".to_string())),
                right: Box::new(TsExpr::Ident("b".to_string())),
            }),
            right: Box::new(TsExpr::Ident("c".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "(a === b) === c;\n");
}

/// `LessThan` shares `GreaterThan`'s own precedence tier — a nested
/// `Add` under it needs no parens (`+` binds tighter), mirroring
/// `add_binds_tighter_than_greater_than_on_both_sides` for the other
/// relational operator.
#[test]
fn add_binds_tighter_than_less_than() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::LessThan,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::Add,
                left: Box::new(TsExpr::Ident("a".to_string())),
                right: Box::new(TsExpr::Ident("b".to_string())),
            }),
            right: Box::new(TsExpr::Ident("c".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a + b < c;\n");
}

/// Review of #1404, finding 2: `prints_an_instanceof_check` alone pins
/// the operator text but not the precedence tier the same diff added to
/// `binary_precedence` — it passes identically whether `InstanceOf` sits
/// at tier 5, tier 1, or is missing from that arm entirely. `Add` (tier
/// 6) binds tighter, mirroring `add_binds_tighter_than_less_than`
/// for the other relational operator sharing this tier.
#[test]
fn add_binds_tighter_than_instanceof() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::InstanceOf,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::Add,
                left: Box::new(TsExpr::Ident("a".to_string())),
                right: Box::new(TsExpr::Ident("b".to_string())),
            }),
            right: Box::new(TsExpr::Ident("C".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a + b instanceof C;\n");
}

/// Review of #1404, finding 2 (the more valuable half): a catch clause
/// naturally grows into `e instanceof A || e instanceof B` as a second
/// error type is added. `InstanceOf` (tier 5) binds tighter than `Or`
/// (tier 2), so this must print flat — a wrong tier would silently
/// over-parenthesize it into `(e instanceof A) || (e instanceof B)`.
#[test]
fn instanceof_binds_tighter_than_or_on_both_sides() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::Or,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::InstanceOf,
                left: Box::new(TsExpr::Ident("e".to_string())),
                right: Box::new(TsExpr::Ident("A".to_string())),
            }),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::InstanceOf,
                left: Box::new(TsExpr::Ident("e".to_string())),
                right: Box::new(TsExpr::Ident("B".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "e instanceof A || e instanceof B;\n");
}

/// Mirrors `add_binds_tighter_than_instanceof`/`add_binds_tighter_than_
/// less_than` for the newest member of this shared precedence tier:
/// `Add` (tier 6) binds tighter than `In` (tier 5).
#[test]
fn add_binds_tighter_than_in() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::In,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::Add,
                left: Box::new(TsExpr::Ident("a".to_string())),
                right: Box::new(TsExpr::Ident("b".to_string())),
            }),
            right: Box::new(TsExpr::Ident("obj".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a + b in obj;\n");
}

/// Mirrors `instanceof_binds_tighter_than_or_on_both_sides`: `In` (tier
/// 5) binds tighter than `Or` (tier 2), so a real
/// `"a" in obj || "b" in obj` reads flat with no parens — a wrong tier
/// would silently over-parenthesize it.
#[test]
fn in_binds_tighter_than_or_on_both_sides() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::Or,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::In,
                left: Box::new(TsExpr::Lit(TsLit::Str("a".to_string()))),
                right: Box::new(TsExpr::Ident("obj".to_string())),
            }),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::In,
                left: Box::new(TsExpr::Lit(TsLit::Str("b".to_string()))),
                right: Box::new(TsExpr::Ident("obj".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "\"a\" in obj || \"b\" in obj;\n");
}

/// Pins `GreaterThanEq`/`LessThanEq`'s own tier-5 placement — the real
/// `pred_condition_and_message` `InRange` shape (#1471) nests both under
/// `And` (tier 3) and must print flat, with no parens on either side. A
/// regression that demoted either operator to `And`'s own tier or below
/// would silently wrap this in parens instead.
#[test]
fn greater_than_eq_and_less_than_eq_nest_flat_under_and() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::And,
            left: Box::new(TsExpr::Binary {
                op: TsBinaryOp::GreaterThanEq,
                left: Box::new(TsExpr::Ident("value".to_string())),
                right: Box::new(TsExpr::Lit(TsLit::Num("0".to_string()))),
            }),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::LessThanEq,
                left: Box::new(TsExpr::Ident("value".to_string())),
                right: Box::new(TsExpr::Lit(TsLit::Num("100".to_string()))),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "value >= 0 && value <= 100;\n");
}

/// Same tier, *different* operator: `render_binary_operand`'s own doc
/// says equal precedence still parenthesises unless the two sides are
/// the exact same associative operator — `GreaterThan`/`GreaterThanEq`
/// are equal-tier but distinct, so nesting one under the other must
/// still keep its parens (the `_ => true` fallback of the equal-
/// precedence match, newly reachable now this tier has more than one
/// non-keyword operator).
#[test]
fn a_greater_than_eq_operand_of_a_different_relational_op_still_parenthesises() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::GreaterThan,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::GreaterThanEq,
                left: Box::new(TsExpr::Ident("b".to_string())),
                right: Box::new(TsExpr::Ident("c".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a > (b >= c);\n");
}

/// `GreaterThanEq`/`LessThanEq` nested in themselves are NOT associative
/// (`a >= b >= c` does not parse as `a >= (b >= c)`), unlike `||`/`&&` —
/// so, unlike `in_binds_tighter_than_or_on_both_sides`'s own flat `In`
/// chain, a same-operator nesting here must still parenthesise.
#[test]
fn a_right_nested_greater_than_eq_chain_keeps_its_parens() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::GreaterThanEq,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Binary {
                op: TsBinaryOp::GreaterThanEq,
                left: Box::new(TsExpr::Ident("b".to_string())),
                right: Box::new(TsExpr::Ident("c".to_string())),
            }),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a >= (b >= c);\n");
}

/// `TsUnaryOp::Void` (1A.32c-1): `void x`, a bracketed binary operand, and a negated operand
/// beside it.
#[test]
fn a_void_expression_prints_with_its_operand_bracketed() {
    let void = |e: TsExpr| TsExpr::Unary {
        op: TsUnaryOp::Void,
        expr: Box::new(e),
    };
    let id = |n: &str| TsExpr::Ident(n.to_string());
    assert_eq!(print_expr(&void(id("code"))), "void code");
    assert_eq!(
        print_expr(&void(TsExpr::Binary {
            op: TsBinaryOp::Add,
            left: Box::new(id("a")),
            right: Box::new(id("b")),
        })),
        "void (a + b)"
    );
    assert_eq!(
        print_stmt(&TsStmt::expr_stmt(void(id("wasClean")), None), 1),
        "  void wasClean;\n"
    );
}

/// 1A.25 (#3726, Decision C): `as` is left-associative, so a left-nested `As` operand needs no
/// brackets; the cast chain the cross-context boundary builds prints as `a as unknown as T`.
#[test]
fn a_left_nested_as_prints_without_brackets() {
    let cast = TsExpr::As {
        expr: Box::new(TsExpr::As {
            expr: Box::new(TsExpr::Ident("a".to_string())),
            ty: TsType::named("unknown"),
        }),
        ty: TsType::named("T"),
    };
    assert_eq!(print_expr(&cast), "a as unknown as T");
    assert_eq!(
        print_expr(&TsExpr::Paren(Box::new(cast))),
        "(a as unknown as T)"
    );
}

/// A cast that is the operand of a tighter-binding position (a member object, a call callee, an
/// `await`) is bracketed, and an explicit `Paren` under an `As` is kept: only the plain
/// left-nested chain is bracket-free.
#[test]
fn an_as_in_an_operand_position_keeps_its_brackets() {
    let inner = || TsExpr::As {
        expr: Box::new(TsExpr::Ident("a".to_string())),
        ty: TsType::named("T"),
    };
    assert_eq!(
        print_expr(&TsExpr::Member {
            object: Box::new(inner()),
            property: "x".to_string(),
        }),
        "(a as T).x"
    );
    assert_eq!(
        print_expr(&TsExpr::Call {
            callee: Box::new(inner()),
            args: vec![],
        }),
        "(a as T)()"
    );
    assert_eq!(
        print_expr(&TsExpr::As {
            expr: Box::new(TsExpr::Paren(Box::new(TsExpr::As {
                expr: Box::new(TsExpr::Ident("a".to_string())),
                ty: TsType::named("unknown"),
            }))),
            ty: TsType::named("T"),
        }),
        "(a as unknown) as T"
    );
}

/// A comma expression brackets itself, so it is safe as an argument, an arrow body and a
/// callee's operand.
#[test]
fn a_sequence_brackets_itself() {
    let seq = TsExpr::Sequence(vec![
        TsExpr::Call {
            callee: Box::new(TsExpr::Member {
                object: Box::new(id("s")),
                property: "delete".to_string(),
            }),
            args: vec![id("x")],
        },
        id("s"),
    ]);
    assert_eq!(print_expr(&seq), "(s.delete(x), s)");
    let call = TsExpr::Call {
        callee: Box::new(id("f")),
        args: vec![seq.clone(), id("y")],
    };
    assert_eq!(print_expr(&call), "f((s.delete(x), s), y)");
    let arrow = TsExpr::Arrow {
        params: vec![TsParam::new("s", None)],
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(seq))),
    };
    assert_eq!(print_expr(&arrow), "(s) => (s.delete(x), s)");
}
