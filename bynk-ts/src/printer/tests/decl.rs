//! Imports, exports, functions, classes, interfaces and type aliases.

use super::id;
use crate::printer::decl::render_params;
use crate::printer::{print, print_class_method, print_expr, print_stmt};
use crate::program::{
    TsArrowBody, TsBinaryOp, TsBindingName, TsClassCtor, TsClassField, TsClassMethod, TsDecl,
    TsExpr, TsLit, TsParam, TsProgram, TsStmt, TsType, TsTypeMember, TsUnaryOp,
};

#[test]
fn prints_an_interface_with_an_inline_nested_object_type() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Interface {
            name: "FanoutEvent".to_string(),
            type_params: Vec::new(),
            members: vec![
                TsTypeMember::prop("type", TsType::named("string")),
                TsTypeMember::prop("payload", TsType::named("unknown")),
                TsTypeMember::prop(
                    "envelope",
                    TsType::Object(vec![
                        TsTypeMember::prop("eventId", TsType::named("string")),
                        TsTypeMember::prop("publisherId", TsType::named("string")),
                    ]),
                ),
            ],
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "interface FanoutEvent {\n  type: string;\n  payload: unknown;\n  envelope: { eventId: string; publisherId: string };\n}\n"
    );
}

#[test]
fn prints_two_adjacent_imports_with_no_blank_line_between_them() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Import {
            type_only: true,
            names: vec!["A".to_string()],
            from: "../x.js".to_string(),
        },
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::Import {
            type_only: false,
            names: vec!["b".to_string()],
            from: "../x.js".to_string(),
        },
        None,
    ));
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
        "import type { A } from \"../x.js\";\nimport { b } from \"../x.js\";\n\nconst c = null;\n"
    );
}

