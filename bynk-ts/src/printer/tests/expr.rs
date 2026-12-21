//! Expressions: literals, operators, calls, arrows and spreads.

use super::{id, num};
use crate::printer::{print, print_expr, print_stmt};
use crate::program::{
    TsArrowBody, TsBinaryOp, TsExpr, TsLit, TsObjectEntry, TsParam, TsProgram, TsStmt, TsType,
    TsUnaryOp, VerbatimOrigin,
};

/// Coverage gap named in review of #1314, finding 4: `TsExpr::Array`
/// was never constructed in any test.
#[test]
fn prints_an_array_literal() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::array(vec![
            TsExpr::Lit(TsLit::Num("1".to_string())),
            TsExpr::Ident("x".to_string()),
        ]),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "[1, x];\n");
}

/// A `bigint` literal prints its digits and the `n` suffix, whatever its size or sign.
#[test]
fn print_expr_renders_a_bigint_literal() {
    assert_eq!(print_expr(&TsExpr::bigint(0)), "0n");
    assert_eq!(print_expr(&TsExpr::bigint(-5)), "-5n");
    assert_eq!(
        print_expr(&TsExpr::bigint(i128::MIN)),
        "-170141183460469231731687303715884105728n"
    );
    let wide = "1".repeat(41);
    assert_eq!(print_expr(&TsExpr::bigint(&wide)), format!("{wide}n"));
}

/// `TsExpr::TypeApp` (1A.20, #3721, Decision A): the instantiation expression
/// `f<A, B>`, under a call, a `new` and a member chain, with a type argument
/// that is itself generic or an array. A `new` that is a member's object keeps
/// its `()`, and a `new` callee that reaches a call through its members is
/// bracketed.
#[test]
fn type_app_prints_as_an_instantiation_expression() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let member = |o: TsExpr, p: &str| TsExpr::Member {
        object: Box::new(o),
        property: p.to_string(),
    };
    let app = |c: TsExpr, args: Vec<TsType>| TsExpr::TypeApp {
        callee: Box::new(c),
        type_args: args,
    };
    let call = |c: TsExpr, args: Vec<TsExpr>| TsExpr::Call {
        callee: Box::new(c),
        args,
    };
    let new = |c: TsExpr, args: Vec<TsExpr>| TsExpr::New {
        callee: Box::new(c),
        args,
    };
    let named = |n: &str| TsType::named(n);
    assert_eq!(
        print_expr(&call(app(id("f"), vec![named("number")]), vec![id("a")])),
        "f<number>(a)"
    );
    assert_eq!(
        print_expr(&call(
            app(
                member(member(id("deps"), "Cap"), "op"),
                vec![named("A"), named("U")]
            ),
            vec![id("x"), id("y")]
        )),
        "deps.Cap.op<A, U>(x, y)"
    );
    assert_eq!(
        print_expr(&new(
            app(
                member(id("globalThis"), "Map"),
                vec![named("string"), named("number")]
            ),
            vec![]
        )),
        "new globalThis.Map<string, number>()"
    );
    let nested = TsType::Named {
        name: "Option".to_string(),
        type_args: vec![TsType::Array {
            element: Box::new(named("number")),
            readonly: true,
        }],
    };
    assert_eq!(
        print_expr(&call(app(id("__bynkSetOf"), vec![nested]), vec![id("xs")])),
        "__bynkSetOf<Option<readonly number[]>>(xs)"
    );
    // A `new` that is a member's object keeps its `()`.
    assert_eq!(
        print_expr(&call(
            member(
                new(member(id("globalThis"), "TextEncoder"), vec![]),
                "encode"
            ),
            vec![id("s")]
        )),
        "new globalThis.TextEncoder().encode(s)"
    );
    // A `new` callee reaching a call through its members is bracketed.
    assert_eq!(
        print_expr(&new(member(call(id("f"), vec![]), "C"), vec![])),
        "new (f().C)()"
    );
    assert_eq!(
        print_expr(&new(
            app(member(call(id("f"), vec![]), "C"), vec![named("T")]),
            vec![]
        )),
        "new (f().C<T>)()"
    );
}

