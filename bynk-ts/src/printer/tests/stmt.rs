//! Statement separation, control flow, comments and raw text.

use super::{case, id, lit, lt, num};
use crate::printer::{print, print_expr, print_stmt};
use crate::program::{
    TsBinaryOp, TsBindingName, TsDecl, TsDeclarator, TsExpr, TsLit, TsProgram, TsStmt, TsStmtKind,
    TsSwitchCase, TsType, TsTypeMember, TsUnaryOp, VerbatimOrigin,
};

/// Pins the readability policy's statement-separation guarantee (R7.5,
/// this module's own doc): every statement starts on its own generated
/// line.
#[test]
fn prints_every_statement_in_order() {
    let mut program = TsProgram::new();
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Contracts,
        "const a = 1;\n",
        None,
    ));
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Secrets,
        "const b = 2;\n",
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "const a = 1;\nconst b = 2;\n");
}

/// Pins the readability policy's statement-separation guarantee (R7.5,
/// this module's own doc) in its sharpest form: nothing requires
/// `Verbatim` text to be newline-terminated — the printer owns line
/// structure (R7.3), so it's the one that guarantees two statements
/// never share a generated line, not a `TsStmt::verbatim` caller
/// obligation nobody enforces (review of #1308, finding 2).
#[test]
fn a_statement_missing_its_own_trailing_newline_still_gets_its_own_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Contracts,
        "const a = 1;",
        None,
    ));
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Secrets,
        "const b = 2;",
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "const a = 1;\nconst b = 2;\n");
}

/// Production `Verbatim` content is rarely one line — `VerbatimOrigin::
/// NotYetConverted` (P7.6) wraps a whole generated document per
/// statement, so one statement routinely spans dozens of generated
/// lines. Neither of the two tests above exercised that shape (review
/// of #1312, finding 1) — this one confirms the readability policy's
/// real invariant (the *next* statement always starts on a fresh line)
/// holds for multi-line content too, not just the single-line text
/// those tests happened to use.
#[test]
fn a_multi_line_statement_still_starts_the_next_statement_on_a_fresh_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Contracts,
        "function a() {\n  return 1;\n}\n",
        None,
    ));
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Secrets,
        "const b = 2;\n",
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "function a() {\n  return 1;\n}\nconst b = 2;\n"
    );
}

/// `print` decides whether to append a trailing newline by checking the
/// whole *buffer*, not the statement's own text (review of #1312,
/// finding 2) — an empty statement's text changes nothing, so whether
/// it gets a line depends entirely on what's already in the buffer.
/// First in a program, the buffer is still empty, so the check fires
/// and the output opens with a blank line. Pinned here so this edge
/// stays a known, deliberate reading of the code rather than an
/// untested accident.
#[test]
fn an_empty_statement_first_in_the_program_yields_a_leading_blank_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::verbatim(VerbatimOrigin::Contracts, "", None));
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Secrets,
        "const b = 2;\n",
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "\nconst b = 2;\n");
}

/// The other half of the buffer-vs-statement-text distinction (review
/// of #1312, finding 2): an empty statement following one that already
/// ended its own text in `\n` contributes no line at all — the buffer
/// already ends in `\n`, so the check doesn't fire, and the empty
/// statement's own (non-)content and the next statement's text end up
/// on what reads as one generated line for the next statement alone.
#[test]
fn an_empty_statement_after_a_newline_terminated_one_contributes_no_line_of_its_own() {
    let mut program = TsProgram::new();
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Contracts,
        "const a = 1;\n",
        None,
    ));
    program.push(TsStmt::verbatim(VerbatimOrigin::Secrets, "", None));
    program.push(TsStmt::verbatim(
        VerbatimOrigin::RuntimeUse,
        "const c = 3;\n",
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "const a = 1;\nconst c = 3;\n");
}

#[test]
fn prints_a_const_statement_with_a_destructured_binding_and_a_type_cast() {
    let mut program = TsProgram::new();
    program.push(TsStmt::const_stmt(
        TsBindingName::ObjectPattern(vec!["events".to_string()]),
        None,
        TsExpr::As {
            // #1323: `Await` no longer auto-parenthesizes under `As` —
            // this file's own real content wraps it explicitly via
            // `Paren` (see `render_expr`'s own `As` arm doc).
            expr: Box::new(TsExpr::Paren(Box::new(TsExpr::Await(Box::new(
                TsExpr::Call {
                    callee: Box::new(TsExpr::Member {
                        object: Box::new(TsExpr::Ident("request".to_string())),
                        property: "json".to_string(),
                    }),
                    args: vec![],
                },
            ))))),
            ty: TsType::Object(vec![TsTypeMember::prop(
                "events",
                TsType::array(TsType::named("FanoutEvent")),
            )]),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "const { events } = (await request.json()) as { events: FanoutEvent[] };\n"
    );
}

#[test]
fn prints_if_without_braces_when_the_body_is_not_a_block() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_stmt(
        TsExpr::Unary {
            op: TsUnaryOp::Not,
            expr: Box::new(TsExpr::Call {
                callee: Box::new(TsExpr::Member {
                    object: Box::new(TsExpr::Ident("Array".to_string())),
                    property: "isArray".to_string(),
                }),
                args: vec![TsExpr::Ident("subs".to_string())],
            }),
        },
        TsStmt::continue_stmt(None),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "if (!Array.isArray(subs)) continue;\n");
}

/// Review of #1317/#1318, finding 2: a bare `Comment` as an `if`'s
/// brace-free body must not fall through to the top-level `//`-line
/// form — `if (cond) // text` comments out the rest of the physical
/// line, leaving `if` with no body at all (a parse error). Renders as
/// a block comment instead, which cannot swallow anything after it.
#[test]
fn a_comment_as_an_ifs_brace_free_body_renders_as_a_block_comment() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_stmt(
        TsExpr::Ident("cond".to_string()),
        TsStmt::comment("annotation", None),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "if (cond) /* annotation */\n");
}