/// The required "does the algebra hold against real content" test
/// (P7.8's own accepted proposal, #1313): builds
/// `bynk-emit/src/emitter/events_fanout.rs`'s own `EventsFanoutDO`
/// class as real nodes (its field, constructor, and `fetch` method,
/// with the exact control flow the real function emits — `for...of`,
/// nested `if`-without-braces, `try`/`catch`) and asserts the printed
/// text is byte-identical to what `emit_events_fanout_do` produces
/// today for that class (transcribed directly from
/// `bynk-emit/src/emitter/events_fanout.rs`'s own `write!` calls, not
/// re-derived — including the constructor body, `this.env = (env ??
/// {}) as Record<string, ServiceBinding>;`, via `TsStmtKind::Assign`,
/// added in review of #1313: the accepted proposal's own grounding
/// catalogue detailed the `fetch` method's body but missed the
/// constructor's one real statement, which turned out to need a
/// variant Decision B's list didn't name). The leading header comment
/// and the `__eventRoutes` table's own per-project literal entries are
/// deliberately not included here — a representative fragment covering
/// the class is exactly what the accepted proposal's own "Done when"
/// allows, and this is the shape that actually exercises every new
/// node kind this slice adds.
#[test]
fn prints_events_fanout_dos_own_class_byte_identical_to_the_real_emitter() {
    let real_ctor = TsClassCtor {
        params: vec![
            TsParam::new(
                "_state".to_string(),
                Some(TsType::named("DurableObjectState")),
            ),
            TsParam::optional("env".to_string(), Some(TsType::named("unknown"))),
        ],
        body: vec![TsStmt::assign(
            TsExpr::Member {
                object: Box::new(TsExpr::Ident("this".to_string())),
                property: "env".to_string(),
            },
            TsExpr::As {
                expr: Box::new(TsExpr::Binary {
                    op: TsBinaryOp::NullishCoalescing,
                    left: Box::new(TsExpr::Ident("env".to_string())),
                    right: Box::new(TsExpr::object(vec![])),
                }),
                ty: TsType::named_with_args(
                    "Record",
                    vec![TsType::named("string"), TsType::named("ServiceBinding")],
                ),
            },
            None,
        )],
    };

    let fetch = TsClassMethod {
        name: "fetch".to_string(),
        private: false,
        is_async: true,
        params: vec![TsParam::new(
            "request".to_string(),
            Some(TsType::named("Request")),
        )],
        return_type: Some(TsType::named_with_args(
            "Promise",
            vec![TsType::named("Response")],
        )),
        doc: None,
        body: vec![
            TsStmt::const_stmt(
                TsBindingName::ObjectPattern(vec!["events".to_string()]),
                None,
                TsExpr::As {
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
            ),
            TsStmt::for_of(
                "ev",
                TsExpr::Ident("events".to_string()),
                TsStmt::block(
                    vec![
                        TsStmt::const_stmt(
                            TsBindingName::Ident("subs".to_string()),
                            None,
                            TsExpr::Index {
                                object: Box::new(TsExpr::Ident("__eventRoutes".to_string())),
                                index: Box::new(TsExpr::Member {
                                    object: Box::new(TsExpr::Ident("ev".to_string())),
                                    property: "type".to_string(),
                                }),
                            },
                            None,
                        ),
                        TsStmt::if_stmt(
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
                        ),
                        TsStmt::for_of(
                            "sub",
                            TsExpr::Ident("subs".to_string()),
                            TsStmt::block(
                                vec![
                                    TsStmt::const_stmt(
                                        TsBindingName::Ident("binding".to_string()),
                                        None,
                                        TsExpr::Index {
                                            object: Box::new(TsExpr::Member {
                                                object: Box::new(TsExpr::Ident("this".to_string())),
                                                property: "env".to_string(),
                                            }),
                                            index: Box::new(TsExpr::Member {
                                                object: Box::new(TsExpr::Ident("sub".to_string())),
                                                property: "binding".to_string(),
                                            }),
                                        },
                                        None,
                                    ),
                                    TsStmt::if_stmt(
                                        TsExpr::Unary {
                                            op: TsUnaryOp::Not,
                                            expr: Box::new(TsExpr::Ident("binding".to_string())),
                                        },
                                        TsStmt::continue_stmt(None),
                                        None,
                                    ),
                                    TsStmt::try_catch(
                                        TsStmt::block(
                                            vec![TsStmt::expr_stmt(
                                                TsExpr::Await(Box::new(TsExpr::Call {
                                                    callee: Box::new(TsExpr::Ident(
                                                        "deliverEvent".to_string(),
                                                    )),
                                                    args: vec![
                                                        TsExpr::Ident("binding".to_string()),
                                                        TsExpr::Member {
                                                            object: Box::new(TsExpr::Ident(
                                                                "sub".to_string(),
                                                            )),
                                                            property: "service".to_string(),
                                                        },
                                                        TsExpr::Member {
                                                            object: Box::new(TsExpr::Ident(
                                                                "ev".to_string(),
                                                            )),
                                                            property: "payload".to_string(),
                                                        },
                                                        TsExpr::Member {
                                                            object: Box::new(TsExpr::Ident(
                                                                "ev".to_string(),
                                                            )),
                                                            property: "envelope".to_string(),
                                                        },
                                                    ],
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
                                                        object: Box::new(TsExpr::Ident(
                                                            "console".to_string(),
                                                        )),
                                                        property: "error".to_string(),
                                                    }),
                                                    args: vec![
                                                        TsExpr::Lit(TsLit::Str(
                                                            "EventsFanout delivery failed"
                                                                .to_string(),
                                                        )),
                                                        TsExpr::object(vec![
                                                            (
                                                                "event".to_string(),
                                                                TsExpr::Member {
                                                                    object: Box::new(
                                                                        TsExpr::Ident(
                                                                            "ev".to_string(),
                                                                        ),
                                                                    ),
                                                                    property: "type".to_string(),
                                                                },
                                                            ),
                                                            (
                                                                "service".to_string(),
                                                                TsExpr::Member {
                                                                    object: Box::new(
                                                                        TsExpr::Ident(
                                                                            "sub".to_string(),
                                                                        ),
                                                                    ),
                                                                    property: "service".to_string(),
                                                                },
                                                            ),
                                                            (
                                                                "error".to_string(),
                                                                TsExpr::Call {
                                                                    callee: Box::new(
                                                                        TsExpr::Ident(
                                                                            "String".to_string(),
                                                                        ),
                                                                    ),
                                                                    args: vec![TsExpr::Ident(
                                                                        "e".to_string(),
                                                                    )],
                                                                },
                                                            ),
                                                        ]),
                                                    ],
                                                },
                                                None,
                                            )],
                                            None,
                                        ),
                                        None,
                                    ),
                                ],
                                None,
                            ),
                            None,
                        ),
                    ],
                    None,
                ),
                None,
            ),
            TsStmt::return_stmt(
                Some(TsExpr::New {
                    callee: Box::new(TsExpr::Ident("Response".to_string())),
                    args: vec![
                        TsExpr::Lit(TsLit::Null),
                        TsExpr::object(vec![(
                            "status".to_string(),
                            TsExpr::Lit(TsLit::Num("204".to_string())),
                        )]),
                    ],
                }),
                None,
            ),
        ],
        span: None,
    };

    let class = TsDecl::Export(Box::new(TsDecl::Class {
        name: "EventsFanoutDO".to_string(),
        implements: Vec::new(),
        fields: vec![
            TsClassField::new(
                "env",
                TsType::named_with_args(
                    "Record",
                    vec![TsType::named("string"), TsType::named("ServiceBinding")],
                ),
            )
            .private(),
        ],
        constructor: Some(real_ctor),
        methods: vec![fetch],
        end_span: None,
    }));

    let mut program = TsProgram::new();
    program.push(TsStmt::decl(class, None));
    let printed = print(&program, "x.bynk", "", "x.ts");

    // Transcribed directly from `bynk-emit/src/emitter/events_fanout.rs`'s
    // own `write!` calls, byte-for-byte including the constructor body.
    let expected_lines = [
        "export class EventsFanoutDO {",
        "  private env: Record<string, ServiceBinding>;",
        "  constructor(_state: DurableObjectState, env?: unknown) {",
        "    this.env = (env ?? {}) as Record<string, ServiceBinding>;",
        "  }",
        "",
        "  async fetch(request: Request): Promise<Response> {",
        "    const { events } = (await request.json()) as { events: FanoutEvent[] };",
        "    for (const ev of events) {",
        "      const subs = __eventRoutes[ev.type];",
        "      if (!Array.isArray(subs)) continue;",
        "      for (const sub of subs) {",
        "        const binding = this.env[sub.binding];",
        "        if (!binding) continue;",
        "        try {",
        "          await deliverEvent(binding, sub.service, ev.payload, ev.envelope);",
        "        } catch (e) {",
        "          console.error(\"EventsFanout delivery failed\", { event: ev.type, service: sub.service, error: String(e) });",
        "        }",
        "      }",
        "    }",
        "    return new Response(null, { status: 204 });",
        "  }",
        "}",
    ];
    let expected = format!("{}\n", expected_lines.join("\n"));
    assert_eq!(printed.text, expected);
}

/// A parameter that is both optional and defaulted prints `x?: T = v`, a TypeScript
/// error, so a struct literal that builds one is refused as `with_default` refuses it.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "cannot be optional and have a default")]
fn an_optional_parameter_with_a_default_is_refused() {
    let mut p = TsParam::new("x", Some(TsType::named("T")));
    p.optional = true;
    p.default = Some(TsExpr::Lit(TsLit::Num("1".to_string())));
    let mut out = String::new();
    render_params(&mut out, &[p]);
}

#[test]
fn prints_a_top_level_function_declaration() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Export(Box::new(TsDecl::Function {
            name: "compose".to_string(),
            generics: Vec::new(),
            params: vec![TsParam::new("env".to_string(), Some(TsType::named("Env")))],
            return_type: None,
            body: vec![TsStmt::return_stmt(Some(TsExpr::Lit(TsLit::Null)), None)],
            is_async: false,
            inline: false,
        })),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "export function compose(env: Env) {\n  return null;\n}\n"
    );
}