/// `TsExpr::TypeApp` with no type arguments would print `f<>`, a syntax error.
#[test]
#[should_panic(expected = "TypeApp needs at least one type argument")]
fn type_app_with_no_type_arguments_is_refused() {
    let app = TsExpr::TypeApp {
        callee: Box::new(TsExpr::Ident("f".to_string())),
        type_args: vec![],
    };
    let _ = print_expr(&TsExpr::Call {
        callee: Box::new(app),
        args: vec![],
    });
}

/// `TsExpr::TypeApp` under a `Call` and a `New` keeps its type arguments in
/// order, and a bare instantiation of one argument prints `f<T>`.
#[test]
fn type_app_prints_one_and_many_type_arguments() {
    let app = |args: Vec<TsType>| TsExpr::TypeApp {
        callee: Box::new(TsExpr::Ident("f".to_string())),
        type_args: args,
    };
    assert_eq!(print_expr(&app(vec![TsType::named("T")])), "f<T>");
    assert_eq!(
        print_expr(&app(vec![TsType::named("A"), TsType::named("B")])),
        "f<A, B>"
    );
}

/// `TsExpr::NonNull` (1A.23, #3724): a postfix `!`, bracketing an operand that binds looser
/// than a postfix, as a member's object does.
#[test]
fn a_non_null_assertion_is_a_postfix() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let non_null = |e: TsExpr| TsExpr::NonNull(Box::new(e));
    assert_eq!(print_expr(&non_null(id("c"))), "c!");
    let member = TsExpr::Member {
        object: Box::new(id("a")),
        property: "b".to_string(),
    };
    assert_eq!(print_expr(&non_null(member)), "a.b!");
    let sum = TsExpr::Binary {
        op: TsBinaryOp::Add,
        left: Box::new(id("a")),
        right: Box::new(id("b")),
    };
    assert_eq!(print_expr(&non_null(sum)), "(a + b)!");
    let call = TsExpr::Call {
        callee: Box::new(non_null(id("f"))),
        args: vec![id("x")],
    };
    assert_eq!(print_expr(&call), "f!(x)");
}

/// `TsExpr::Spread` (1A.18a, #3719): `...x` as an array item, in any
/// position, over an identifier, a call, a bracketed operand and another
/// array; the operand prints as it would anywhere else, with no brackets of
/// the spread's own.
#[test]
fn spread_prints_as_an_array_item() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let spread = |e: TsExpr| TsExpr::Spread(Box::new(e));
    let arr = |items: Vec<TsExpr>| TsExpr::array(items);
    assert_eq!(
        print_expr(&arr(vec![id("a"), spread(id("b"))])),
        "[a, ...b]"
    );
    assert_eq!(
        print_expr(&arr(vec![spread(id("a")), id("b")])),
        "[...a, b]"
    );
    assert_eq!(
        print_expr(&arr(vec![spread(id("a")), spread(id("b"))])),
        "[...a, ...b]"
    );
    let call = TsExpr::Call {
        callee: Box::new(id("f")),
        args: vec![id("x")],
    };
    assert_eq!(print_expr(&arr(vec![spread(call)])), "[...f(x)]");
    let new_set = TsExpr::New {
        callee: Box::new(TsExpr::Member {
            object: Box::new(id("globalThis")),
            property: "Set".to_string(),
        }),
        args: vec![id("xs")],
    };
    assert_eq!(
        print_expr(&arr(vec![spread(new_set)])),
        "[...new globalThis.Set(xs)]"
    );
    let paren = TsExpr::Paren(Box::new(id("xs")));
    assert_eq!(print_expr(&arr(vec![spread(paren)])), "[...(xs)]");
    let inner = arr(vec![id("a")]);
    assert_eq!(print_expr(&arr(vec![spread(inner)])), "[...[a]]");
}