#[test]
fn prints_a_for_of_loop_with_a_braced_body() {
    let mut program = TsProgram::new();
    program.push(TsStmt::for_of(
        "ev",
        TsExpr::Ident("events".to_string()),
        TsStmt::block(
            vec![TsStmt::return_stmt(
                Some(TsExpr::Ident("ev".to_string())),
                None,
            )],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "for (const ev of events) {\n  return ev;\n}\n"
    );
}

/// Arc E slice 7 (#1447): `TsStmtKind::For` — pins the exact C-style
/// header shape `ListInst`/`MapInst`'s own real deserialise-side element
/// loops need (`for (let i = 0; i < json.length; i++) { ... }`),
/// including the postfix `++` the printer appends over `name` itself
/// (see `TsStmtKind::For`'s own doc for why there is no separate
/// `update` field to pass).
#[test]
fn prints_a_c_style_for_loop_with_a_braced_body() {
    let mut program = TsProgram::new();
    program.push(TsStmt::for_stmt(
        "i",
        TsExpr::Lit(TsLit::Num("0".to_string())),
        TsExpr::Binary {
            op: TsBinaryOp::LessThan,
            left: Box::new(TsExpr::Ident("i".to_string())),
            right: Box::new(TsExpr::Member {
                object: Box::new(TsExpr::Ident("json".to_string())),
                property: "length".to_string(),
            }),
        },
        TsStmt::block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("item".to_string()), None)],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "for (let i = 0; i < json.length; i++) {\n  item;\n}\n"
    );
}

/// A `For` loop's own brace-free body falls back to the same inline
/// rendering `ForOf`'s own brace-free body already uses — exercised as
/// the *outer* statement, over a `Continue` body (not reachable from any
/// real `bynk-emit` content today, but a real, direct shape).
#[test]
fn prints_a_c_style_for_loops_brace_free_body_inline() {
    let mut program = TsProgram::new();
    program.push(TsStmt::for_stmt(
        "i",
        TsExpr::Lit(TsLit::Num("0".to_string())),
        TsExpr::Binary {
            op: TsBinaryOp::LessThan,
            left: Box::new(TsExpr::Ident("i".to_string())),
            right: Box::new(TsExpr::Ident("n".to_string())),
        },
        TsStmt::continue_stmt(None),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "for (let i = 0; i < n; i++) continue;\n");
}

/// Review of #1448, finding 1: the previous test above pins a brace-free
/// `For` as the *outer* statement, which renders through `render_stmt`'s
/// own dedicated `For` arm, not the `render_inline_stmt` fallback this
/// slice's own `| TsStmtKind::For { .. }` line actually added. That
/// fallback only fires when a `For` is itself the brace-free body of an
/// ENCLOSING `if`/`for...of`/`For` — exercised directly here, nesting a
/// brace-free `For` as an `if`'s own brace-free branch.
#[test]
fn prints_a_brace_free_for_loop_nested_as_an_ifs_own_brace_free_body() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_stmt(
        TsExpr::Ident("cond".to_string()),
        TsStmt::for_stmt(
            "i",
            TsExpr::Lit(TsLit::Num("0".to_string())),
            TsExpr::Binary {
                op: TsBinaryOp::LessThan,
                left: Box::new(TsExpr::Ident("i".to_string())),
                right: Box::new(TsExpr::Ident("n".to_string())),
            },
            TsStmt::continue_stmt(None),
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "if (cond) for (let i = 0; i < n; i++) continue;\n"
    );
}

#[test]
fn prints_a_try_catch_on_the_shared_closing_brace_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::try_catch(
        TsStmt::block(
            vec![TsStmt::expr_stmt(
                TsExpr::Await(Box::new(TsExpr::Call {
                    callee: Box::new(TsExpr::Ident("deliverEvent".to_string())),
                    args: vec![TsExpr::Ident("binding".to_string())],
                })),
                None,
            )],
            None,
        ),
        Some("e"),
        TsStmt::block(
            vec![TsStmt::expr_stmt(
                TsExpr::Call {
                    callee: Box::new(TsExpr::Member {
                        object: Box::new(TsExpr::Ident("console".to_string())),
                        property: "error".to_string(),
                    }),
                    args: vec![TsExpr::Lit(TsLit::Str("failed".to_string()))],
                },
                None,
            )],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "try {\n  await deliverEvent(binding);\n} catch (e) {\n  console.error(\"failed\");\n}\n"
    );
}

/// #1486: `no_blank_before` suppresses the automatic blank line before
/// exactly the statement that carries it — a `const`/`function` pair
/// neither an import, a comment, a `ReExportAll`, nor `Verbatim`, so
/// none of the existing exemptions apply; without this field the two
/// would print with an unwanted blank between them (confirmed by
/// temporarily reverting the field during this same change — the
/// printer's own default policy really does insert one here). A third,
/// ordinary statement after it confirms the field is scoped to the one
/// carrying it, not sticky for the rest of the program.
#[test]
fn no_blank_before_suppresses_exactly_the_next_statements_own_blank() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ConstDecl {
            name: "__FooRegistry".to_string(),
            ty: None,
            init: TsExpr::Lit(TsLit::Null),
        },
        None,
    ));
    let mut zero_fn = TsStmt::decl(
        TsDecl::Function {
            name: "__zeroOfFooState".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: Vec::new(),
            is_async: false,
            inline: true,
        },
        None,
    );
    zero_fn.no_blank_before = true;
    program.push(zero_fn);
    program.push(TsStmt::decl(
        TsDecl::ConstDecl {
            name: "c".to_string(),
            ty: None,
            init: TsExpr::Lit(TsLit::Null),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "const __FooRegistry = null;\nfunction __zeroOfFooState() {  }\n\nconst c = null;\n"
    );
}

/// Coverage gap named in review of #1314, finding 4: `Let` had no test
/// anywhere, including its distinct `init: None` branch (`Const` always
/// has an initialiser; `Let` is the one new statement kind that can
/// omit one).
#[test]
fn prints_a_let_statement_with_no_initialiser() {
    let mut program = TsProgram::new();
    program.push(TsStmt::let_stmt(
        TsBindingName::Ident("subs".to_string()),
        None,
        None,
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "let subs;\n");
}

/// `TsStmtKind::Comment`, added for Arc C's own first real conversion
/// slice (#1317). A multi-line comment (embedded `\n`) prints one
/// `// `-prefixed line per real line.
#[test]
fn prints_a_comment_one_prefixed_line_per_embedded_newline() {
    let mut program = TsProgram::new();
    program.push(TsStmt::comment(
        "Generated by bynk — do not edit by hand.\nSecond line.",
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "// Generated by bynk — do not edit by hand.\n// Second line.\n"
    );
}

/// Two adjacent top-level `Comment` statements get no blank line
/// between them — the same exception already established for two
/// adjacent `import`s, matching `events_fanout.rs`'s own real two-line
/// header banner (built as two separate `Comment` statements, not one
/// with an embedded newline).
#[test]
fn no_blank_line_between_two_adjacent_comment_statements() {
    let mut program = TsProgram::new();
    program.push(TsStmt::comment(
        "Generated by bynk — do not edit by hand.",
        None,
    ));
    program.push(TsStmt::comment("Second line.", None));
    program.push(TsStmt::decl(
        TsDecl::Interface {
            name: "A".to_string(),
            type_params: Vec::new(),
            members: vec![],
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "// Generated by bynk — do not edit by hand.\n// Second line.\n\ninterface A {\n}\n"
    );
}

/// Coverage gap named in review of #1314, finding 4: the blank-line-
/// between-top-level-declarations policy was never tested for the
/// mixed `Verbatim` + real-`Decl` case — the case that actually keeps
/// every P7.6 fixture's zero-diff claim true today, since every P7.6
/// construction site is all-`Verbatim`. Pins both halves of the rule's
/// asymmetry: no blank line is added *after* a `Verbatim` statement
/// (P7.7's own boundary — its content's own trailing spacing isn't the
/// printer's decision), but a blank line *is* added after a real
/// `Decl` even when `Verbatim` follows it.
#[test]
fn no_blank_line_after_verbatim_but_one_before_it() {
    let mut program = TsProgram::new();
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Contracts,
        "const legacy = 1;\n",
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::Interface {
            name: "A".to_string(),
            type_params: Vec::new(),
            members: vec![],
        },
        None,
    ));
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Secrets,
        "const trailing = 2;\n",
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "const legacy = 1;\ninterface A {\n}\n\nconst trailing = 2;\n"
    );
}

/// Coverage gap named in review of #1314, finding 4: nothing exercised
/// `render_block_body`'s own graceful-degradation path — its doc
/// comment promises a single non-`Block` statement still renders
/// sensibly as a one-statement body rather than panicking, but no test
/// ever passed one. `TryCatch` is the real caller that could hit this
/// (its `try_block`/`catch_block` are typed as a bare `TsStmt`, not
/// required to be a `Block`).
#[test]
fn a_try_block_that_is_not_a_block_statement_still_prints_as_a_braced_body() {
    let mut program = TsProgram::new();
    program.push(TsStmt::try_catch(
        TsStmt::expr_stmt(
            TsExpr::Call {
                callee: Box::new(TsExpr::Ident("risky".to_string())),
                args: vec![],
            },
            None,
        ),
        Some("e"),
        TsStmt::expr_stmt(
            TsExpr::Call {
                callee: Box::new(TsExpr::Ident("handle".to_string())),
                args: vec![TsExpr::Ident("e".to_string())],
            },
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "try {\n  risky();\n} catch (e) {\n  handle(e);\n}\n"
    );
}

/// Coverage gap named in review of #1314, finding 4: `render_inline_stmt`'s
/// shared fallback arm (finding 3's fix — explicit variants, not a
/// wildcard) was never actually exercised by a test; every existing
/// brace-free `if`/`for...of` body used `Continue`/`Return`/`ExprStmt`,
/// which each have their own dedicated inline arm.
#[test]
fn a_brace_free_if_body_that_is_not_one_of_the_dedicated_inline_kinds_still_prints() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_stmt(
        TsExpr::Ident("cond".to_string()),
        TsStmt::const_stmt(
            TsBindingName::Ident("x".to_string()),
            None,
            TsExpr::Lit(TsLit::Num("1".to_string())),
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "if (cond) const x = 1;\n");
}

#[test]
fn a_compound_assignment_prints_as_a_statement() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let add = TsExpr::AddAssign {
        target: Box::new(id("s")),
        value: Box::new(TsExpr::Call {
            callee: Box::new(id("f")),
            args: vec![id("x")],
        }),
    };
    assert_eq!(print_expr(&add), "s += f(x)");
    let stmt = TsStmt::expr_stmt(add, None);
    assert_eq!(print_stmt(&stmt, 0), "s += f(x);\n");
}

/// #1321's own real gap beyond the accepted proposal's five: ES2019's
/// optional catch binding (`emit_http_sum_wrapper`'s own `} catch {`,
/// no `(e)` at all).
#[test]
fn prints_a_parameterless_catch() {
    let mut program = TsProgram::new();
    program.push(TsStmt::try_catch(
        TsStmt::block(vec![], None),
        None::<String>,
        TsStmt::block(vec![], None),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "try {\n} catch {\n}\n");
}

/// #1323's own largest gap: `switch (<discriminant>) { <cases> }`. A
/// non-`default` `case` is `{ }`-blocked; `default` is not — pinned
/// against `workers_entry.rs`'s own real internal-dispatch shape.
#[test]
fn prints_a_switch_with_a_braced_case_and_an_unbraced_default() {
    let mut program = TsProgram::new();
    program.push(TsStmt::switch_stmt(
        TsExpr::Ident("servicePath".to_string()),
        vec![
            TsSwitchCase {
                labels: vec![TsExpr::Lit(TsLit::Str("orders".to_string()))],
                body: vec![TsStmt::return_stmt(None, None)],
                default_braced: false,
                case_braced: true,
                span: None,
            },
            TsSwitchCase {
                labels: vec![],
                body: vec![TsStmt::expr_stmt(
                    TsExpr::Call {
                        callee: Box::new(TsExpr::Member {
                            object: Box::new(TsExpr::Ident("console".to_string())),
                            property: "log".to_string(),
                        }),
                        args: vec![],
                    },
                    None,
                )],
                default_braced: false,
                case_braced: true,
                span: None,
            },
        ],
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "switch (servicePath) {\n  case \"orders\": {\n    return;\n  }\n  default:\n    console.log();\n}\n"
    );
}

/// Arc C, slice 33 (`tests_emit.rs` slice C, #1401): `TsSwitchCase.
/// default_braced` — `emit_stub_class`'s own `ReturnsEach` dispatch
/// braces its `default` case, unlike `workers_entry.rs`'s own unbraced
/// one pinned just above.
#[test]
fn prints_a_switch_with_a_braced_default() {
    let mut program = TsProgram::new();
    program.push(TsStmt::switch_stmt(
        TsExpr::Ident("__k".to_string()),
        vec![TsSwitchCase {
            labels: vec![],
            body: vec![TsStmt::expr_stmt(TsExpr::Ident("x".to_string()), None)],
            default_braced: true,
            case_braced: true,
            span: None,
        }],
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "switch (__k) {\n  default: {\n    x;\n  }\n}\n"
    );
}

/// Arc E slice 6 (#1445): `TsSwitchCase.case_braced` — the mirror-image
/// gap `default_braced` left open. `emit_sum_codec`'s own payload-free
/// variant case is unbraced right beside a braced payload-carrying
/// sibling in the *same* switch, pinned against `212_json_codec`'s own
/// mixed `Status` fixture (`case "Pending": return { kind: "Pending"
/// };` then `case "Shipped": { ... }`).
#[test]
fn prints_a_switch_with_an_unbraced_case_beside_a_braced_one() {
    let mut program = TsProgram::new();
    program.push(TsStmt::switch_stmt(
        TsExpr::Ident("kind".to_string()),
        vec![
            TsSwitchCase {
                labels: vec![TsExpr::Lit(TsLit::Str("Pending".to_string()))],
                body: vec![TsStmt::return_stmt(
                    Some(TsExpr::Ident("a".to_string())),
                    None,
                )],
                default_braced: false,
                case_braced: false,
                span: None,
            },
            TsSwitchCase {
                labels: vec![TsExpr::Lit(TsLit::Str("Shipped".to_string()))],
                body: vec![TsStmt::return_stmt(
                    Some(TsExpr::Ident("b".to_string())),
                    None,
                )],
                default_braced: false,
                case_braced: true,
                span: None,
            },
        ],
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "switch (kind) {\n  case \"Pending\":\n    return a;\n  case \"Shipped\": {\n    return b;\n  }\n}\n"
    );
}

/// #1353's own real gap: `bynk_ts::TsStmtKind::Throw`, added for
/// `emit_contract_guarded_body`'s own real `throw __e;` sites. Review of
/// #1354, finding 1: every real call site today reaches this only
/// through an `InlineBlock` (`render_stmt(out, stmt, 0)`), so the
/// top-level, non-inline `render_stmt` arm's own `indent(depth)` at a
/// nonzero depth was untested — pinned directly here, mirroring
/// `Return`'s own shape exactly.
#[test]
fn prints_a_throw_statement_at_a_nested_depth() {
    let stmt = TsStmt::throw_stmt(TsExpr::Ident("__e".to_string()), None);
    assert_eq!(print_stmt(&stmt, 2), "    throw __e;\n");
}

/// #1353's own real gap, byte-for-byte: the whole contract-guard shape
/// `emit_contract_guarded_body` builds (`if (!(pred)) { const __e = ...;
/// __e.name = ...; throw __e; }`) — an `If` over an `InlineBlock` of a
/// `Const`/`Assign`/`Throw` trio — asserted as one exact string. Review
/// of #1354, finding 1: no existing test (fixture, `contract_behaviour.
/// rs`, `source_map.rs`) asserts this shape's own bytes; they only
/// `contains`-check a runtime message or a generated line number, none
/// would catch a missing space, a reordered statement, or a lost
/// indent.
#[test]
fn prints_a_contract_guard_if_stmt() {
    let cond = TsExpr::Unary {
        op: TsUnaryOp::Not,
        expr: Box::new(TsExpr::Paren(Box::new(TsExpr::Binary {
            op: TsBinaryOp::GreaterThan,
            left: Box::new(TsExpr::Ident("n".to_string())),
            right: Box::new(TsExpr::Lit(TsLit::Num("0".to_string()))),
        }))),
    };
    let new_error = TsExpr::New {
        callee: Box::new(TsExpr::Ident("Error".to_string())),
        args: vec![TsExpr::template_lit(
            vec!["contract violated: precondition \\`positive\\` of scale (n=${n})".to_string()],
            Vec::new(),
        )],
    };
    let const_e = TsStmt::const_stmt(
        TsBindingName::Ident("__e".to_string()),
        None,
        new_error,
        None,
    );
    let assign_name = TsStmt::assign(
        TsExpr::Member {
            object: Box::new(TsExpr::Ident("__e".to_string())),
            property: "name".to_string(),
        },
        TsExpr::Lit(TsLit::Str("BynkContractError".to_string())),
        None,
    );
    let throw_e = TsStmt::throw_stmt(TsExpr::Ident("__e".to_string()), None);
    let then_branch = TsStmt::inline_block(vec![const_e, assign_name, throw_e], None);
    let if_stmt = TsStmt::if_stmt(cond, then_branch, None);
    assert_eq!(
        print_stmt(&if_stmt, 1),
        "  if (!(n > 0)) { const __e = new Error(`contract violated: precondition \\`positive\\` of scale (n=${n})`); __e.name = \"BynkContractError\"; throw __e; }\n"
    );
}

/// #1323's own real gap: `if`'s own `else` branch, printed on a fresh
/// line at the `if`'s own indent, then following the same block-vs-
/// inline rule the `if` itself does — `workers_entry.rs`'s own real
/// queue-consumer ack/retry dispatch.
#[test]
fn prints_an_if_else_with_an_inline_then_and_an_inline_block_else() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_else_stmt(
        TsExpr::Binary {
            op: TsBinaryOp::StrictEq,
            left: Box::new(TsExpr::Member {
                object: Box::new(TsExpr::Ident("result".to_string())),
                property: "tag".to_string(),
            }),
            right: Box::new(TsExpr::Lit(TsLit::Str("Ack".to_string()))),
        },
        TsStmt::expr_stmt(
            TsExpr::Call {
                callee: Box::new(TsExpr::Member {
                    object: Box::new(TsExpr::Ident("msg".to_string())),
                    property: "ack".to_string(),
                }),
                args: vec![],
            },
            None,
        ),
        TsStmt::inline_block(
            vec![TsStmt::expr_stmt(
                TsExpr::Call {
                    callee: Box::new(TsExpr::Member {
                        object: Box::new(TsExpr::Ident("msg".to_string())),
                        property: "retry".to_string(),
                    }),
                    args: vec![],
                },
                None,
            )],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "if (result.tag === \"Ack\") msg.ack();\nelse { msg.retry(); }\n"
    );
}

/// #1323's own real gap: a `TryCatch`'s own `catch` body can be an
/// `InlineBlock` too — the braces stay on their own lines (this shape's
/// usual convention), but the content packs onto one compact line.
/// `workers_entry.rs`'s own real queue-consumer catch clause.
#[test]
fn a_try_catchs_own_catch_block_can_be_an_inline_block() {
    let mut program = TsProgram::new();
    program.push(TsStmt::try_catch(
        TsStmt::block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("work".to_string()), None)],
            None,
        ),
        Some("e"),
        TsStmt::inline_block(
            vec![
                TsStmt::expr_stmt(
                    TsExpr::Call {
                        callee: Box::new(TsExpr::Member {
                            object: Box::new(TsExpr::Ident("console".to_string())),
                            property: "error".to_string(),
                        }),
                        args: vec![TsExpr::Ident("e".to_string())],
                    },
                    None,
                ),
                TsStmt::expr_stmt(
                    TsExpr::Call {
                        callee: Box::new(TsExpr::Member {
                            object: Box::new(TsExpr::Ident("msg".to_string())),
                            property: "retry".to_string(),
                        }),
                        args: vec![],
                    },
                    None,
                ),
            ],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "try {\n  work;\n} catch (e) {\n  console.error(e); msg.retry();\n}\n"
    );
}

/// `TsStmtKind::TryCatch` with an optional `catch` and a `finally` (1A.21, #3722,
/// Decision C; reused by 1A.32): `try`/`catch`, `try`/`finally` and
/// `try`/`catch`/`finally`, with and without a catch binding.
#[test]
fn a_try_prints_catch_finally_or_both() {
    let work = || {
        TsStmt::block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("work".to_string()), None)],
            None,
        )
    };
    let handle = || {
        TsStmt::block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("handle".to_string()), None)],
            None,
        )
    };
    let tidy = || {
        TsStmt::block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("tidy".to_string()), None)],
            None,
        )
    };
    let text = |stmt: TsStmt| {
        let mut program = TsProgram::new();
        program.push(stmt);
        print(&program, "x.bynk", "", "x.ts").text
    };
    assert_eq!(
        text(TsStmt::try_catch(work(), Some("e"), handle(), None)),
        "try {\n  work;\n} catch (e) {\n  handle;\n}\n"
    );
    assert_eq!(
        text(TsStmt::try_finally(work(), tidy(), None)),
        "try {\n  work;\n} finally {\n  tidy;\n}\n"
    );
    assert_eq!(
        text(TsStmt::try_catch_finally(
            work(),
            Some("e"),
            handle(),
            tidy(),
            None
        )),
        "try {\n  work;\n} catch (e) {\n  handle;\n} finally {\n  tidy;\n}\n"
    );
    assert_eq!(
        text(TsStmt::try_catch_finally(
            work(),
            None::<String>,
            handle(),
            tidy(),
            None
        )),
        "try {\n  work;\n} catch {\n  handle;\n} finally {\n  tidy;\n}\n"
    );
}