/// #1351's own real gap: `TsDecl::Function` had no `generics` field —
/// `emit_free_fn`'s own v0.20a erased generics (`export function
/// foo<A, B>(...)`) needed one. Review of #1352, finding 3: every other
/// existing `TsDecl::Function` test only threads `generics: Vec::new()`
/// through; this pins the non-empty case directly, matching #1339's own
/// precedent of a dedicated test per new field.
#[test]
fn prints_a_generic_top_level_function_declaration() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Export(Box::new(TsDecl::Function {
            name: "identity".to_string(),
            generics: vec!["A".to_string(), "B".to_string()],
            params: vec![TsParam::new("x".to_string(), Some(TsType::named("A")))],
            return_type: Some(TsType::named("A")),
            body: vec![TsStmt::return_stmt(
                Some(TsExpr::Ident("x".to_string())),
                None,
            )],
            is_async: false,
            inline: false,
        })),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "export function identity<A, B>(x: A): A {\n  return x;\n}\n"
    );
}

#[test]
fn prints_a_top_level_type_alias() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::TypeAlias {
            name: "Foo".to_string(),
            type_params: Vec::new(),
            ty: TsType::named("{ get(id: any): any }"),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "type Foo = { get(id: any): any };\n");
}

#[test]
fn prints_a_generic_type_alias_with_a_parameter_default() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::GenericTypeAlias {
            name: "Call".to_string(),
            params: vec![
                crate::TsTypeParam {
                    name: "E".to_string(),
                    default: Some(TsType::named("unknown")),
                },
                crate::TsTypeParam {
                    name: "K".to_string(),
                    default: None,
                },
            ],
            ty: TsType::named("{ event: E; key: K }"),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "type Call<E = unknown, K> = { event: E; key: K };\n"
    );
}