/// 1A.18b: a spread outside an array would print as `...a + b`, which reads
/// as a different tree. The printer fails loudly in a debug build rather
/// than misprint it (the same arm is the only way to reach it, since an
/// array item goes through its own renderer).
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "Spread is legal only as an array item or a call argument")]
fn a_spread_outside_an_array_is_refused() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let operand = TsExpr::Binary {
        op: TsBinaryOp::Add,
        left: Box::new(TsExpr::Spread(Box::new(id("a")))),
        right: Box::new(id("b")),
    };
    let _ = print_expr(&operand);
}

/// `TsExpr::RawUsing` (1A.36b-1): prints as its text, as an identifier does, and is
/// bracketed as one is.
#[test]
fn raw_using_prints_its_text_like_an_identifier() {
    let text = "(__j: __JsonValue) => { return Ok(__j); }";
    let raw = TsExpr::raw_using(text, vec!["Ok".to_string(), "__JsonValue".to_string()]);
    assert_eq!(print_expr(&raw), text);
    let call = TsExpr::Call {
        callee: Box::new(TsExpr::Ident("enc".to_string())),
        args: vec![raw.clone()],
    };
    assert_eq!(print_expr(&call), format!("enc({text})"));
    let member = TsExpr::Member {
        object: Box::new(raw),
        property: "x".to_string(),
    };
    assert_eq!(print_expr(&member), format!("{text}.x"));
}

/// Review of #1314, finding 1: `TsLit::Str` escaped only `"`/`\`, so a
/// literal containing a newline, tab, or carriage return printed raw —
/// unterminated-string-literal TypeScript `tsc` can't parse. Pins the
/// fix against every character `crate::predicate::
/// escape_ts_literal` escapes.
#[test]
fn escapes_newline_tab_and_carriage_return_in_a_string_literal() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Lit(TsLit::Str("line one\nline two\ttabbed\r".to_string())),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "\"line one\\nline two\\ttabbed\\r\";\n");
}

#[test]
fn prints_shorthand_and_spread_entries_inline() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::object_entries(vec![
            TsObjectEntry::Spread(TsExpr::Ident("deps".to_string())),
            TsObjectEntry::Shorthand("cap1".to_string()),
            TsObjectEntry::prop(
                "identity".to_string(),
                TsExpr::Ident("__caller".to_string()),
            ),
        ]),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "{ ...deps, cap1, identity: __caller };\n");
}

#[test]
fn prints_an_expression_bodied_arrow() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Arrow {
            params: vec![TsParam::new(
                "events".to_string(),
                Some(TsType::named_with_args(
                    "Array",
                    vec![TsType::named("Wire")],
                )),
            )],
            is_async: false,
            generics: Vec::new(),
            return_type: None,
            body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::Call {
                callee: Box::new(TsExpr::Ident("dispatch".to_string())),
                args: vec![TsExpr::Ident("events".to_string())],
            }))),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "(events: Array<Wire>) => dispatch(events);\n");
}

/// #1327's own real gap: `emit_composition_root`'s `__eventsDispatch`
/// closure is the first real `Arrow` site that's async.
#[test]
fn prints_an_async_arrow() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Arrow {
            params: vec![TsParam::new(
                "events".to_string(),
                Some(TsType::named_with_args(
                    "Array",
                    vec![TsType::named("Wire")],
                )),
            )],
            is_async: true,
            generics: Vec::new(),
            return_type: None,
            body: Box::new(TsArrowBody::Flat(vec![TsStmt::expr_stmt(
                TsExpr::Call {
                    callee: Box::new(TsExpr::Ident("dispatch".to_string())),
                    args: vec![TsExpr::Ident("events".to_string())],
                },
                None,
            )])),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "async (events: Array<Wire>) => { dispatch(events); };\n"
    );
}