/// A `try` with neither a `catch` nor a `finally` is a syntax error, so the printer
/// refuses it.
#[test]
#[should_panic(expected = "needs a `catch` or a `finally`")]
fn a_bare_try_is_refused() {
    let mut program = TsProgram::new();
    program.push(TsStmt {
        kind: TsStmtKind::TryCatch {
            try_block: Box::new(TsStmt::block(vec![], None)),
            catch_param: None,
            catch_block: None,
            finally_block: None,
        },
        span: None,
        nested_map: None,
        no_blank_before: false,
        nested_map_source_id: 0,
        unmapped: false,
    });
    let _ = print(&program, "x.bynk", "", "x.ts");
}

/// #1323's own real gap, found implementing `workers_entry.rs`: a bare
/// blank line usable at any nesting depth, distinct from `print()`'s
/// own top-level-only policy.
#[test]
fn a_blank_statement_prints_one_empty_line_inside_a_nested_block() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_stmt(
        TsExpr::Ident("cond".to_string()),
        TsStmt::block(
            vec![
                TsStmt::expr_stmt(TsExpr::Ident("a".to_string()), None),
                TsStmt::blank(None),
                TsStmt::expr_stmt(TsExpr::Ident("b".to_string()), None),
            ],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "if (cond) {\n  a;\n\n  b;\n}\n");
}

