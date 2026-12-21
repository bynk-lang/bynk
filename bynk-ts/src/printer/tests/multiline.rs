//! Objects, arrays, arrows and conditionals laid out over several lines.

use super::{id, iife, multiline_arrow};
use crate::printer::multiline::render_multiline_object;
use crate::printer::{print, print_expr, print_object_entry, print_stmt};
use crate::program::{
    TsArrowBody, TsBinaryOp, TsBindingName, TsDecl, TsExpr, TsLit, TsObjectEntry, TsParam,
    TsProgram, TsStmt, TsType,
};

/// `TsExpr::multiline_object`, added for Arc C's own first real
/// conversion slice (#1317): `events_fanout.rs`'s own `__eventRoutes`
/// table is a top-level `const` initialiser with one entry per line,
/// each with its own trailing comma (including the last), closing
/// brace back at the statement's own indent — TypeScript's ordinary
/// multi-line object-literal convention, which `TsExpr::object`'s
/// single-line form cannot represent. Only reachable through a
/// statement/declaration-level renderer that carries `depth`
/// (`render_stmt_level_expr`) — this exercises it via a top-level
/// `ConstDecl`, the real shape `events_fanout.rs` itself uses.
#[test]
fn prints_a_multiline_object_as_a_top_level_const_initialiser() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ConstDecl {
            name: "table".to_string(),
            ty: None,
            init: TsExpr::multiline_object(vec![
                ("a".to_string(), TsExpr::Lit(TsLit::Num("1".to_string()))),
                ("b".to_string(), TsExpr::Lit(TsLit::Num("2".to_string()))),
            ]),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "const table = {\n  a: 1,\n  b: 2,\n};\n");
}

/// Review of #1317/#1318, finding 1: an empty `multiline_object` still
/// prints the open/close-brace-on-separate-lines shape, not the tight
/// `{}` a single-line empty object uses — matching the pre-conversion
/// `writeln!` code's own real behaviour (its `for` loop simply not
/// iterating, while the open-brace and closing `};` lines were written
/// unconditionally either way). This is a real, reachable shape:
/// `events_fanout.rs`'s own `__eventRoutes` table can be empty for a
/// context that publishes only events nobody subscribes to.
#[test]
fn an_empty_multiline_object_still_prints_the_open_and_close_brace_on_separate_lines() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ConstDecl {
            name: "table".to_string(),
            ty: None,
            init: TsExpr::multiline_object(vec![]),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "const table = {\n};\n");
}

/// A `multiline_object` reached through the ordinary, depth-unaware
/// `render_expr` recursion (nested inside another expression, not a
/// statement's own top-level initialiser) falls back to single-line
/// rendering — documented on `TsExpr::Object` itself as a real,
/// deliberate boundary, not silently wrong. Pinned here so a future
/// change to that boundary is a visible, intentional decision.
#[test]
fn a_nested_multiline_object_falls_back_to_single_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::array(vec![TsExpr::multiline_object(vec![(
            "a".to_string(),
            TsExpr::Lit(TsLit::Num("1".to_string())),
        )])]),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "[{ a: 1 }];\n");
}

/// 1A.32c-1 review: only a `Prop` carries a doc; `with_doc` on any other
/// entry is refused in debug builds rather than silently dropped.
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "with_doc: only a `Prop` entry carries a doc")]
fn a_doc_on_a_non_prop_entry_is_refused() {
    let _ = TsObjectEntry::Spread(TsExpr::Ident("rest".to_string())).with_doc("why");
}

/// 1A.18b: a spread is legal as an item of a multi-line array too.
#[test]
fn a_spread_prints_in_a_lines_array() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let lines = TsExpr::LinesArray(vec![TsExpr::Spread(Box::new(id("a"))), id("b")]);
    assert_eq!(print_expr(&lines), "[\n  ...a,\n  b,\n]");
}