/// #1435 (Arc E slice 1): [`TsArrowBody::Block`], the first real
/// statement-bodied arrow — pins the exact `serialisation.rs` `Float`
/// non-finite guard shape (`serialise_field_expr_wire`'s own
/// `WireRef::Base { base: Float, .. }` arm) directly against a hand-built
/// tree, the same way #1322's own three parenthesisation tests below pin
/// their own gap. Proves `render_arrow_body`'s `Block` arm reuses
/// `render_compact_stmts` (an `If` with a brace-free `Throw` then-branch,
/// followed by a `Return`) correctly: both statements land on the SAME
/// physical line as the arrow's own `{ ... }`, with no trailing newline
/// leaking out of the block into the enclosing call's own `;`.
#[test]
fn prints_a_block_bodied_arrow_iife() {
    let mut program = TsProgram::new();
    let guard = TsExpr::Call {
        callee: Box::new(TsExpr::Arrow {
            params: vec![TsParam::new("v".to_string(), Some(TsType::named("number")))],
            is_async: false,
            generics: Vec::new(),
            return_type: None,
            body: Box::new(TsArrowBody::Block(vec![
                TsStmt::if_stmt(
                    TsExpr::Unary {
                        op: TsUnaryOp::Not,
                        expr: Box::new(TsExpr::Call {
                            callee: Box::new(TsExpr::Member {
                                object: Box::new(TsExpr::Ident("Number".to_string())),
                                property: "isFinite".to_string(),
                            }),
                            args: vec![TsExpr::Ident("v".to_string())],
                        }),
                    },
                    TsStmt::throw_stmt(
                        TsExpr::New {
                            callee: Box::new(TsExpr::Ident("Error".to_string())),
                            args: vec![TsExpr::Lit(TsLit::Str(
                                "non-finite Float at boundary".to_string(),
                            ))],
                        },
                        None,
                    ),
                    None,
                ),
                TsStmt::return_stmt(
                    Some(TsExpr::As {
                        expr: Box::new(TsExpr::Ident("v".to_string())),
                        ty: TsType::named("JsonValue"),
                    }),
                    None,
                ),
            ])),
        }),
        args: vec![TsExpr::Ident("value".to_string())],
    };
    program.push(TsStmt::expr_stmt(guard, None));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "((v: number) => { if (!Number.isFinite(v)) throw new Error(\"non-finite Float at boundary\"); return v as JsonValue; })(value);\n"
    );
}

#[test]
fn prints_optional_member_and_optional_index_chained() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::OptionalIndex {
            object: Box::new(TsExpr::OptionalMember {
                object: Box::new(TsExpr::Ident("x".to_string())),
                property: "process".to_string(),
            }),
            index: Box::new(TsExpr::Lit(TsLit::Str("secret".to_string()))),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "x?.process?.[\"secret\"];\n");
}

#[test]
fn prints_typeof_and_the_new_comparison_and_logical_operators() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Unary {
            op: TsUnaryOp::Typeof,
            expr: Box::new(TsExpr::Ident("x".to_string())),
        },
        None,
    ));
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::StrictEq,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Ident("b".to_string())),
        },
        None,
    ));
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::StrictNotEq,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Ident("b".to_string())),
        },
        None,
    ));
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::And,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Ident("b".to_string())),
        },
        None,
    ));
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::Or,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Ident("b".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "typeof x;\n\na === b;\n\na !== b;\n\na && b;\n\na || b;\n"
    );
}

/// #1323's own third gap: `test ? consequent : alternate`.
#[test]
fn prints_a_conditional_expression() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Conditional {
            test: Box::new(TsExpr::Binary {
                op: TsBinaryOp::StrictEq,
                left: Box::new(TsExpr::Ident("method".to_string())),
                right: Box::new(TsExpr::Lit(TsLit::Str("HEAD".to_string()))),
            }),
            consequent: Box::new(TsExpr::Lit(TsLit::Num("1".to_string()))),
            alternate: Box::new(TsExpr::Lit(TsLit::Num("2".to_string()))),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "method === \"HEAD\" ? 1 : 2;\n");
}