#[test]
fn prints_a_namespace_import_adjacent_to_a_named_import_with_no_blank_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Import {
            type_only: false,
            names: vec!["a".to_string()],
            from: "./x.js".to_string(),
        },
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::ImportNamespace {
            type_only: false,
            alias: "handlers".to_string(),
            from: "./handlers.js".to_string(),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "import { a } from \"./x.js\";\nimport * as handlers from \"./handlers.js\";\n"
    );
}

/// Arc C, step (10) (#1392): `ImportNamespace.type_only`, a parallel gap
/// by omission — `TsDecl::Import` already had this field, but nothing
/// before `emit_cross_context_namespace_imports`'s own conversion built
/// a type-only namespace import (`import type * as ns from "...";`, a
/// Workers-mode consumed-context import reaching the callee's types
/// only, #661).
#[test]
fn prints_a_type_only_namespace_import() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ImportNamespace {
            type_only: true,
            alias: "commerce_payment".to_string(),
            from: "../commerce-payment/handlers.js".to_string(),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "import type * as commerce_payment from \"../commerce-payment/handlers.js\";\n"
    );
}

/// Arc C, slice 37 (#1409, `tests_emit.rs`'s own slice G): `emit_integration_
/// module`'s own per-participant `import worker_{ns} from "../workers/{dir}/
/// index.js";` (the participant's Worker entry module's default export) —
/// the first real default import anywhere in `bynk-emit`'s own converted
/// content.
#[test]
fn prints_a_default_import() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ImportDefault {
            alias: "worker_shop_api".to_string(),
            named: Vec::new(),
            from: "../workers/shop-api/index.js".to_string(),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "import worker_shop_api from \"../workers/shop-api/index.js\";\n"
    );
}

/// #1323's own second gap: `export default <expr>;` — a default export
/// of a bare expression, not a declaration. Uses the same depth-aware
/// multiline-object handling `const`/`let`/`return` already get.
#[test]
fn prints_an_export_default_object_literal_multiline() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ExportDefault(TsExpr::multiline_object(vec![(
            "fetch".to_string(),
            TsExpr::Ident("handler".to_string()),
        )])),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "export default {\n  fetch: handler,\n};\n");
}