/// Review of #1324, finding 2: a `Blank` used as an `if`'s brace-free
/// body used to render as a bare newline, silently letting the very
/// next statement in the enclosing block become the `if`'s own body —
/// now it prints an honest empty statement (`;`) that can't swallow
/// anything after it.
#[test]
fn a_blank_if_body_prints_an_empty_statement_not_a_swallowing_newline() {
    // Nested inside a `Block`, not two top-level program statements —
    // `print`'s own blank-line-between-statements policy only applies
    // between top-level statements (see its own doc comment), so a
    // top-level pair would mask the swallowing bug this test exists to
    // catch: the real hazard is two statements sharing one physical
    // line with nothing separating them, exactly what `render_stmt`'s
    // `Block` arm produces with no blank-line insertion of its own.
    let mut program = TsProgram::new();
    program.push(TsStmt::block(
        vec![
            TsStmt::if_stmt(TsExpr::Ident("cond".to_string()), TsStmt::blank(None), None),
            TsStmt::expr_stmt(
                TsExpr::Call {
                    callee: Box::new(TsExpr::Ident("nextStatement".to_string())),
                    args: vec![],
                },
                None,
            ),
        ],
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "{\n  if (cond) ;\n  nextStatement();\n}\n");
}

#[test]
fn prints_a_postfix_increment_statement() {
    let mut program = TsProgram::new();
    program.push(TsStmt::increment(TsExpr::Ident("passed".to_string()), None));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "passed++;\n");
}