/// `TsExpr::DefaultIife` (1A.21): `((name = default): ret => { body })()`, as a call operand
/// and with a default that is a call or an object literal.
#[test]
fn a_default_iife_prints_its_argument_as_the_parameter_default() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let iife = |default: TsExpr| TsExpr::DefaultIife {
        name: "__pv".to_string(),
        default: Box::new(default),
        return_type: TsType::named("string"),
        body: vec![TsStmt::return_stmt(Some(id("__pv")), None)],
    };
    assert_eq!(
        print_expr(&iife(id("p"))),
        "((__pv = p): string => {\n  return __pv;\n})()"
    );
    let object = TsExpr::object(vec![("a".to_string(), id("b"))]);
    assert!(print_expr(&iife(object)).starts_with("((__pv = { a: b }): string => {"));
    let member = TsExpr::Member {
        object: Box::new(iife(id("p"))),
        property: "length".to_string(),
    };
    assert!(print_expr(&member).ends_with("})().length"));
}

/// #1323's own real gap: `TsBinaryOp::GreaterThan` — the request-body
/// ceiling guard's own `Number(__contentLength) > <cap>`, the one real
/// site needing a relational (not equality) comparison.
#[test]
fn prints_a_greater_than_comparison() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::GreaterThan,
            left: Box::new(TsExpr::Call {
                callee: Box::new(TsExpr::Ident("Number".to_string())),
                args: vec![TsExpr::Ident("__contentLength".to_string())],
            }),
            right: Box::new(TsExpr::Lit(TsLit::Num("100".to_string()))),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "Number(__contentLength) > 100;\n");
}

/// #1323's own real gap, found implementing `workers_entry.rs`:
/// `CorsPolicy.credentials`/`SecurityPolicy.nosniff` are real booleans.
#[test]
fn prints_a_boolean_literal() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::object(vec![
            ("credentials".to_string(), TsExpr::Lit(TsLit::Bool(true))),
            ("nosniff".to_string(), TsExpr::Lit(TsLit::Bool(false))),
        ]),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "{ credentials: true, nosniff: false };\n");
}

#[test]
fn prints_a_template_literal_with_substitutions() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::template_lit(
            vec![
                String::new(),
                " passed, ".to_string(),
                " failed.".to_string(),
            ],
            vec![
                TsExpr::Ident("passed".to_string()),
                TsExpr::Ident("failed".to_string()),
            ],
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "`${passed} passed, ${failed} failed.`;\n");
}

/// A template literal's own static parts print with no escaping applied
/// by the printer — see `TsExpr::TemplateLit`'s own doc for why: a
/// generic escaper would double the literal backslash of an
/// already-pre-formed JS unicode escape (`✓`), corrupting it. This
/// pins the real, grounded shape directly: the six ASCII characters
/// `✓` pass through unchanged, not doubled into `\\u2713`.
#[test]
fn a_template_literal_part_carrying_a_preformed_unicode_escape_is_not_reescaped() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::template_lit(
            vec!["  \\u2713 ".to_string(), String::new()],
            vec![TsExpr::Ident("r".to_string())],
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "`  \\u2713 ${r}`;\n");
}

#[test]
fn a_raw_literal_prints_exactly_as_given_with_no_escaping() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Lit(TsLit::Raw("\"integration \\u00b7 \"".to_string())),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "\"integration \\u00b7 \";\n");
}