/// #1323's own real gap, found implementing `workers_entry.rs`:
/// `export { a, b } from "spec";` — a re-export, distinct from both
/// `Import` and `Export`. Not classified alongside imports for the
/// "no blank line between adjacent imports" exception.
#[test]
fn prints_a_re_export_with_the_ordinary_blank_line_rule() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ImportNamespace {
            type_only: false,
            alias: "handlers".to_string(),
            from: "./handlers.js".to_string(),
        },
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::ReExport {
            names: vec!["Orders".to_string()],
            from: "./handlers.js".to_string(),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "import * as handlers from \"./handlers.js\";\n\nexport { Orders } from \"./handlers.js\";\n"
    );
}

#[test]
fn prints_a_declare_const_ambient_binding() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::DeclareConst {
            name: "process".to_string(),
            ty: TsType::Object(vec![TsTypeMember::prop("env", TsType::named("unknown"))]),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "declare const process: { env: unknown };\n");
}

#[test]
fn prints_an_async_top_level_function() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Function {
            name: "main".to_string(),
            generics: Vec::new(),
            params: vec![],
            return_type: None,
            body: vec![TsStmt::return_stmt(None, None)],
            is_async: true,
            inline: false,
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "async function main() {\n  return;\n}\n");
}

/// #1369 (Arc C, slice 20): `TsDecl::Function.inline` — the zero-factory
/// shape (`function name(): Ret { return <expr>; }` all on one line)
/// `emit_agent` needs, mirroring `TsObjectEntry::Method.inline`'s own
/// single-line-vs-multi-line precedent (#1337) at a different node kind.
#[test]
fn prints_an_inline_top_level_function() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Function {
            name: "zero".to_string(),
            generics: Vec::new(),
            params: vec![],
            return_type: Some(TsType::named("Foo")),
            body: vec![TsStmt::return_stmt(
                Some(TsExpr::object(vec![(
                    "n".to_string(),
                    TsExpr::Lit(TsLit::Num("0".to_string())),
                )])),
                None,
            )],
            is_async: false,
            inline: true,
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "function zero(): Foo { return { n: 0 }; }\n");
}

/// `TsDecl::ReExportAll` prints `export * from "spec";` — no braces, no
/// name list, matching `emit_commons_barrel`'s own real per-file line.
#[test]
fn re_export_all_prints_a_wildcard_re_export() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ReExportAll {
            from: "./thing/make.js".to_string(),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "export * from \"./thing/make.js\";\n");
}

/// Review of #1329's own grounding: `emit_commons_barrel`'s real barrel
/// module is one header `Comment` immediately followed by one `export
/// *` line per constituent source file, every one of those lines
/// adjacent with no blank line anywhere — the exact byte shape pinned
/// here, matching `251_multi_file_commons_test`'s own real
/// `expected/thing.ts`.
#[test]
fn a_header_comment_and_consecutive_re_export_alls_have_no_blank_lines() {
    let mut program = TsProgram::new();
    program.push(TsStmt::comment(
        "Generated by bynk — do not edit by hand.",
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::ReExportAll {
            from: "./thing/make.js".to_string(),
        },
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::ReExportAll {
            from: "./thing/widget.js".to_string(),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "// Generated by bynk — do not edit by hand.\n\
         export * from \"./thing/make.js\";\n\
         export * from \"./thing/widget.js\";\n"
    );
}

/// Review of #1330: the grouping rule added for #1329 is scoped to
/// `ReExportAll`-adjacent-to-`ReExportAll` (and a `Comment` immediately
/// before one) — a `ReExportAll` next to anything else still gets the
/// ordinary blank line. `emit_commons_barrel` is `ReExportAll`'s only
/// producer today, so this is the invariant keeping the rule scoped if
/// a future slice ever gives it a second one.
#[test]
fn a_re_export_all_next_to_a_non_re_export_all_gets_the_ordinary_blank_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ImportNamespace {
            type_only: false,
            alias: "handlers".to_string(),
            from: "./handlers.js".to_string(),
        },
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::ReExportAll {
            from: "./thing/make.js".to_string(),
        },
        None,
    ));
    program.push(TsStmt::comment("trailing note", None));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "import * as handlers from \"./handlers.js\";\n\n\
         export * from \"./thing/make.js\";\n\n\
         // trailing note\n"
    );
}