#[test]
fn prints_a_shorthand_async_method_entry_in_a_multiline_object() {
    let mut program = TsProgram::new();
    program.push(TsStmt::return_stmt(
        Some(TsExpr::multiline_object_entries(vec![
            TsObjectEntry::Method {
                name: "foo".to_string(),
                is_async: true,
                generics: Vec::new(),
                params: vec![TsParam::new("a".to_string(), Some(TsType::named("string")))],
                return_type: None,
                doc: None,
                inline: false,
                body: vec![TsStmt::return_stmt(
                    Some(TsExpr::Ident("a".to_string())),
                    None,
                )],
                span: None,
            },
        ])),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "return {\n  async foo(a: string) {\n    return a;\n  },\n};\n"
    );
}

/// #1355's own real gap: a `multiline: true` `TsExpr::Object` nested as
/// one `Prop`'s own value inside ANOTHER multiline object —
/// `emit_messages_bundle`'s own real doubly-nested `{ locale: { code:
/// expr, ... }, ... }` table. Before this slice, `render_multiline_
/// object_entry`'s own `Prop` arm rendered its value through the plain,
/// depth-unaware `render_expr`, which ignores `multiline` entirely —
/// this would have silently collapsed the inner object to one line.
#[test]
fn prints_a_nested_multiline_object_as_a_props_own_value() {
    let mut program = TsProgram::new();
    program.push(TsStmt::const_stmt(
        TsBindingName::Ident("byLocale".to_string()),
        None,
        TsExpr::multiline_object_entries(vec![TsObjectEntry::prop(
            "\"en\"".to_string(),
            TsExpr::multiline_object_entries(vec![
                TsObjectEntry::prop(
                    "\"greeting\"".to_string(),
                    TsExpr::Ident("renderGreeting".to_string()),
                ),
                TsObjectEntry::prop(
                    "\"farewell\"".to_string(),
                    TsExpr::Ident("renderFarewell".to_string()),
                ),
            ]),
        )]),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "const byLocale = {\n  \"en\": {\n    \"greeting\": renderGreeting,\n    \"farewell\": renderFarewell,\n  },\n};\n"
    );
}

/// Review of #1356, finding 2: `render_multiline_object_entry`'s own
/// `Prop` arm routes through `render_stmt_level_expr` for BOTH
/// `TsExpr::Object`/`Array` (see `TsExpr::Array`'s own doc, updated by
/// #1355) — the object case is pinned above, this is the array sibling,
/// making that doc claim self-verifying rather than merely asserted.
#[test]
fn prints_a_nested_multiline_array_as_a_props_own_value() {
    let mut program = TsProgram::new();
    program.push(TsStmt::const_stmt(
        TsBindingName::Ident("byGroup".to_string()),
        None,
        TsExpr::multiline_object_entries(vec![TsObjectEntry::prop(
            "\"a\"".to_string(),
            TsExpr::multiline_array(vec![
                TsExpr::Ident("one".to_string()),
                TsExpr::Ident("two".to_string()),
            ]),
        )]),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "const byGroup = {\n  \"a\": [\n    one,\n    two,\n  ],\n};\n"
    );
}

/// #1323's own real gap: `TsObjectEntry::Method` gained a
/// `return_type` field (mirroring `TsClassMethod`'s own existing one) —
/// `workers_entry.rs`'s own `export default { fetch, scheduled?,
/// queue? }` entries all carry an explicit return-type annotation,
/// unlike `workers.rs`'s own `compose`-returned wrapper methods
/// (`#1321`), none of which do.
#[test]
fn prints_a_multiline_object_methods_own_return_type_annotation() {
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ExportDefault(TsExpr::multiline_object_entries(vec![
            TsObjectEntry::Method {
                name: "fetch".to_string(),
                is_async: true,
                generics: Vec::new(),
                params: vec![],
                return_type: Some(TsType::named_with_args(
                    "Promise",
                    vec![TsType::named("Response")],
                )),
                doc: None,
                inline: false,
                body: vec![],
                span: None,
            },
        ])),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "export default {\n  async fetch(): Promise<Response> {\n  },\n};\n"
    );
}

#[test]
fn prints_a_multiline_array_literal() {
    let mut program = TsProgram::new();
    program.push(TsStmt::const_stmt(
        TsBindingName::Ident("modules".to_string()),
        None,
        TsExpr::multiline_array(vec![
            TsExpr::object(vec![(
                "name".to_string(),
                TsExpr::Lit(TsLit::Str("a".to_string())),
            )]),
            TsExpr::object(vec![(
                "name".to_string(),
                TsExpr::Lit(TsLit::Str("b".to_string())),
            )]),
        ]),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "const modules = [\n  { name: \"a\" },\n  { name: \"b\" },\n];\n"
    );
}

/// Same reachability boundary as `TsExpr::Object`'s own `multiline`
/// field (see its doc) — a `multiline: true` array nested inside another
/// expression falls back to single-line via the depth-unaware
/// `render_expr` recursion.
#[test]
fn a_nested_multiline_array_falls_back_to_single_line() {
    let mut program = TsProgram::new();
    program.push(TsStmt::expr_stmt(
        TsExpr::array(vec![TsExpr::multiline_array(vec![TsExpr::Lit(
            TsLit::Num("1".to_string()),
        )])]),
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(printed.text, "[[1]];\n");
}

/// #1337: `TsObjectEntry::Method` with a `Raw` body — `emit_method`'s
/// own real shape (`{method}{generics}({params}): {ret} { <raw body>
/// },`), pinned at the actual depth its own object literal renders at
/// (a top-level `export const {...}`, depth 0 → entries at depth 1,
/// two-space indent, matching `emit_method`'s own pre-conversion
/// hand-written `"  {method}..."` line).
#[test]
fn multiline_object_renders_a_method_entry_with_a_raw_body() {
    let mut out = String::new();
    render_multiline_object(
        &mut out,
        &[TsObjectEntry::Method {
            name: "of".to_string(),
            is_async: false,
            generics: Vec::new(),
            params: vec![TsParam::new(
                "value".to_string(),
                Some(TsType::named("string")),
            )],
            return_type: Some(TsType::named("Uuid")),
            doc: None,
            inline: false,
            body: vec![TsStmt::raw("    return value as Uuid;\n", None)],
            span: None,
        }],
        None,
        0,
        &mut None,
    );
    assert_eq!(
        out,
        "{\n  of(value: string): Uuid {\n    return value as Uuid;\n  },\n}"
    );
}

/// #1337: `TsObjectEntry::Method`'s own `generics` field prints
/// `<A, U>` between the method name and its parameter list —
/// `Box.map`'s own real shape (`402_generic_instance_method`, a
/// single-file-form fixture the accepted proposal's own project-form
/// search missed).
#[test]
fn multiline_object_renders_a_generic_method_entry() {
    let mut out = String::new();
    render_multiline_object(
        &mut out,
        &[TsObjectEntry::Method {
            name: "map".to_string(),
            is_async: false,
            generics: vec!["A".to_string(), "U".to_string()],
            params: vec![
                TsParam::new("self".to_string(), Some(TsType::named("Box<A>"))),
                TsParam::new("f".to_string(), Some(TsType::named("(a0: A) => U"))),
            ],
            return_type: Some(TsType::named("Box<U>")),
            doc: None,
            inline: false,
            body: vec![TsStmt::return_stmt(
                Some(TsExpr::object(vec![(
                    "value".to_string(),
                    TsExpr::Call {
                        callee: Box::new(TsExpr::Ident("f".to_string())),
                        args: vec![TsExpr::Ident("self.value".to_string())],
                    },
                )])),
                None,
            )],
            span: None,
        }],
        None,
        0,
        &mut None,
    );
    assert_eq!(
        out,
        "{\n  map<A, U>(self: Box<A>, f: (a0: A) => U): Box<U> {\n    return { value: f(self.value) };\n  },\n}"
    );
}

/// #1337: a method with no generics prints no `<>` at all — the
/// ordinary, dominant case (every prior slice's own real method
/// entries), confirming `generics: Vec::new()` is a true no-op, not
/// an empty `<>`.
#[test]
fn multiline_object_renders_a_non_generic_method_entry_with_no_angle_brackets() {
    let mut out = String::new();
    render_multiline_object(
        &mut out,
        &[TsObjectEntry::Method {
            name: "get".to_string(),
            is_async: false,
            generics: Vec::new(),
            params: vec![],
            return_type: Some(TsType::named("void")),
            doc: None,
            inline: false,
            body: vec![],
            span: None,
        }],
        None,
        0,
        &mut None,
    );
    assert_eq!(out, "{\n  get(): void {\n  },\n}");
}

/// #1337: `TsObjectEntry::Method`'s own `doc` field prints a JSDoc
/// block immediately before the method entry, same indent, no blank
/// line between — `Timestamp.diff`'s own real shape
/// (`65_money_uses_time`), reusing `render_doc_comment` (the same
/// renderer `TsStmtKind::DocComment` already uses) rather than a
/// second copy.
#[test]
fn multiline_object_renders_a_method_entry_with_a_preceding_doc_comment() {
    let mut out = String::new();
    render_multiline_object(
        &mut out,
        &[TsObjectEntry::Method {
            name: "diff".to_string(),
            is_async: false,
            generics: Vec::new(),
            params: vec![TsParam::new(
                "self".to_string(),
                Some(TsType::named("Timestamp")),
            )],
            return_type: Some(TsType::named("Span")),
            doc: Some("Compute the duration between two timestamps.".to_string()),
            inline: false,
            body: vec![TsStmt::raw("    return 0;\n", None)],
            span: None,
        }],
        None,
        0,
        &mut None,
    );
    assert_eq!(
        out,
        "{\n  /**\n   * Compute the duration between two timestamps.\n   */\n  diff(self: Timestamp): Span {\n    return 0;\n  },\n}"
    );
}

/// #1337: `TsObjectEntry::Method`'s own `inline: true` renders the
/// whole entry — signature and one-statement body alike — on ONE
/// physical line, `emit_forwarded_methods`'s own real shape
/// (`255_context_uses_commons_static_method`'s own real `equals`
/// entry: `equals(self: Cents, other: Cents): boolean { return
/// __CommonsCents.equals(self, other) as unknown as boolean; },`),
/// distinct from every other real `Method` entry in this tree
/// (always multi-line, `inline: false`).
#[test]
fn multiline_object_renders_an_inline_method_entry_on_one_line() {
    let mut out = String::new();
    render_multiline_object(
        &mut out,
        &[TsObjectEntry::Method {
            name: "equals".to_string(),
            is_async: false,
            generics: Vec::new(),
            params: vec![
                TsParam::new("self".to_string(), Some(TsType::named("Cents"))),
                TsParam::new("other".to_string(), Some(TsType::named("Cents"))),
            ],
            return_type: Some(TsType::named("boolean")),
            doc: None,
            inline: true,
            body: vec![TsStmt::return_stmt(
                Some(TsExpr::As {
                    expr: Box::new(TsExpr::As {
                        expr: Box::new(TsExpr::Call {
                            callee: Box::new(TsExpr::Member {
                                object: Box::new(TsExpr::Ident("__CommonsCents".to_string())),
                                property: "equals".to_string(),
                            }),
                            args: vec![
                                TsExpr::Ident("self".to_string()),
                                TsExpr::Ident("other".to_string()),
                            ],
                        }),
                        ty: TsType::named("unknown"),
                    }),
                    ty: TsType::named("boolean"),
                }),
                None,
            )],
            span: None,
        }],
        None,
        0,
        &mut None,
    );
    assert_eq!(
        out,
        "{\n  equals(self: Cents, other: Cents): boolean { return __CommonsCents.equals(self, other) as unknown as boolean; },\n}"
    );
}

/// Review of #1338, finding 4: `print_object_entry` — the exact public
/// API `emit_refined_type`/`emit_record_type`/`emit_sum_type`'s own
/// real call sites depend on — had no direct test; every #1337 test
/// above drives `render_multiline_object` instead. Pins the contract
/// those call sites rely on: `print_object_entry(&entry, 0)` produces
/// the same text as the entry-slice portion of what
/// `render_multiline_object`'s own depth-0 output produces for the
/// same entry (its own depth convention — the entry lands one level
/// deeper than the object, i.e. `depth + 1` — matches exactly, not
/// coincidentally, since both paths route through the same
/// `render_multiline_object_entry`).
#[test]
fn print_object_entry_matches_the_multiline_objects_own_entry_slice() {
    // A real `TsStmt::return_stmt` body, not `Raw` — `Raw`'s own baked-in
    // indent only matches depth 0 (finding 3's own new guard), so an
    // ordinary real-node body is what this depth-convention contract
    // needs to prove at a non-zero depth.
    let entry = TsObjectEntry::Method {
        name: "of".to_string(),
        is_async: false,
        generics: Vec::new(),
        params: vec![TsParam::new(
            "value".to_string(),
            Some(TsType::named("string")),
        )],
        return_type: Some(TsType::named("Uuid")),
        doc: None,
        inline: false,
        body: vec![TsStmt::return_stmt(
            Some(TsExpr::As {
                expr: Box::new(TsExpr::Ident("value".to_string())),
                ty: TsType::named("Uuid"),
            }),
            None,
        )],
        span: None,
    };

    let mut whole_object = String::new();
    render_multiline_object(
        &mut whole_object,
        std::slice::from_ref(&entry),
        None,
        0,
        &mut None,
    );
    // `render_multiline_object`'s own entry line is followed by `\n`
    // then the closing `}` (no blank line between them for a single
    // entry) — `print_object_entry`'s own output keeps that same
    // trailing `\n` (it has no closing brace of its own to attach to),
    // so the real equivalence is entry-slice-plus-newline, not a bare
    // slice.
    let entry_slice_with_trailing_newline = whole_object
        .strip_prefix("{\n")
        .and_then(|s| s.strip_suffix('}'))
        .expect("render_multiline_object's own single-entry output has a { }-wrapper");

    assert_eq!(
        print_object_entry(&entry, 0),
        entry_slice_with_trailing_newline
    );
}

/// 1A.12: a multi-line arrow body nests one level below the line the arrow
/// starts on, and closes back at that line's indent, at any depth.
#[test]
fn a_multiline_arrow_body_prints_at_its_real_depth() {
    let call = iife(multiline_arrow(
        false,
        vec![
            TsStmt::const_stmt(TsBindingName::Ident("y".to_string()), None, id("a"), None),
            TsStmt::return_stmt(Some(id("y")), None),
        ],
    ));
    let stmt = TsStmt::const_stmt(TsBindingName::Ident("r".to_string()), None, call, None);
    assert_eq!(
        print_stmt(&stmt, 0),
        "const r = (() => {\n  const y = a;\n  return y;\n})();\n"
    );
    assert_eq!(
        print_stmt(&stmt, 1),
        "  const r = (() => {\n    const y = a;\n    return y;\n  })();\n"
    );
}

/// 1A.12: three IIFEs deep, each body one level below its own line.
#[test]
fn nested_multiline_arrows_indent_one_level_each() {
    let inner = iife(multiline_arrow(
        false,
        vec![TsStmt::return_stmt(Some(id("z")), None)],
    ));
    let middle = iife(multiline_arrow(
        false,
        vec![TsStmt::return_stmt(Some(inner), None)],
    ));
    let outer = iife(multiline_arrow(
        true,
        vec![TsStmt::return_stmt(Some(middle), None)],
    ));
    let stmt = TsStmt::return_stmt(Some(TsExpr::Await(Box::new(outer))), None);
    assert_eq!(
        print_stmt(&stmt, 0),
        "return await (async () => {\n  return (() => {\n    return (() => {\n      return z;\n    })();\n  })();\n})();\n"
    );
}

/// 1A.12: a multi-line arrow inside a call argument sits at the enclosing
/// statement's depth.
#[test]
fn a_multiline_arrow_as_an_argument_uses_the_statement_depth() {
    let lambda = TsExpr::Arrow {
        params: vec![TsParam::new("x".to_string(), None)],
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Multiline(vec![TsStmt::return_stmt(
            Some(id("x")),
            None,
        )])),
    };
    let call = TsExpr::Call {
        callee: Box::new(id("f")),
        args: vec![id("xs"), lambda],
    };
    assert_eq!(
        print_stmt(&TsStmt::expr_stmt(call, None), 2),
        "    f(xs, (x) => {\n      return x;\n    });\n"
    );
}

/// 1A.13 (review of #3750): a multi-line arrow reaching a spread entry or a
/// multi-line array item sits one level below the line the entry is on.
#[test]
fn a_multiline_arrow_in_a_spread_entry_or_array_item_prints_at_its_depth() {
    let spread = TsObjectEntry::Spread(iife(multiline_arrow(
        false,
        vec![TsStmt::return_stmt(Some(id("x")), None)],
    )));
    assert_eq!(
        print_object_entry(&spread, 0),
        "  ...(() => {\n    return x;\n  })(),\n"
    );
    let array = TsExpr::Array {
        items: vec![iife(multiline_arrow(
            false,
            vec![TsStmt::return_stmt(Some(id("x")), None)],
        ))],
        multiline: true,
    };
    let stmt = TsStmt::const_stmt(TsBindingName::Ident("a".to_string()), None, array, None);
    assert_eq!(
        print_stmt(&stmt, 0),
        "const a = [\n  (() => {\n    return x;\n  })(),\n];\n"
    );
}

/// 1A.14: `par`'s join: thunks with a return annotation, `async` when asked,
/// in a lines array (one item per line) under an `await` call.
#[test]
fn typed_and_async_thunks_print_in_a_multiline_array() {
    let thunk = |is_async: bool, ret: Option<TsType>, body: TsArrowBody| TsExpr::Arrow {
        params: Vec::new(),
        is_async,
        generics: Vec::new(),
        return_type: ret,
        body: Box::new(body),
    };
    let promise = TsType::named_with_args("globalThis.Promise", vec![TsType::named("number")]);
    let items = vec![
        thunk(false, Some(promise), TsArrowBody::Expr(Box::new(id("a")))),
        thunk(
            true,
            None,
            TsArrowBody::Multiline(vec![
                TsStmt::const_stmt(TsBindingName::Ident("t".to_string()), None, id("x"), None),
                TsStmt::return_stmt(Some(id("t")), None),
            ]),
        ),
    ];
    let call = TsExpr::Await(Box::new(TsExpr::Call {
        callee: Box::new(id("__join")),
        args: vec![TsExpr::LinesArray(items)],
    }));
    let stmt = TsStmt::const_stmt(
        TsBindingName::ArrayPattern(vec!["a".to_string(), "b".to_string()]),
        None,
        call,
        None,
    );
    assert_eq!(
        print_stmt(&stmt, 1),
        "  const [a, b] = await __join([\n    (): globalThis.Promise<number> => a,\n    async () => {\n      const t = x;\n      return t;\n    },\n  ]);\n"
    );
}

/// An object `Prop` with a `doc` prints its JSDoc block at the entry's own indent, escaping a
/// `*/` as a statement doc comment does; an undocumented one is unchanged (1A.32c-1).
#[test]
fn a_documented_object_prop_prints_its_doc_before_the_entry() {
    let obj = TsExpr::multiline_object_entries(vec![
        TsObjectEntry::prop("\"en\"", TsExpr::Lit(TsLit::Num("1".to_string())))
            .with_doc("English\n\nterms */ here"),
        TsObjectEntry::prop("\"fr\"", TsExpr::Lit(TsLit::Num("2".to_string()))),
    ]);
    let decl = TsStmt::decl(
        TsDecl::ConstDecl {
            name: "t".to_string(),
            ty: None,
            init: obj,
        },
        None,
    );
    assert_eq!(
        print_stmt(&decl, 0),
        "const t = {\n  /**\n   * English\n   *\n   * terms *\\/ here\n   */\n  \"en\": 1,\n  \"fr\": 2,\n};\n"
    );
}

/// 1A.38a: the multiline `Conditional` is the test, then `? a` and `: b` one level
/// deeper than the statement holding it, here a depth-1 `const` in a function
/// body. Its three sub-expressions print as they do in a one-line `Conditional`.
#[test]
fn prints_a_multiline_conditional_one_level_deeper_than_its_statement() {
    let cond = TsExpr::multiline_conditional(
        TsExpr::Paren(Box::new(TsExpr::Binary {
            op: TsBinaryOp::StrictEq,
            left: Box::new(id("a")),
            right: Box::new(id("b")),
        })),
        TsExpr::Call {
            callee: Box::new(id("f")),
            args: vec![id("x")],
        },
        id("y"),
    );
    let decl = TsDecl::Function {
        name: "g".to_string(),
        generics: vec![],
        params: vec![],
        return_type: None,
        body: vec![TsStmt::const_stmt(
            TsBindingName::Ident("v".to_string()),
            None,
            cond,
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
        "function g() {\n  const v = (a === b)\n    ? f(x)\n    : y;\n}\n"
    );
}

/// 1A.38a: a `MultilineConditional` takes `Conditional`'s precedence rules: it is
/// bracketed as a binary operand, as a call callee, and as another conditional's
/// test.
#[test]
fn a_multiline_conditional_is_bracketed_wherever_a_conditional_is() {
    let cond = || TsExpr::multiline_conditional(id("t"), id("c"), id("a"));
    let one_line = || TsExpr::Conditional {
        test: Box::new(id("t")),
        consequent: Box::new(id("c")),
        alternate: Box::new(id("a")),
    };
    let wrapped = |e: TsExpr| TsExpr::Binary {
        op: TsBinaryOp::Add,
        left: Box::new(e),
        right: Box::new(id("z")),
    };
    assert_eq!(
        print_expr(&wrapped(cond())),
        "(t\n  ? c\n  : a) + z".to_string()
    );
    assert_eq!(
        print_expr(&TsExpr::Call {
            callee: Box::new(cond()),
            args: vec![]
        }),
        "(t\n  ? c\n  : a)()"
    );
    assert_eq!(
        print_expr(&TsExpr::multiline_conditional(one_line(), id("c"), id("a"))),
        "(t ? c : a)\n  ? c\n  : a"
    );
    assert_eq!(
        print_expr(&TsExpr::multiline_conditional(cond(), id("c"), id("a"))),
        "(t\n  ? c\n  : a)\n  ? c\n  : a"
    );
}

/// 1A.38b: a multiline object under `as const` or `as T` keeps its layout, in a
/// declaration's initialiser and in a `return`, with an arrow-valued property whose
/// body holds a block arrow nested inside it.
#[test]
fn a_cast_multiline_object_keeps_its_layout_in_a_const_and_a_return() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let route = TsExpr::Arrow {
        params: vec![TsParam::new("init", None)],
        is_async: false,
        generics: vec![],
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(TsExpr::As {
            expr: Box::new(TsExpr::Call {
                callee: Box::new(id("__call")),
                args: vec![
                    id("options"),
                    TsExpr::Arrow {
                        params: vec![],
                        is_async: false,
                        generics: vec![],
                        return_type: None,
                        body: Box::new(TsArrowBody::Multiline(vec![TsStmt::return_stmt(
                            Some(id("x")),
                            None,
                        )])),
                    },
                ],
            }),
            ty: TsType::named("T"),
        }))),
    };
    let object = || {
        TsExpr::multiline_object(vec![(
            "svc".to_string(),
            TsExpr::multiline_object(vec![
                ("a".to_string(), TsExpr::Lit(TsLit::Str("x".to_string()))),
                ("route".to_string(), route.clone()),
            ]),
        )])
    };
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Export(Box::new(TsDecl::ConstDecl {
            name: "API".to_string(),
            ty: None,
            init: TsExpr::AsConst(Box::new(object())),
        })),
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::Function {
            name: "f".to_string(),
            generics: vec![],
            params: vec![],
            return_type: None,
            body: vec![TsStmt::return_stmt(
                Some(TsExpr::As {
                    expr: Box::new(object()),
                    ty: TsType::named("T"),
                }),
                None,
            )],
            is_async: false,
            inline: false,
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "export const API = {\n  svc: {\n    a: \"x\",\n    route: (init) => __call(options, () => {\n      return x;\n    }) as T,\n  },\n} as const;\n\nfunction f() {\n  return {\n    svc: {\n      a: \"x\",\n      route: (init) => __call(options, () => {\n        return x;\n      }) as T,\n    },\n  } as T;\n}\n"
    );
}

/// 1A.38b: a multiline array under `as const` breaks one item per line too, and a
/// one-line object under a cast is untouched.
#[test]
fn a_cast_multiline_array_keeps_its_layout_and_a_one_line_object_does_not_change() {
    let item = |n: &str| TsExpr::Lit(TsLit::Str(n.to_string()));
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::ConstDecl {
            name: "xs".to_string(),
            ty: None,
            init: TsExpr::AsConst(Box::new(TsExpr::multiline_array(vec![
                item("a"),
                item("b"),
            ]))),
        },
        None,
    ));
    program.push(TsStmt::decl(
        TsDecl::ConstDecl {
            name: "o".to_string(),
            ty: None,
            init: TsExpr::AsConst(Box::new(TsExpr::object(vec![("k".to_string(), item("v"))]))),
        },
        None,
    ));
    let printed = print(&program, "x.bynk", "", "x.ts");
    assert_eq!(
        printed.text,
        "const xs = [\n  \"a\",\n  \"b\",\n] as const;\n\nconst o = { k: \"v\" } as const;\n"
    );
}