/// #1339's own real gap: `TsExpr::Arrow` had no `generics`/`return_type`
/// field — `emit_sum_type`'s own generic payload-constructor arrows
/// (`<T>(name: T): Sum<T> => (...)`) need both. The object-literal body
/// is wrapped in an explicit `Paren` — `Arrow`'s own renderer does not
/// auto-parenthesise an object body the way real JS/TS syntax requires
/// to disambiguate it from a block.
#[test]
fn prints_a_generic_arrow_with_a_parenthesised_object_body() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Arrow {
            params: vec![TsParam::new("value".to_string(), Some(TsType::named("T")))],
            is_async: false,
            generics: vec!["T".to_string()],
            return_type: Some(TsType::named_with_args("Sum", vec![TsType::named("T")])),
            body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::Paren(Box::new(
                TsExpr::object_entries(vec![
                    TsObjectEntry::prop(
                        "tag".to_string(),
                        TsExpr::Lit(TsLit::Str("some".to_string())),
                    ),
                    TsObjectEntry::Shorthand("value".to_string()),
                ]),
            ))))),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "<T>(value: T): Sum<T> => ({ tag: \"some\", value });\n"
    );
}

/// Arc C, slice 33 (#1401): `TsBinaryOp::LessThan` — pins the operator
/// text itself.
#[test]
fn prints_a_less_than_comparison() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::LessThan,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Ident("b".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a < b;\n");
}

/// Arc C, slice 34 (`tests_emit.rs` slice D, #1403): `TsBinaryOp::
/// InstanceOf` — pins the keyword operator text itself, sharing
/// `LessThan`/`GreaterThan`'s own precedence tier.
#[test]
fn prints_an_instanceof_check() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::InstanceOf,
            left: Box::new(TsExpr::Ident("e".to_string())),
            right: Box::new(TsExpr::Ident("ExpectationError".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "e instanceof ExpectationError;\n");
}

/// Arc E slice 5 (`serialisation.rs`, #1443): `TsBinaryOp::In` — pins
/// the keyword operator text itself, sharing `LessThan`/`GreaterThan`/
/// `InstanceOf`'s own precedence tier.
#[test]
fn prints_an_in_check() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::In,
            left: Box::new(TsExpr::Lit(TsLit::Str("name".to_string()))),
            right: Box::new(TsExpr::Ident("obj".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "\"name\" in obj;\n");
}

/// Review of #1471, finding 1: `TsBinaryOp::GreaterThanEq`/`LessThanEq`
/// landed with no direct `bynk-ts` test — only pinned indirectly through
/// `bynk-emit`'s own fixture goldens. This test and the four below close
/// that locality gap, mirroring the coverage every other operator on
/// this precedence tier already has (`prints_an_in_check`/`add_binds_
/// tighter_than_in`/`in_binds_tighter_than_or_on_both_sides`).
#[test]
fn prints_a_greater_than_or_equal_comparison() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::GreaterThanEq,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Ident("b".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a >= b;\n");
}

#[test]
fn prints_a_less_than_or_equal_comparison() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::LessThanEq,
            left: Box::new(TsExpr::Ident("a".to_string())),
            right: Box::new(TsExpr::Ident("b".to_string())),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "a <= b;\n");
}

/// 1A.12: an object-literal expression body is bracketed, or it would read
/// as a block.
#[test]
fn an_object_literal_expression_body_is_bracketed() {
    let arrow = TsExpr::Arrow {
        params: vec![TsParam::new("x".to_string(), None)],
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::object(vec![(
            "a".to_string(),
            id("x"),
        )])))),
    };
    assert_eq!(print_expr(&arrow), "(x) => ({ a: x })");
}

/// A spread is a legal call argument as well as an array item (1A.32b), printing `...` and its
/// operand wherever it sits among the arguments.
#[test]
fn a_spread_prints_as_a_call_argument() {
    let spread = |n: &str| TsExpr::Spread(Box::new(id(n)));
    let call = |args: Vec<TsExpr>| TsExpr::Call {
        callee: Box::new(id("f")),
        args,
    };
    assert_eq!(print_expr(&call(vec![spread("a")])), "f(...a)");
    assert_eq!(
        print_expr(&call(vec![id("x"), spread("rest"), id("y")])),
        "f(x, ...rest, y)"
    );
    let array = TsExpr::array(vec![id("x"), spread("rest")]);
    assert_eq!(print_expr(&array), "[x, ...rest]");
}