/// #1339: `TsDecl::TypeAlias`'s own multiline-union special case — the
/// `=` is followed directly by `\n` (no trailing space, matching the
/// pre-conversion `writeln!(out, "export type {name}{params} =")`
/// line's own exact bytes), each variant on its own line, the closing
/// `;` appended directly to the last variant's own line. Also pins
/// `type_params`' own bare-generics rendering on the alias header.
#[test]
fn prints_a_generic_sum_types_own_multiline_type_alias() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Export(Box::new(TsDecl::TypeAlias {
            name: "Opt".to_string(),
            type_params: vec!["T".to_string()],
            ty: TsType::multiline_union(vec![
                TsType::Object(vec![TsTypeMember::readonly_prop(
                    "tag",
                    TsType::named("\"none\""),
                )]),
                TsType::Object(vec![
                    TsTypeMember::readonly_prop("tag", TsType::named("\"some\"")),
                    TsTypeMember::readonly_prop("value", TsType::named("T")),
                ]),
            ]),
        })),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "export type Opt<T> =\n    \
         { readonly tag: \"none\" }\n  \
         | { readonly tag: \"some\"; readonly value: T };\n"
    );
}

/// #1339's own real gap: `emit_record_type`'s own `export interface
/// {name}{params} { readonly {field}: {ty}; ... }` — bare generic names
/// on the interface header, `readonly` on every real member here.
#[test]
fn prints_a_generic_interface_with_readonly_members() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Export(Box::new(TsDecl::Interface {
            name: "Box".to_string(),
            type_params: vec!["T".to_string()],
            members: vec![TsTypeMember::readonly_prop("value", TsType::named("T"))],
        })),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "export interface Box<T> {\n  readonly value: T;\n}\n"
    );
}

/// #1357's own real gap: `TsTypeMember::Method` had no `generics`/`doc`
/// fields — `emit_capability`'s own interface methods are genuinely
/// generic (no monomorphisation) and doc-commented per op. `doc` renders
/// at `TsDecl::Interface`'s own render arm (not `render_type_member`
/// itself, which has no `depth` to give `render_doc_comment`), mirroring
/// `TsObjectEntry::Method.doc`'s own identical split (#1337).
#[test]
fn prints_a_generic_documented_interface_method() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Export(Box::new(TsDecl::Interface {
            name: "Clock".to_string(),
            type_params: Vec::new(),
            members: vec![TsTypeMember::Method {
                name: "now".to_string(),
                generics: vec!["T".to_string()],
                params: vec![TsParam::new("unit".to_string(), Some(TsType::named("T")))],
                ret: TsType::named("number"),
                doc: Some("Returns the current time.".to_string()),
            }],
        })),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "export interface Clock {\n  /**\n   * Returns the current time.\n   */\n  now<T>(unit: T): number;\n}\n"
    );
}

/// #1359's own real need: `print_class_method` — a class-method sibling
/// of `print_object_entry`'s own fragment-printing entry point,
/// `emit_provider`'s own hand-written class wrapper prints each real
/// method through this directly. `depth` means the *class's* own
/// depth, so at `depth == 0` the method itself lands at `indent(1)`,
/// its body at `indent(2)`, matching `TsDecl::Class`'s own equivalent
/// per-method indent exactly — but with no automatic blank-line
/// insertion of its own (unlike `TsDecl::Class`'s own render arm),
/// since `emit_provider`'s own real spacing has none between methods.
#[test]
fn prints_a_single_class_method_fragment() {
    let method = TsClassMethod {
        name: "double".to_string(),
        private: false,
        is_async: true,
        params: vec![TsParam::new("n".to_string(), Some(TsType::named("number")))],
        return_type: Some(TsType::named("number")),
        doc: None,
        body: vec![TsStmt::return_stmt(
            Some(TsExpr::Binary {
                op: TsBinaryOp::NullishCoalescing,
                left: Box::new(TsExpr::Ident("n".to_string())),
                right: Box::new(TsExpr::Lit(TsLit::Num("0".to_string()))),
            }),
            None,
        )],
        span: None,
    };
    assert_eq!(
        print_class_method(&method, 0),
        "  async double(n: number): number {\n    return n ?? 0;\n  }\n"
    );
}