/// An `Increment` inside an `InlineBlock` renders correctly through
/// `render_inline_stmt`'s fallback — `emit_test_main`'s own real
/// `{ passed++; console.log(...); }` shape.
#[test]
fn a_postfix_increment_renders_correctly_inside_an_inline_block() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_stmt(
        TsExpr::Ident("cond".to_string()),
        TsStmt::inline_block(
            vec![
                TsStmt::increment(TsExpr::Ident("passed".to_string()), None),
                TsStmt::expr_stmt(TsExpr::Ident("next".to_string()), None),
            ],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "if (cond) { passed++; next; }\n");
}

/// `same_line_else` with a `Block` then-branch — `} else {` on one
/// physical line, distinct from the fresh-line default pinned elsewhere
/// in this module.
#[test]
fn same_line_else_puts_the_else_keyword_after_the_closing_brace() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_else_same_line_stmt(
        TsExpr::Ident("cond".to_string()),
        TsStmt::block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("a".to_string()), None)],
            None,
        ),
        TsStmt::block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("b".to_string()), None)],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "if (cond) {\n  a;\n} else {\n  b;\n}\n");
}

/// `same_line_else` with `InlineBlock` branches on both sides —
/// `emit_test_main`'s own real `if (r.pass) { ... } else { ... }` shape,
/// entirely on one generated line.
#[test]
fn same_line_else_with_inline_block_branches_stays_on_one_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_else_same_line_stmt(
        TsExpr::Ident("cond".to_string()),
        TsStmt::inline_block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("a".to_string()), None)],
            None,
        ),
        TsStmt::inline_block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("b".to_string()), None)],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "if (cond) { a; } else { b; }\n");
}