/// 1A.31 (#3732, Decision B): `AsConst` prints `<expr> as const`, bare inside an object property.
#[test]
fn an_as_const_prints_inside_an_object_property() {
    let tag = TsExpr::AsConst(Box::new(TsExpr::Lit(TsLit::Str("Some".to_string()))));
    let obj = TsExpr::Object {
        entries: vec![
            TsObjectEntry::prop("tag".to_string(), tag.clone()),
            TsObjectEntry::prop("value".to_string(), TsExpr::Ident("v".to_string())),
        ],
        multiline: false,
        end_span: None,
    };
    assert_eq!(print_expr(&tag), "\"Some\" as const");
    assert_eq!(print_expr(&obj), "{ tag: \"Some\" as const, value: v }");
}

/// `AsConst` as an arrow body: an object body is bracketed by the arrow, the tag inside keeps its
/// `as const`, and a conditional under `AsConst` is bracketed like it is under `As`.
#[test]
fn an_as_const_prints_inside_an_arrow_body() {
    let arrow = |body: TsExpr| TsExpr::Arrow {
        params: vec![],
        is_async: false,
        generics: vec![],
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(body))),
    };
    let tag = TsExpr::AsConst(Box::new(TsExpr::Lit(TsLit::Str("None".to_string()))));
    assert_eq!(print_expr(&arrow(tag)), "() => \"None\" as const");
    let obj = TsExpr::Object {
        entries: vec![TsObjectEntry::prop(
            "tag".to_string(),
            TsExpr::AsConst(Box::new(TsExpr::Lit(TsLit::Str("None".to_string())))),
        )],
        multiline: false,
        end_span: None,
    };
    assert_eq!(
        print_expr(&arrow(obj)),
        "() => ({ tag: \"None\" as const })"
    );
    let cond = TsExpr::AsConst(Box::new(TsExpr::Conditional {
        test: Box::new(TsExpr::Ident("c".to_string())),
        consequent: Box::new(TsExpr::Ident("a".to_string())),
        alternate: Box::new(TsExpr::Ident("b".to_string())),
    }));
    assert_eq!(print_expr(&cond), "(c ? a : b) as const");
}

/// `AsConst` is byte-identical to the `As { ty: const }` it replaces.
#[test]
fn an_as_const_matches_the_as_over_a_type_named_const() {
    let old = TsExpr::As {
        expr: Box::new(TsExpr::Lit(TsLit::Str("x".to_string()))),
        ty: TsType::named("const"),
    };
    let new = TsExpr::AsConst(Box::new(TsExpr::Lit(TsLit::Str("x".to_string()))));
    assert_eq!(print_expr(&old), print_expr(&new));
}

#[test]
fn an_optional_call_prints_question_dot_parens() {
    let member = TsExpr::Member {
        object: Box::new(id("o")),
        property: "track".to_string(),
    };
    let call = TsExpr::OptionalCall {
        callee: Box::new(member),
        args: vec![],
    };
    assert_eq!(print_expr(&call), "o.track?.()");
    // A member of an optional call is a plain member access, and `new` brackets it.
    let chained = TsExpr::Member {
        object: Box::new(call.clone()),
        property: "x".to_string(),
    };
    assert_eq!(print_expr(&chained), "o.track?.().x");
    let new = TsExpr::New {
        callee: Box::new(chained),
        args: vec![],
    };
    assert_eq!(print_expr(&new), "new (o.track?.().x)()");
    // A looser callee is bracketed.
    let sum = TsExpr::Binary {
        op: TsBinaryOp::Or,
        left: Box::new(id("a")),
        right: Box::new(id("b")),
    };
    let looser = TsExpr::OptionalCall {
        callee: Box::new(sum),
        args: vec![num("1")],
    };
    assert_eq!(print_expr(&looser), "(a || b)?.(1)");
}