/// Arc C, slice 21 (#1371): `TsClassMethod.private` — pins both the
/// keyword itself and its render-*before*-`async` ordering directly,
/// the same precedent `TsClassField.private` already has (its own
/// direct test, not left to transitive `bynk` fixture coverage alone)
/// — review of #1372 caught this one still missing for the sibling
/// field.
#[test]
fn prints_a_private_class_method_fragment() {
    let method = TsClassMethod {
        name: "loadState".to_string(),
        private: true,
        is_async: true,
        params: Vec::new(),
        return_type: Some(TsType::named_with_args(
            "Promise",
            vec![TsType::named("OrderState")],
        )),
        doc: None,
        body: vec![TsStmt::return_stmt(
            Some(TsExpr::Ident("state".to_string())),
            None,
        )],
        span: None,
    };
    assert_eq!(
        print_class_method(&method, 0),
        "  private async loadState(): Promise<OrderState> {\n    return state;\n  }\n"
    );
}

/// Arc C, slice 23 (#1375): `TsClassMethod.doc` — the grounding pass's
/// own second predicted gap (#1366), the same need
/// `TsObjectEntry::Method.doc` (#1337) and `TsTypeMember::Method.doc`
/// (#1357) already solved for their own node kinds, closed here for the
/// third and last real method-shaped node in this crate.
#[test]
fn prints_a_documented_class_method_fragment() {
    let method = TsClassMethod {
        name: "spend".to_string(),
        private: false,
        is_async: false,
        params: Vec::new(),
        return_type: Some(TsType::named("void")),
        doc: Some("Debits the account.".to_string()),
        body: vec![],
        span: None,
    };
    assert_eq!(
        print_class_method(&method, 0),
        "  /**\n   * Debits the account.\n   */\n  spend(): void {\n  }\n"
    );
}

/// A class with `implements` prints the clause after its name, one type or several; an empty
/// vector prints as before (1A.32a).
#[test]
fn a_class_prints_its_implements_clause() {
    let class = |implements: Vec<TsType>| {
        print_stmt(
            &TsStmt::decl(
                TsDecl::class("C", Vec::new(), None, Vec::new()).implementing(implements),
                None,
            ),
            0,
        )
    };
    assert_eq!(class(Vec::new()), "class C {\n}\n");
    assert_eq!(
        class(vec![TsType::named("Cap")]),
        "class C implements Cap {\n}\n"
    );
    assert_eq!(
        class(vec![TsType::named("A"), TsType::named("B")]),
        "class C implements A, B {\n}\n"
    );
}

/// A rest parameter prints `...name: T`, first or after others (1A.32b).
#[test]
fn a_rest_parameter_prints_its_spread() {
    let params = vec![
        TsParam::new("a", Some(TsType::named("number"))),
        TsParam::new("rest", Some(TsType::array(TsType::named("unknown")))).rest(),
    ];
    let mut out = String::new();
    render_params(&mut out, &params);
    assert_eq!(out, "a: number, ...rest: unknown[]");
    let mut only = String::new();
    render_params(
        &mut only,
        &[TsParam::new("__a", Some(TsType::array(TsType::named("unknown")))).rest()],
    );
    assert_eq!(only, "...__a: unknown[]");
}

/// A rest parameter that is also optional is invalid TypeScript, so the printer refuses it
/// loudly rather than printing `...x?`.
#[test]
#[should_panic(expected = "a rest parameter cannot be optional")]
fn a_rest_optional_parameter_is_refused() {
    let mut p = TsParam::new("xs", Some(TsType::array(TsType::named("unknown")))).rest();
    p.optional = true;
    let mut out = String::new();
    render_params(&mut out, &[p]);
}