/// `same_line_else` with a brace-free `then_branch` falls back to the
/// ordinary fresh-line rendering — nothing real needs `<inline-stmt>
/// else {`, and the printer doesn't claim to support it (see
/// `TsStmtKind::If`'s own doc).
#[test]
fn same_line_else_with_a_brace_free_then_branch_falls_back_to_fresh_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::if_else_same_line_stmt(
        TsExpr::Ident("cond".to_string()),
        TsStmt::continue_stmt(None),
        TsStmt::block(
            vec![TsStmt::expr_stmt(TsExpr::Ident("b".to_string()), None)],
            None,
        ),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "if (cond) continue;\nelse {\n  b;\n}\n");
}

/// #1333: `print_stmt` prints a `TsStmtKind::DocComment` as a real JSDoc
/// block, matching `emit_doc_block`'s own real multi-line shape
/// (`137_agent_instantiation_workers/expected/workers/demo-counter/
/// handlers.ts`'s own real header comment).
#[test]
fn print_stmt_renders_a_multi_line_doc_comment() {
    let stmt = TsStmt::doc_comment(
        "A minimal stateful agent in the bundle target: instantiation lowers through the\ngenerated factory, the method call is a direct call, and state persists per key\nacross calls within a session.",
        None,
    );
    assert_eq!(
        print_stmt(&stmt, 0),
        "/**\n \
         * A minimal stateful agent in the bundle target: instantiation lowers through the\n \
         * generated factory, the method call is a direct call, and state persists per key\n \
         * across calls within a session.\n \
         */\n"
    );
}

/// #1333: a literal `*/` inside doc text escapes to `*\/`, matching
/// `emit_doc_block`'s own pre-conversion behaviour exactly (issue
/// #720 — an unescaped `*/` would otherwise close the comment early
/// and let trailing text land as executable top-level TypeScript).
#[test]
fn print_stmt_escapes_a_literal_comment_terminator_inside_doc_text() {
    let stmt = TsStmt::doc_comment("docs */ ; (globalThis as any).PWNED = true; /*", None);
    let printed = print_stmt(&stmt, 0);
    assert!(!printed.contains("*/ ;"), "unescaped terminator: {printed}");
    assert_eq!(
        printed,
        "/**\n * docs *\\/ ; (globalThis as any).PWNED = true; /*\n */\n"
    );
}

/// #1333: a blank line inside doc text prints as a bare ` *`, no
/// trailing space — distinct from a non-blank line's own ` * <line>`.
#[test]
fn print_stmt_renders_a_blank_doc_line_as_a_bare_star() {
    let stmt = TsStmt::doc_comment("first paragraph\n\nsecond paragraph", None);
    assert_eq!(
        print_stmt(&stmt, 0),
        "/**\n * first paragraph\n *\n * second paragraph\n */\n"
    );
}

/// #1333: `print_stmt`'s own `depth` parameter indents every line of
/// the JSDoc block, matching `render_stmt`'s own 2-space-per-level
/// convention — `emit_doc_block`'s real callers pass `INDENT_STEP`
/// (2 raw spaces = depth 1) for a nested doc comment.
#[test]
fn print_stmt_indents_a_doc_comment_at_depth() {
    let stmt = TsStmt::doc_comment("a method", None);
    assert_eq!(print_stmt(&stmt, 1), "  /**\n   * a method\n   */\n");
}

/// #1337: `TsStmtKind::Raw` prints its own text exactly as given — no
/// leading indent (unlike every other statement kind, whose own
/// `render_stmt` arm prefixes `indent(depth)`), no added semicolon or
/// braces. `emit_method`'s own opaque `lower.rs`-sourced body is
/// already fully, absolutely indented by the time it's captured into
/// one `Raw` node, so the printer must contribute nothing further —
/// the same reasoning `Verbatim` already established for pre-rendered
/// content, `Raw`'s own doc explains why it's a distinct kind.
#[test]
fn print_stmt_renders_raw_text_verbatim_with_no_added_indent_or_punctuation() {
    let stmt = TsStmt::raw("    return x + 1;\n", None);
    // depth is passed but deliberately has no effect on Raw's own output.
    assert_eq!(print_stmt(&stmt, 3), "    return x + 1;\n");
}

/// #1337: multi-line `Raw` text (the real shape — a whole function
/// body, not one line) passes through with every embedded line intact,
/// confirming the printer doesn't split, re-indent, or otherwise
/// interpret it.
#[test]
fn print_stmt_renders_multi_line_raw_text_unchanged() {
    let stmt = TsStmt::raw(
        "    const r = Uuid.of(crypto.randomUUID());\n    return r.value;\n",
        None,
    );
    assert_eq!(
        print_stmt(&stmt, 0),
        "    const r = Uuid.of(crypto.randomUUID());\n    return r.value;\n"
    );
}