/// A generator function expression prints its body one level deeper, `yield` as an
/// expression statement, `for await` over an async iterable, and brackets as a callee.
#[test]
fn an_async_generator_with_yield_and_for_await_prints_as_an_iife() {
    let generator = TsExpr::Function {
        is_async: true,
        is_generator: true,
        params: vec![TsParam::new("__s", None)],
        return_type: None,
        body: vec![TsStmt::for_await_of(
            "__e",
            id("__s"),
            TsStmt::block(
                vec![TsStmt::expr_stmt(TsExpr::Yield(Box::new(id("__e"))), None)],
                None,
            ),
            None,
        )],
    };
    let call = TsExpr::Call {
        callee: Box::new(generator),
        args: vec![id("src")],
    };
    assert_eq!(
        print_stmt(&TsStmt::expr_stmt(call.clone(), None), 0),
        "(async function* (__s) {\n  for await (const __e of __s) {\n    yield __e;\n  }\n})(src);\n"
    );
    assert_eq!(
        print_stmt(&TsStmt::expr_stmt(call, None), 1),
        "  (async function* (__s) {\n    for await (const __e of __s) {\n      yield __e;\n    }\n  })(src);\n"
    );
}

#[test]
fn a_plain_function_expression_and_a_bracketed_yield() {
    let function = TsExpr::Function {
        is_async: false,
        is_generator: false,
        params: vec![TsParam::new("a", Some(TsType::named("number")))],
        return_type: Some(TsType::named("number")),
        body: vec![TsStmt::return_stmt(Some(id("a")), None)],
    };
    assert_eq!(
        print_expr(&function),
        "function (a: number): number {\n  return a;\n}"
    );
    // `yield` binds looser than every operator, so it is bracketed as an operand.
    let yielded = TsExpr::Yield(Box::new(id("v")));
    let call = TsExpr::Call {
        callee: Box::new(id("f")),
        args: vec![yielded.clone()],
    };
    assert_eq!(print_expr(&call), "f(yield v)");
    let sum = TsExpr::Binary {
        op: TsBinaryOp::Add,
        left: Box::new(yielded.clone()),
        right: Box::new(num("1")),
    };
    assert_eq!(print_expr(&sum), "(yield v) + 1");
    let cast = TsExpr::As {
        expr: Box::new(yielded),
        ty: TsType::named("T"),
    };
    assert_eq!(print_expr(&cast), "(yield v) as T");
}

#[test]
fn a_prefix_increment_prints_before_its_operand() {
    let inc = TsExpr::Unary {
        op: TsUnaryOp::PreIncrement,
        expr: Box::new(id("__i")),
    };
    let test = TsExpr::Binary {
        op: TsBinaryOp::GreaterThanEq,
        left: Box::new(inc),
        right: Box::new(id("__n")),
    };
    assert_eq!(print_expr(&test), "++__i >= __n");
}

/// A `FormFieldSpecs` carrier prints its source text exactly, in argument position (1A.35a
/// part C): `__formDecode(__s, [{ name: "a", kind: "string", list: false, option: false }])`.
#[test]
fn a_form_field_specs_carrier_prints_its_text_verbatim_as_an_argument() {
    let specs = "[{ name: \"a\", kind: \"string\", list: false, option: false }]";
    let call = TsExpr::Call {
        callee: Box::new(id("__formDecode")),
        args: vec![
            id("__s"),
            TsExpr::VerbatimExpr(specs.to_string(), VerbatimOrigin::FormFieldSpecs),
        ],
    };
    assert_eq!(print_expr(&call), format!("__formDecode(__s, {specs})"));
}