/// A definite-assignment assertion on a field whose type admits `undefined` is refused.
#[test]
#[should_panic(expected = "definite")]
fn a_definite_optional_shaped_field_is_refused() {
    let ty = TsType::union(vec![TsType::named("K"), TsType::named("undefined")]);
    let class = TsDecl::class(
        "C",
        vec![TsClassField::new("__key", ty).definite()],
        None,
        Vec::new(),
    );
    let _ = print_stmt(&TsStmt::decl(class, None), 0);
}

/// A definite-assignment field prints `name!: T;`, with or without `private`, beside a plain
/// one; the two are independent (1A.32b).
#[test]
fn a_class_field_prints_a_definite_assignment_assertion() {
    let fields = vec![
        TsClassField::new("state", TsType::named("S")),
        TsClassField::new("__key", TsType::named("K")).definite(),
        TsClassField::new("__env", TsType::named("unknown")).private(),
        TsClassField::new("id", TsType::named("N"))
            .private()
            .definite(),
    ];
    let class = TsDecl::class("C", fields, None, Vec::new());
    assert_eq!(
        print_stmt(&TsStmt::decl(class, None), 0),
        "class C {\n  state: S;\n  __key!: K;\n  private __env: unknown;\n  private id!: N;\n}\n"
    );
}

/// A field with only an initialiser prints without a type (`__seq_0 = 0;`), as a field with
/// both prints `name: T = init;` (1B.5c).
#[test]
fn a_class_field_may_carry_an_initialiser() {
    let mut typed = TsClassField::new("n", TsType::named("number"));
    typed.init = Some(TsExpr::Lit(TsLit::Num("1".to_string())));
    let fields = vec![
        TsClassField::inferred("__seq_0", TsExpr::Lit(TsLit::Num("0".to_string()))),
        typed,
    ];
    let class = TsDecl::class("C", fields, None, Vec::new());
    assert_eq!(
        print_stmt(&TsStmt::decl(class, None), 0),
        "class C {\n  __seq_0 = 0;\n  n: number = 1;\n}\n"
    );
}

#[test]
fn an_array_pattern_parameter_prints_in_place_of_its_name() {
    let arrow = TsExpr::Arrow {
        params: vec![TsParam::array_pattern(
            vec!["__k".to_string(), "__v".to_string()],
            None,
        )],
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(id("__v")))),
    };
    assert_eq!(print_expr(&arrow), "([__k, __v]) => __v");
    let typed = TsParam::array_pattern(
        vec![String::new(), "b".to_string()],
        Some(TsType::named("T")),
    );
    let mut out = String::new();
    render_params(&mut out, &[typed, TsParam::new("c", None)]);
    assert_eq!(out, "[, b]: T, c");
}

/// 1A.38a: a default import that also names braced imports, the Worker group's
/// member import. The names keep `TsDecl::Import`'s `a as b` spelling.
#[test]
fn prints_a_default_import_with_named_imports() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ImportDefault {
            alias: "__entry0".to_string(),
            named: vec!["isMiss as __miss0".to_string(), "type T".to_string()],
            from: "./shop.index.js".to_string(),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "import __entry0, { isMiss as __miss0, type T } from \"./shop.index.js\";\n"
    );
}

/// 1A.38b: a parameter's default prints after its type, `query: Q = {}`.
#[test]
fn a_parameter_default_prints_after_the_type() {
    let mut out = String::new();
    render_params(
        &mut out,
        &[
            TsParam::new("options", Some(TsType::named("ClientOptions")))
                .with_default(TsExpr::object(vec![])),
            TsParam::new("path", Some(TsType::named("string")))
                .with_default(TsExpr::Lit(TsLit::Str("$".to_string()))),
        ],
    );
    assert_eq!(out, "options: ClientOptions = {}, path: string = \"$\"");
}