/// 1A.13: labels sharing one body print stacked, the brace on the last, as
/// an or-pattern's `match` does today.
#[test]
fn shared_labels_print_stacked_with_the_brace_on_the_last() {
    let stmt = TsStmt::switch_stmt(
        id("__d"),
        vec![
            case(
                vec![lit("A"), lit("B"), lit("C")],
                vec![TsStmt::return_stmt(
                    Some(TsExpr::Lit(TsLit::Num("1".to_string()))),
                    None,
                )],
                None,
            ),
            case(
                vec![],
                vec![TsStmt::return_stmt(
                    Some(TsExpr::Lit(TsLit::Num("2".to_string()))),
                    None,
                )],
                None,
            ),
        ],
        None,
    );
    assert_eq!(
        print_stmt(&stmt, 0),
        "switch (__d) {\n  case \"A\":\n  case \"B\":\n  case \"C\": {\n    return 1;\n  }\n  default: {\n    return 2;\n  }\n}\n"
    );
}

/// 1A.13: shared labels over an unbraced body stack the same way.
#[test]
fn shared_labels_over_an_unbraced_body() {
    let mut shared = case(
        vec![lit("A"), lit("B")],
        vec![TsStmt::return_stmt(
            Some(TsExpr::Lit(TsLit::Num("1".to_string()))),
            None,
        )],
        None,
    );
    shared.case_braced = false;
    let stmt = TsStmt::switch_stmt(id("k"), vec![shared], None);
    assert_eq!(
        print_stmt(&stmt, 0),
        "switch (k) {\n  case \"A\":\n  case \"B\":\n    return 1;\n}\n"
    );
}

/// 1A.14: an array-destructuring pattern; an empty name is a hole.
#[test]
fn an_array_pattern_prints_holes_as_empty_entries() {
    let init = TsExpr::Await(Box::new(id("p")));
    let named = TsStmt::const_stmt(
        TsBindingName::ArrayPattern(vec!["a".to_string(), "b".to_string()]),
        None,
        init.clone(),
        None,
    );
    assert_eq!(print_stmt(&named, 0), "const [a, b] = await p;\n");
    let hole = TsStmt::const_stmt(
        TsBindingName::ArrayPattern(vec![String::new(), "b".to_string()]),
        None,
        init,
        None,
    );
    assert_eq!(print_stmt(&hole, 0), "const [, b] = await p;\n");
}

/// `break;` ends a case body on its own line, and prints on one line inside an inline block
/// and a compact statement list (1A.32b).
#[test]
fn a_break_statement_prints_in_block_inline_and_compact_bodies() {
    let case = |body: Vec<TsStmt>| TsSwitchCase {
        labels: vec![TsExpr::Lit(TsLit::Num("0".to_string()))],
        body,
        default_braced: false,
        case_braced: false,
        span: None,
    };
    let call = || {
        TsStmt::expr_stmt(
            TsExpr::Call {
                callee: Box::new(id("f")),
                args: Vec::new(),
            },
            None,
        )
    };
    let switch = TsStmt::switch_stmt(
        id("x"),
        vec![case(vec![call(), TsStmt::break_stmt(None)])],
        None,
    );
    assert_eq!(
        print_stmt(&switch, 0),
        "switch (x) {\n  case 0:\n    f();\n    break;\n}\n"
    );
    let inline = TsStmt::inline_block(vec![call(), TsStmt::break_stmt(None)], None);
    assert_eq!(print_stmt(&inline, 0), "{ f(); break; }\n");
    let guarded = TsStmt::if_stmt(id("c"), TsStmt::break_stmt(None), None);
    assert_eq!(print_stmt(&guarded, 0), "if (c) break;\n");
    let block = TsStmt::block(vec![TsStmt::break_stmt(None)], None);
    assert_eq!(print_stmt(&block, 0), "{\n  break;\n}\n");
}

/// `while (cond) { … }`, braced as `for...of`'s body is, and inline for a bare statement.
#[test]
fn a_while_loop_prints_its_body_braced_or_inline() {
    let braced = TsStmt::while_stmt(
        lt(id("i"), num("3")),
        TsStmt::block(vec![TsStmt::increment(id("i"), None)], None),
        None,
    );
    assert_eq!(print_stmt(&braced, 0), "while (i < 3) {\n  i++;\n}\n");
    assert_eq!(print_stmt(&braced, 1), "  while (i < 3) {\n    i++;\n  }\n");
    let inline = TsStmt::while_stmt(id("go"), TsStmt::break_stmt(None), None);
    assert_eq!(print_stmt(&inline, 0), "while (go) break;\n");
}

/// A label continues its statement's line: `label: {` and `label: while (true) {`, and a
/// labelled `continue` / `break` names it.
#[test]
fn a_labelled_statement_and_its_jumps_print_on_the_label_line() {
    let block = TsStmt::labelled(
        "out",
        TsStmt::block(vec![TsStmt::break_label_stmt("out", None)], None),
        None,
    );
    assert_eq!(print_stmt(&block, 0), "out: {\n  break out;\n}\n");
    let looped = TsStmt::labelled(
        "LOOP",
        TsStmt::while_stmt(
            TsExpr::Lit(TsLit::Bool(true)),
            TsStmt::block(vec![TsStmt::continue_label_stmt("LOOP", None)], None),
            None,
        ),
        None,
    );
    assert_eq!(
        print_stmt(&looped, 1),
        "  LOOP: while (true) {\n    continue LOOP;\n  }\n"
    );
    // A bare `continue` / `break` still prints without a label.
    assert_eq!(print_stmt(&TsStmt::continue_stmt(None), 0), "continue;\n");
    assert_eq!(print_stmt(&TsStmt::break_stmt(None), 0), "break;\n");
}

/// A label on a statement inside an inline branch nests at the real depth.
#[test]
fn a_labelled_loop_inside_an_inline_block_keeps_its_depth() {
    let inner = TsStmt::labelled(
        "L",
        TsStmt::while_stmt(
            id("c"),
            TsStmt::block(vec![TsStmt::continue_label_stmt("L", None)], None),
            None,
        ),
        None,
    );
    let outer = TsStmt::if_stmt(id("a"), inner, None);
    assert_eq!(
        print_stmt(&outer, 1),
        "  if (a) L: while (c) {\n    continue L;\n  }\n"
    );
}

#[test]
fn a_let_list_prints_each_declarator() {
    let plain = TsStmt::let_list(vec![TsDeclarator::new("a"), TsDeclarator::new("b")], None);
    assert_eq!(print_stmt(&plain, 0), "let a, b;\n");
    let mixed = TsStmt::let_list(
        vec![
            TsDeclarator::new("a").typed(TsType::named("number")),
            TsDeclarator::new("b").definite(TsType::named("T")),
            TsDeclarator::new("c").init(num("1")),
        ],
        None,
    );
    assert_eq!(print_stmt(&mixed, 1), "  let a: number, b!: T, c = 1;\n");
}

/// `for await` awaits, whatever its body does; a `while`, a label and a `let` list are
/// walked for an `await` in their expressions.
#[test]
fn the_new_statements_are_walked_for_awaits() {
    use crate::expr_contains_await;
    let awaiting = || TsExpr::Await(Box::new(id("p")));
    let for_await = TsStmt::for_await_of("e", id("s"), TsStmt::block(vec![], None), None);
    let wrap = |stmt: TsStmt| TsExpr::Function {
        is_async: true,
        is_generator: false,
        params: vec![],
        return_type: None,
        body: vec![stmt],
    };
    assert!(expr_contains_await(&wrap(for_await)));
    let in_cond = TsStmt::while_stmt(awaiting(), TsStmt::block(vec![], None), None);
    assert!(expr_contains_await(&wrap(in_cond)));
    let in_label = TsStmt::labelled(
        "L",
        TsStmt::while_stmt(id("c"), TsStmt::expr_stmt(awaiting(), None), None),
        None,
    );
    assert!(expr_contains_await(&wrap(in_label)));
    let in_let = TsStmt::let_list(vec![TsDeclarator::new("a").init(awaiting())], None);
    assert!(expr_contains_await(&wrap(in_let)));
    assert!(!expr_contains_await(&wrap(TsStmt::let_list(
        vec![TsDeclarator::new("a")],
        None
    ))));
    assert!(expr_contains_await(&TsExpr::Sequence(vec![
        id("a"),
        awaiting()
    ])));
    assert!(expr_contains_await(&TsExpr::OptionalCall {
        callee: Box::new(id("f")),
        args: vec![awaiting()],
    }));
    assert!(expr_contains_await(&TsExpr::Yield(Box::new(awaiting()))));
}

/// 1A.38a: an `else if` continues the chain at the depth of the first `if`, so the
/// blocks of every link nest where the first one's do, however deep the chain sits.
#[test]
fn an_else_if_chain_nests_each_link_at_the_chains_own_depth() {
    let guard = |name: &str| {
        TsStmt::if_stmt(
            id(name),
            TsStmt::block(vec![TsStmt::return_stmt(Some(id("x")), None)], None),
            None,
        )
    };
    let link = |name: &str, then: TsStmt, rest: TsStmt| {
        TsStmt::if_else_same_line_stmt(
            id(name),
            TsStmt::block(vec![then, TsStmt::return_stmt(Some(id("y")), None)], None),
            rest,
            None,
        )
    };
    let chain = link(
        "a",
        guard("g"),
        TsStmt::if_stmt(id("b"), TsStmt::block(vec![guard("h")], None), None),
    );
    let decl = TsDecl::Function {
        name: "f".to_string(),
        generics: vec![],
        params: vec![],
        return_type: None,
        body: vec![chain],
        is_async: false,
        inline: false,
    };
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(decl, None));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "function f() {\n  if (a) {\n    if (g) {\n      return x;\n    }\n    return y;\n  } else if (b) {\n    if (h) {\n      return x;\n    }\n  }\n}\n"
    );
}

/// 1A.38a review: an `else if` chain **without** `same_line_else` takes the fresh-line
/// path, so each `else if` starts its own line at the chain's depth and its blocks nest
/// where the first `if`'s do.
#[test]
fn a_fresh_line_else_if_chain_nests_each_link_at_the_chains_own_depth() {
    let guard = |name: &str| {
        TsStmt::if_stmt(
            id(name),
            TsStmt::block(vec![TsStmt::return_stmt(Some(id("x")), None)], None),
            None,
        )
    };
    let chain = TsStmt::if_else_stmt(
        id("a"),
        TsStmt::block(vec![guard("g")], None),
        TsStmt::if_else_stmt(
            id("b"),
            TsStmt::block(vec![guard("h")], None),
            TsStmt::block(vec![guard("i")], None),
            None,
        ),
        None,
    );
    let decl = TsDecl::Function {
        name: "f".to_string(),
        generics: vec![],
        params: vec![],
        return_type: None,
        body: vec![chain],
        is_async: false,
        inline: false,
    };
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(decl, None));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "function f() {\n  if (a) {\n    if (g) {\n      return x;\n    }\n  }\n  else if (b) {\n    if (h) {\n      return x;\n    }\n  }\n  else {\n    if (i) {\n      return x;\n    }\n  }\n}\n"
    );
}

/// 1A.38a review: a chain of three or more links (`if`, two `else if`s and a final
/// `else`) keeps every link at the first `if`'s depth, not one level deeper per link.
#[test]
fn a_four_link_else_if_chain_keeps_every_link_at_one_depth() {
    let body = |name: &str| TsStmt::block(vec![TsStmt::return_stmt(Some(id(name)), None)], None);
    let chain = TsStmt::if_else_same_line_stmt(
        id("a"),
        body("w"),
        TsStmt::if_else_same_line_stmt(
            id("b"),
            body("x"),
            TsStmt::if_else_same_line_stmt(id("c"), body("y"), body("z"), None),
            None,
        ),
        None,
    );
    let decl = TsDecl::Function {
        name: "f".to_string(),
        generics: vec![],
        params: vec![],
        return_type: None,
        body: vec![TsStmt::if_stmt(
            id("outer"),
            TsStmt::block(vec![chain], None),
            None,
        )],
        is_async: false,
        inline: false,
    };
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(decl, None));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "function f() {\n  if (outer) {\n    if (a) {\n      return w;\n    } else if (b) {\n      return x;\n    } else if (c) {\n      return y;\n    } else {\n      return z;\n    }\n  }\n}\n"
    );
}
