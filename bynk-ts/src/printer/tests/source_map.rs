//! Statement spans, nested checkpoints and the source map they produce.

use super::{case, function, id, iife, line_at, lit, multiline_arrow, sp};
use crate::printer::{
    print, print_class_method_and_merge, print_multi_source, print_stmt, print_stmt_and_merge,
    print_stmt_with_spans,
};
use crate::program::{
    TsArrowBody, TsBindingName, TsClassCtor, TsClassMethod, TsDecl, TsExpr, TsLit, TsObjectEntry,
    TsProgram, TsStmt, TsSwitchCase, VerbatimOrigin,
};
use crate::source_map::SourceMapBuilder;
use bynk_syntax::span::Span;

#[test]
fn no_spans_at_all_means_no_source_map() {
    let mut program = TsProgram::new();
    program.push(TsStmt::verbatim(VerbatimOrigin::Contracts, "x;\n", None));
    let printed = print(&program, "x.bynk", "let x = 1\n", "x.ts");
    assert_eq!(printed.source_map, None);
}

/// The property that actually matters (R7.4): the printer's own
/// buffer-position bookkeeping is correct — a checkpoint recorded from a
/// later statement's span still resolves to the *generated* line that
/// statement's own text landed on, not (as the old splice-based
/// mechanism could get wrong, #4) some other buffer's offset.
///
/// Review of #1308, finding 3: the original version of this test
/// asserted only that the source map's `sources` array was present —
/// true even with the second statement's checkpoint silently dropped,
/// exactly the failure this doc comment claims is ruled out. Asserting
/// full equality against a map built independently (replicating the
/// printer's own record-then-write order by hand, not calling `print`)
/// actually pins both statements' own offsets.
#[test]
fn each_statements_span_resolves_to_its_own_generated_line() {
    let source = "let a = 1\nlet b = 2\n";
    let off_a = source.find("let a").unwrap();
    let off_b = source.find("let b").unwrap();
    let span_a = Span::new(off_a, off_a + 5);
    let span_b = Span::new(off_b, off_b + 5);
    let text_a = "const a = 1;\n";
    let text_b = "const b = 2;\n";
    let mut program = TsProgram::new();
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Contracts,
        text_a,
        Some(span_a),
    ));
    program.push(TsStmt::verbatim(
        VerbatimOrigin::Secrets,
        text_b,
        Some(span_b),
    ));

    let printed = print(&program, "x.bynk", source, "x.ts");

    let mut expected_map = SourceMapBuilder::new();
    expected_map.add_source("x.bynk", source);
    expected_map.record(0, span_a);
    expected_map.record(text_a.len(), span_b);
    let expected = expected_map.to_v3(&printed.text, "x.ts");

    assert_eq!(printed.source_map, expected);
}

/// `print_stmt_and_merge` — the `TsDecl::Function` shape (`emit_free_fn`'s
/// own real site): a `Raw` body statement's own `nested_map` merges into
/// the caller's map at the real print-time offset, appended into a
/// buffer that already has *other* content first (`base != 0`) — proving
/// this reads the caller's own real buffer position, not a fresh
/// throwaway one starting at 0 (the bug this function's own first draft
/// had, caught before merge: returning a `String` computes the offset
/// against that empty local buffer, silently wrong the moment the
/// caller splices the result anywhere but the very start of its own
/// `out`).
#[test]
fn print_stmt_and_merge_merges_a_function_bodys_own_nested_checkpoint() {
    let source = "fn f() { return 1 }\n";
    let ret_off = source.find("return 1").unwrap();
    let ret_span = Span::new(ret_off, ret_off + 8);

    let body_text = "  return 1;\n";
    let mut nested = SourceMapBuilder::new();
    nested.record(0, ret_span);

    let mut raw = TsStmt::raw(body_text, None);
    raw.nested_map = Some(nested);

    let func = TsStmt::decl(
        TsDecl::Function {
            name: "f".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: vec![raw],
            is_async: false,
            inline: false,
        },
        None,
    );

    let mut out = String::from("// header\n");
    let mut map = SourceMapBuilder::new();
    map.add_source("x.bynk", source);

    print_stmt_and_merge(&mut out, &func, 0, &mut map, 0);

    assert_eq!(out, "// header\nfunction f() {\n  return 1;\n}\n");
    let base = out.find(body_text).unwrap();

    let mut expected = SourceMapBuilder::new();
    expected.add_source("x.bynk", source);
    expected.record(base, ret_span);
    assert_eq!(map.to_v3(&out, "x.ts"), expected.to_v3(&out, "x.ts"));
}

/// `print_class_method_and_merge` — the `TsClassMethod` shape
/// (`emit_provider`/`emit_agent`'s own real site, today reverse-engineered
/// by `emit_class_method_and_merge_source_map`'s own string-matching).
/// Same non-zero-`base` proof as the `TsDecl::Function` test above.
#[test]
fn print_class_method_and_merge_merges_a_methods_own_nested_checkpoint() {
    let source = "on call m() { commit }\n";
    let commit_off = source.find("commit").unwrap();
    let commit_span = Span::new(commit_off, commit_off + 6);

    let body_text = "    this.commit();\n";
    let mut nested = SourceMapBuilder::new();
    nested.record(0, commit_span);

    let mut raw = TsStmt::raw(body_text, None);
    raw.nested_map = Some(nested);

    let method = TsClassMethod {
        name: "m".to_string(),
        private: false,
        is_async: false,
        params: Vec::new(),
        return_type: None,
        doc: None,
        body: vec![raw],
        span: None,
    };

    let mut out = String::from("class C {\n");
    let mut map = SourceMapBuilder::new();
    map.add_source("x.bynk", source);

    print_class_method_and_merge(&mut out, &method, 0, &mut map, 0);

    let base = out.find(body_text).unwrap();
    let mut expected = SourceMapBuilder::new();
    expected.add_source("x.bynk", source);
    expected.record(base, commit_span);
    assert_eq!(map.to_v3(&out, "x.ts"), expected.to_v3(&out, "x.ts"));
}

/// `print()`'s own top-level loop (#1477): a real `TsProgram` containing
/// a `Decl`-kinded top-level statement whose own body carries a
/// `nested_map` merges it automatically — no `bynk-emit` change needed
/// to benefit once a real construction site sets the field, since
/// `print()` already threads its own module map through `render_stmt`
/// for every top-level statement.
#[test]
fn print_merges_a_top_level_functions_own_nested_checkpoint_automatically() {
    let source = "fn f() { return 1 }\n";
    let ret_off = source.find("return 1").unwrap();
    let ret_span = Span::new(ret_off, ret_off + 8);

    let body_text = "  return 1;\n";
    let mut nested = SourceMapBuilder::new();
    nested.record(0, ret_span);

    let mut raw = TsStmt::raw(body_text, None);
    raw.nested_map = Some(nested);

    let mut program = TsProgram::new();
    program.push(TsStmt::decl(
        TsDecl::Function {
            name: "f".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: vec![raw],
            is_async: false,
            inline: false,
        },
        None,
    ));

    let printed = print(&program, "x.bynk", source, "x.ts");
    let base = printed.text.find(body_text).unwrap();

    let mut expected = SourceMapBuilder::new();
    expected.add_source("x.bynk", source);
    expected.record(base, ret_span);
    assert_eq!(printed.source_map, expected.to_v3(&printed.text, "x.ts"));
}

/// Review of #1488, finding 1: `source_id` must reach the merge, not be
/// hardcoded — a multi-source module map (a test module aggregating
/// several `.bynk` files, `tests_emit.rs:537`/`:1936`'s own real shape)
/// tags a nested checkpoint to the *wrong* source silently if the merge
/// always assumes index 0.
///
/// Decisive by construction, not just an assertion on the map's own
/// `sources` list (which would pass either way — every registered
/// source name appears there regardless of which one a checkpoint
/// actually resolves against, `to_v3`'s own doc/body confirms `sources`/
/// `sourcesContent` iterate the full registered list unconditionally):
/// source 0's own text is a single short line, too short to contain the
/// real checkpoint's span. If the merge resolves the checkpoint against
/// source 0 (the bug this test exists to catch), `to_v3`'s own
/// out-of-range guard (`span.start > text.len()`) silently drops it and
/// the whole map comes back `None` (its only checkpoint). Only
/// resolving against the real source (id 1, correctly threaded through)
/// keeps the span in range and produces a real map.
#[test]
fn print_stmt_and_merge_tags_a_nested_checkpoint_to_the_given_source_id() {
    let primary = "x\n"; // deliberately shorter than `ret_span`'s own offset
    let secondary = "fn f() { return 1 }\n";
    let ret_off = secondary.find("return 1").unwrap();
    let ret_span = Span::new(ret_off, ret_off + 8);
    assert!(
        ret_span.start > primary.len(),
        "sanity: the span must fall outside source 0's own short text"
    );

    let body_text = "  return 1;\n";
    let mut nested = SourceMapBuilder::new();
    nested.record(0, ret_span);

    let mut raw = TsStmt::raw(body_text, None);
    raw.nested_map = Some(nested);

    let func = TsStmt::decl(
        TsDecl::Function {
            name: "f".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: vec![raw],
            is_async: false,
            inline: false,
        },
        None,
    );

    let mut out = String::new();
    let mut map = SourceMapBuilder::new();
    map.add_source("primary.bynk", primary); // id 0
    let secondary_id = map.add_source("secondary.bynk", secondary); // id 1
    assert_eq!(secondary_id, 1);

    print_stmt_and_merge(&mut out, &func, 0, &mut map, secondary_id);

    assert!(
        map.to_v3(&out, "x.ts").is_some(),
        "the checkpoint resolved against the wrong source (id 0) and was silently dropped"
    );
}

/// #1486's own sibling gap to the one above, but in [`print_multi_
/// source`]'s own automatic top-level loop rather than the manual
/// `print_stmt_and_merge` entry point: a real `TsProgram` built for a
/// multi-source module (a test/integration module aggregating several
/// `.bynk` fragment files, one per case) needs each case's own
/// top-level statement merged against *its own* registered source, not
/// the module's primary one (id 0) — `nested_map_source_id`'s own doc
/// comment. Decisive the same way the sibling test above is: source 0's
/// text is too short to contain the real span, so a wrong-source merge
/// silently drops the checkpoint (`to_v3`'s own out-of-range guard) and
/// the map comes back missing it.
#[test]
fn print_multi_source_honours_a_top_level_statements_own_nested_map_source_id() {
    let primary = "x\n";
    let secondary = "fn f() { return 1 }\n";
    let ret_off = secondary.find("return 1").unwrap();
    let ret_span = Span::new(ret_off, ret_off + 8);
    assert!(
        ret_span.start > primary.len(),
        "sanity: the span must fall outside source 0's own short text"
    );

    let body_text = "  return 1;\n";
    let mut nested = SourceMapBuilder::new();
    nested.record(0, ret_span);

    let mut raw = TsStmt::raw(body_text, None);
    raw.nested_map = Some(nested);

    let mut func = TsStmt::decl(
        TsDecl::Function {
            name: "f".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: vec![raw],
            is_async: false,
            inline: false,
        },
        None,
    );
    func.nested_map_source_id = 1;

    let mut program = TsProgram::new();
    program.push(func);

    let mut map = SourceMapBuilder::new();
    map.add_source("primary.bynk", primary);
    map.add_source("secondary.bynk", secondary);
    let printed = print_multi_source(&program, map, "x.ts");
    assert!(
        printed.source_map.is_some(),
        "the checkpoint resolved against the wrong source (id 0) and was silently dropped"
    );
}

/// Review of #1488, finding 2: a `nested_map` set on the statement handed
/// directly to `print`/`print_stmt_and_merge` itself — not nested inside
/// a `Decl` body — must still merge, not silently vanish. The first
/// version of this mechanism only checked a body's own *direct
/// children* (inside `render_block_stmts`), missing this exact case.
#[test]
fn print_stmt_and_merge_merges_a_bare_top_level_raw_statements_own_nested_checkpoint() {
    let source = "contract seal() {}\n";
    let off = source.find("contract").unwrap();
    let span = Span::new(off, off + 8);

    let text = "seal();\n";
    let mut nested = SourceMapBuilder::new();
    nested.record(0, span);

    let mut raw = TsStmt::raw(text, None);
    raw.nested_map = Some(nested);

    let mut out = String::from("// header\n");
    let mut map = SourceMapBuilder::new();
    map.add_source("x.bynk", source);

    print_stmt_and_merge(&mut out, &raw, 0, &mut map, 0);

    let base = out.find(text).unwrap();
    let mut expected = SourceMapBuilder::new();
    expected.add_source("x.bynk", source);
    expected.record(base, span);
    assert_eq!(map.to_v3(&out, "x.ts"), expected.to_v3(&out, "x.ts"));
}

/// Review of #1488, finding 3 (part 1): the merge's own line-rebasing
/// arithmetic (`out_line = base_line + body_line`) is exercised for
/// real, not just the degenerate `body_line == 0` case every other test
/// here uses — a two-statement body with the checkpoint on the
/// *second* line.
#[test]
fn print_stmt_and_merge_rebases_a_checkpoint_on_a_bodys_second_line() {
    let source = "fn f() { let a = 1\n  return a }\n";
    let ret_off = source.find("return a").unwrap();
    let ret_span = Span::new(ret_off, ret_off + 8);

    let body_text = "  const a = 1;\n  return a;\n";
    let second_line_off = body_text.find("return a;").unwrap();
    let mut nested = SourceMapBuilder::new();
    nested.record(second_line_off, ret_span);

    let mut raw = TsStmt::raw(body_text, None);
    raw.nested_map = Some(nested);

    let func = TsStmt::decl(
        TsDecl::Function {
            name: "f".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: vec![raw],
            is_async: false,
            inline: false,
        },
        None,
    );

    let mut out = String::from("// header\n");
    let mut map = SourceMapBuilder::new();
    map.add_source("x.bynk", source);

    print_stmt_and_merge(&mut out, &func, 0, &mut map, 0);

    let base_of_body = out.find(body_text).unwrap();
    let base_of_second_line = out.find("  return a;\n").unwrap();
    assert!(
        base_of_second_line > base_of_body,
        "sanity: second line is after the first"
    );

    let mut expected = SourceMapBuilder::new();
    expected.add_source("x.bynk", source);
    expected.record(base_of_second_line, ret_span);
    assert_eq!(map.to_v3(&out, "x.ts"), expected.to_v3(&out, "x.ts"));
}

/// Review of #1488, finding 3 (part 2): `TsDecl::Class`'s own
/// constructor-then-methods sequence is the one real place `map` is
/// reborrowed across more than one consumer — a class with a
/// `nested_map`-bearing constructor body *and* a `nested_map`-bearing
/// method body proves both reborrows land correctly, not just the
/// first one. `emit_provider`/`emit_agent` (both class-shaped) are
/// exactly the real callers this slice unblocks.
#[test]
fn a_classs_constructor_and_method_both_merge_their_own_nested_checkpoints() {
    let source = "on new() { init }\non call m() { commit }\n";
    let init_off = source.find("init").unwrap();
    let init_span = Span::new(init_off, init_off + 4);
    let commit_off = source.find("commit").unwrap();
    let commit_span = Span::new(commit_off, commit_off + 6);

    let ctor_body_text = "    this.init();\n";
    let mut ctor_nested = SourceMapBuilder::new();
    ctor_nested.record(0, init_span);
    let mut ctor_raw = TsStmt::raw(ctor_body_text, None);
    ctor_raw.nested_map = Some(ctor_nested);

    let method_body_text = "    this.commit();\n";
    let mut method_nested = SourceMapBuilder::new();
    method_nested.record(0, commit_span);
    let mut method_raw = TsStmt::raw(method_body_text, None);
    method_raw.nested_map = Some(method_nested);

    let class = TsDecl::Class {
        name: "C".to_string(),
        implements: Vec::new(),
        fields: Vec::new(),
        constructor: Some(TsClassCtor {
            params: Vec::new(),
            body: vec![ctor_raw],
        }),
        methods: vec![TsClassMethod {
            name: "m".to_string(),
            private: false,
            is_async: false,
            params: Vec::new(),
            return_type: None,
            doc: None,
            body: vec![method_raw],
            span: None,
        }],
        end_span: None,
    };

    let mut out = String::new();
    let mut map = SourceMapBuilder::new();
    map.add_source("x.bynk", source);

    print_stmt_and_merge(&mut out, &TsStmt::decl(class, None), 0, &mut map, 0);

    let ctor_base = out.find(ctor_body_text).unwrap();
    let method_base = out.find(method_body_text).unwrap();

    let mut expected = SourceMapBuilder::new();
    expected.add_source("x.bynk", source);
    expected.record(ctor_base, init_span);
    expected.record(method_base, commit_span);
    assert_eq!(map.to_v3(&out, "x.ts"), expected.to_v3(&out, "x.ts"));
}

#[test]
fn spans_of_a_flat_statement_are_its_own_start() {
    let stmt = TsStmt::return_stmt(Some(id("x")), sp(7));
    let (text, spans) = print_stmt_with_spans(&stmt, 0);
    assert_eq!(text, "return x;\n");
    assert_eq!(spans, vec![(0, Span::new(7, 8))]);
    // At a depth the offset is still before the indentation.
    let (text, spans) = print_stmt_with_spans(&stmt, 2);
    assert_eq!(text, "    return x;\n");
    assert_eq!(spans, vec![(0, Span::new(7, 8))]);
}

#[test]
fn a_statement_without_a_span_is_not_reported() {
    let stmt = TsStmt::return_stmt(Some(id("x")), None);
    assert!(print_stmt_with_spans(&stmt, 0).1.is_empty());
}

#[test]
fn spans_of_nested_blocks_are_reported_in_printed_order() {
    let inner = TsStmt::if_else_same_line_stmt(
        id("b"),
        TsStmt::block(
            vec![TsStmt::return_stmt(
                Some(TsExpr::Lit(TsLit::Num("1".to_string()))),
                sp(40),
            )],
            None,
        ),
        TsStmt::block(
            vec![TsStmt::return_stmt(
                Some(TsExpr::Lit(TsLit::Num("2".to_string()))),
                sp(50),
            )],
            None,
        ),
        sp(30),
    );
    let outer = TsStmt::if_else_same_line_stmt(
        id("a"),
        TsStmt::block(
            vec![
                TsStmt::const_stmt(TsBindingName::Ident("v".into()), None, id("w"), sp(10)),
                inner,
            ],
            None,
        ),
        TsStmt::block(
            vec![TsStmt::return_stmt(
                Some(TsExpr::Lit(TsLit::Num("3".to_string()))),
                sp(60),
            )],
            None,
        ),
        None,
    );
    let (text, spans) = print_stmt_with_spans(&outer, 0);
    assert_eq!(
        text,
        "if (a) {\n  const v = w;\n  if (b) {\n    return 1;\n  } else {\n    return 2;\n  }\n} else {\n  return 3;\n}\n"
    );
    let starts: Vec<usize> = spans.iter().map(|(_, s)| s.start).collect();
    assert_eq!(starts, [10, 30, 40, 50, 60]);
    let lines: Vec<&str> = spans.iter().map(|(o, _)| line_at(&text, *o)).collect();
    assert_eq!(
        lines,
        [
            "  const v = w;",
            "  if (b) {",
            "    return 1;",
            "    return 2;",
            "  return 3;"
        ]
    );
}

#[test]
fn an_inline_branch_starts_after_its_separating_space() {
    let stmt = TsStmt::if_else_stmt(
        id("c"),
        TsStmt::return_stmt(Some(TsExpr::Lit(TsLit::Num("1".to_string()))), sp(5)),
        TsStmt::return_stmt(Some(TsExpr::Lit(TsLit::Num("2".to_string()))), sp(6)),
        sp(4),
    );
    let (text, spans) = print_stmt_with_spans(&stmt, 0);
    assert_eq!(text, "if (c) return 1;\nelse return 2;\n");
    let at: Vec<(&str, usize)> = spans
        .iter()
        .map(|(o, s)| (&text[*o..*o + 8.min(text.len() - o)], s.start))
        .collect();
    assert_eq!(at, [("if (c) r", 4), ("return 1", 5), ("return 2", 6)]);
}

#[test]
fn a_multi_line_node_reports_offsets_that_count_every_line() {
    let stmt = TsStmt::block(
        vec![
            TsStmt::if_stmt(
                id("x"),
                TsStmt::block(vec![TsStmt::expr_stmt(id("a"), sp(1))], None),
                sp(0),
            ),
            TsStmt::expr_stmt(id("b"), sp(2)),
        ],
        None,
    );
    let (text, spans) = print_stmt_with_spans(&stmt, 0);
    let lines: Vec<(&str, usize)> = spans
        .iter()
        .map(|(o, s)| (line_at(&text, *o), s.start))
        .collect();
    assert_eq!(lines, [("  if (x) {", 0), ("    a;", 1), ("  b;", 2)]);
}

#[test]
fn other_printing_records_nothing_and_the_sink_is_restored() {
    let stmt = TsStmt::return_stmt(Some(id("x")), sp(7));
    let _ = print_stmt_with_spans(&stmt, 0);
    // A plain print afterwards must not leave anything behind.
    let _ = print_stmt(&stmt, 0);
    assert!(
        print_stmt_with_spans(&TsStmt::continue_stmt(None), 0)
            .1
            .is_empty()
    );
    let again = print_stmt_with_spans(&stmt, 0);
    assert_eq!(again.1.len(), 1);
}

/// 1A.15: statements inside a multi-line arrow record their spans, at the
/// start of their own line, after the statement that holds the arrow.
#[test]
fn a_multiline_arrow_body_records_its_statement_spans() {
    let call = iife(multiline_arrow(
        false,
        vec![TsStmt::return_stmt(Some(id("x")), sp(9))],
    ));
    let stmt = TsStmt::expr_stmt(call, sp(3));
    let (text, spans) = print_stmt_with_spans(&stmt, 0);
    let lines: Vec<(&str, usize)> = spans
        .iter()
        .map(|(o, s)| (line_at(&text, *o), s.start))
        .collect();
    assert_eq!(lines, [("(() => {", 3), ("  return x;", 9)]);
}

/// 1A.15: a lambda passed as an argument is mapped too.
#[test]
fn a_lambda_argument_body_records_its_statement_spans() {
    let lambda = TsExpr::Arrow {
        params: Vec::new(),
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Multiline(vec![TsStmt::return_stmt(
            Some(id("x")),
            sp(8),
        )])),
    };
    let call = TsExpr::Call {
        callee: Box::new(id("f")),
        args: vec![id("xs"), lambda],
    };
    let stmt = TsStmt::return_stmt(Some(call), sp(2));
    let (text, spans) = print_stmt_with_spans(&stmt, 1);
    let lines: Vec<(&str, usize)> = spans
        .iter()
        .map(|(o, s)| (line_at(&text, *o), s.start))
        .collect();
    assert_eq!(lines, [("  return f(xs, () => {", 2), ("    return x;", 8)]);
}

/// 1A.15 review (#3757): `render_multiline_object` now passes the
/// caller's map to its entries, so a `Method` entry of a multiline object
/// in statement position records its body's statement spans. No producer
/// gives those bodies spans today (`__makeSurface` and the workers
/// wrappers build them with `span: None`); this pins the behaviour so a
/// caller that also merges a method body's map by hand is caught.
#[test]
fn a_multiline_object_method_body_records_its_statement_spans() {
    let entry = TsObjectEntry::Method {
        name: "m".to_string(),
        is_async: false,
        generics: Vec::new(),
        params: Vec::new(),
        return_type: None,
        doc: None,
        inline: false,
        body: vec![TsStmt::return_stmt(Some(id("x")), sp(7))],
        span: None,
    };
    let object = TsExpr::Object {
        entries: vec![entry],
        multiline: true,
        end_span: None,
    };
    let stmt = TsStmt::return_stmt(Some(object), sp(3));
    let (text, spans) = print_stmt_with_spans(&stmt, 1);
    let lines: Vec<(&str, usize)> = spans
        .iter()
        .map(|(o, s)| (line_at(&text, *o), s.start))
        .collect();
    assert_eq!(lines, [("  return {", 3), ("      return x;", 7)], "{text}");
}

/// 1A.13: a case's span is recorded at the start of its first label line,
/// before its indentation, ahead of the spans inside it, at any depth.
#[test]
fn a_case_span_is_recorded_at_its_first_label_line() {
    let stmt = TsStmt::switch_stmt(
        id("k"),
        vec![
            case(
                vec![lit("A"), lit("B")],
                vec![TsStmt::return_stmt(
                    Some(TsExpr::Lit(TsLit::Num("1".to_string()))),
                    sp(11),
                )],
                sp(10),
            ),
            case(
                vec![],
                vec![TsStmt::return_stmt(
                    Some(TsExpr::Lit(TsLit::Num("2".to_string()))),
                    None,
                )],
                sp(20),
            ),
        ],
        sp(5),
    );
    let (text, spans) = print_stmt_with_spans(&stmt, 0);
    let lines: Vec<(&str, usize)> = spans
        .iter()
        .map(|(o, s)| (line_at(&text, *o), s.start))
        .collect();
    assert_eq!(
        lines,
        [
            ("switch (k) {", 5),
            ("  case \"A\":", 10),
            ("    return 1;", 11),
            ("  default: {", 20),
        ]
    );
    // The offset is before the indentation at a depth too.
    let (text, spans) = print_stmt_with_spans(&stmt, 2);
    assert_eq!(line_at(&text, spans[1].0), "      case \"A\":");
    assert_eq!(spans[1].0, text.find("      case").unwrap());
}

/// 1A.13: a case without a span records nothing, and plain printing never
/// does.
#[test]
fn a_spanless_case_records_nothing() {
    let stmt = TsStmt::switch_stmt(id("k"), vec![case(vec![lit("A")], vec![], None)], None);
    assert!(print_stmt_with_spans(&stmt, 0).1.is_empty());
}

/// Every statement of a function body records its span, at any depth,
/// through `print` itself: `print_with_map` no longer stops at the top level.
#[test]
fn a_program_records_nested_statement_spans_at_any_depth() {
    let body = vec![
        TsStmt::const_stmt(TsBindingName::Ident("a".into()), None, id("x"), sp(10)),
        TsStmt::if_stmt(
            id("c"),
            TsStmt::block(vec![TsStmt::return_stmt(Some(id("a")), sp(30))], sp(20)),
            sp(15),
        ),
    ];
    let mut program = TsProgram::new();
    program.push(TsStmt::decl(function(body), None));
    let mut map = SourceMapBuilder::new();
    map.add_source("x.bynk", " ".repeat(100));
    let printed = print_multi_source(&program, map, "x.ts");
    assert_eq!(
        printed.text,
        "function f() {\n  const a = x;\n  if (c) {\n    return a;\n  }\n}\n"
    );
    // The same program, printed through the fragment entry point, shows
    // where each checkpoint falls.
    let mut out = String::new();
    let mut map = SourceMapBuilder::new();
    let decl = TsStmt::decl(
        function(vec![
            TsStmt::const_stmt(TsBindingName::Ident("a".into()), None, id("x"), sp(10)),
            TsStmt::if_stmt(
                id("c"),
                TsStmt::block(vec![TsStmt::return_stmt(Some(id("a")), sp(30))], sp(20)),
                sp(15),
            ),
        ]),
        None,
    );
    print_stmt_and_merge(&mut out, &decl, 0, &mut map, 0);
    let spans = map.checkpoint_spans();
    let starts: Vec<usize> = spans.iter().map(|(_, s)| s.start).collect();
    assert_eq!(starts, [10, 15, 30]);
    let lines: Vec<&str> = spans.iter().map(|(o, _)| line_at(&out, *o)).collect();
    assert_eq!(lines, ["  const a = x;", "  if (c) {", "    return a;"]);
}

/// A class method's body records its statements' spans too.
#[test]
fn a_class_method_records_its_body_statement_spans() {
    let method = TsClassMethod {
        name: "m".to_string(),
        private: false,
        is_async: false,
        params: Vec::new(),
        return_type: None,
        doc: None,
        body: vec![
            TsStmt::const_stmt(TsBindingName::Ident("a".into()), None, id("x"), sp(5)),
            TsStmt::return_stmt(Some(id("a")), sp(9)),
        ],
        span: None,
    };
    let mut out = String::from("class C {\n");
    let mut map = SourceMapBuilder::new();
    print_class_method_and_merge(&mut out, &method, 0, &mut map, 0);
    let spans = map.checkpoint_spans();
    let lines: Vec<&str> = spans.iter().map(|(o, _)| line_at(&out, *o)).collect();
    assert_eq!(lines, ["    const a = x;", "    return a;"]);
    let starts: Vec<usize> = spans.iter().map(|(_, s)| s.start).collect();
    assert_eq!(starts, [5, 9]);
}

/// A `nested_map` on one body statement still merges, next to spans the
/// statements around it carry.
#[test]
fn a_nested_map_merges_next_to_nested_spans() {
    let mut sub = SourceMapBuilder::new();
    sub.record(0, Span::new(41, 42));
    let mut raw = TsStmt::raw("    carried();\n    more();\n", None);
    raw.nested_map = Some(sub);
    let body = vec![
        TsStmt::const_stmt(TsBindingName::Ident("a".into()), None, id("x"), sp(10)),
        raw,
        TsStmt::return_stmt(Some(id("a")), sp(60)),
    ];
    let mut out = String::new();
    let mut map = SourceMapBuilder::new();
    let decl = TsStmt::decl(function(body), None);
    print_stmt_and_merge(&mut out, &decl, 0, &mut map, 0);
    let spans = map.checkpoint_spans();
    let starts: Vec<usize> = spans.iter().map(|(_, s)| s.start).collect();
    assert_eq!(starts, [10, 41, 60]);
    let lines: Vec<&str> = spans.iter().map(|(o, _)| line_at(&out, *o)).collect();
    assert_eq!(lines, ["  const a = x;", "    carried();", "  return a;"]);
}

/// A `nested_map` on a statement inside an arrow body merges next to the
/// spans around it, at the statement's real offset (1A.15, Decision D).
#[test]
fn a_nested_map_inside_an_arrow_body_merges_at_its_real_offset() {
    let mut sub = SourceMapBuilder::new();
    sub.record(0, Span::new(41, 42));
    let mut raw = TsStmt::raw("    carried();\n", None);
    raw.nested_map = Some(sub);
    let arrow = multiline_arrow(false, vec![TsStmt::return_stmt(Some(id("a")), sp(7)), raw]);
    let stmt = TsStmt::expr_stmt(iife(arrow), sp(3));
    let mut out = String::new();
    let mut map = SourceMapBuilder::new();
    print_stmt_and_merge(&mut out, &stmt, 0, &mut map, 0);
    let spans = map.checkpoint_spans();
    let lines: Vec<(&str, usize)> = spans
        .iter()
        .map(|(o, s)| (line_at(&out, *o), s.start))
        .collect();
    assert_eq!(
        lines,
        [("(() => {", 3), ("  return a;", 7), ("    carried();", 41)]
    );
}

/// Nothing is recorded when the print has no map to record into.
#[test]
fn a_print_without_a_map_records_nothing() {
    let decl = TsStmt::decl(
        function(vec![TsStmt::return_stmt(Some(id("a")), sp(9))]),
        sp(1),
    );
    assert_eq!(print_stmt(&decl, 0), "function f() {\n  return a;\n}\n");
}

/// A class method's span maps its first printed line, its doc comment when it has one, and the
/// class's `end_span` maps the closing brace line, not the last method's final body line
/// (1A.32a). A `nested_map` on a body statement merges beside the member span.
#[test]
fn a_class_records_member_and_closing_spans_beside_a_nested_map() {
    let mut sub = SourceMapBuilder::new();
    sub.record(0, Span::new(41, 42));
    let mut raw = TsStmt::raw("    carried();\n", None);
    raw.nested_map = Some(sub);
    let method = |name: &str, doc: Option<&str>, span: usize, body: Vec<TsStmt>| TsClassMethod {
        doc: doc.map(str::to_owned),
        span: sp(span),
        ..TsClassMethod::new(name, false, Vec::new(), None, body)
    };
    let class = TsDecl::class(
        "C",
        Vec::new(),
        None,
        vec![
            method("a", Some("Does a."), 10, vec![raw]),
            method(
                "b",
                None,
                20,
                vec![TsStmt::return_stmt(Some(id("x")), sp(25))],
            ),
        ],
    )
    .ending_at(Span::new(90, 91));
    let mut out = String::new();
    let mut map = SourceMapBuilder::new();
    print_stmt_and_merge(&mut out, &TsStmt::decl(class, None), 0, &mut map, 0);
    let lines: Vec<(&str, usize)> = map
        .checkpoint_spans()
        .iter()
        .map(|(o, s)| (line_at(&out, *o), s.start))
        .collect();
    assert_eq!(
        lines,
        [
            ("  /**", 10),
            ("    carried();", 41),
            ("  b() {", 20),
            ("    return x;", 25),
            ("}", 90),
        ]
    );
}

/// An object entry's span and a multiline object's `end_span` record the same way, through a
/// top-level `const` (1A.32a); a nested map still merges beside them.
#[test]
fn a_const_object_records_entry_and_closing_spans_beside_a_nested_map() {
    let mut sub = SourceMapBuilder::new();
    sub.record(0, Span::new(41, 42));
    let mut raw = TsStmt::raw("    carried();\n", None);
    raw.nested_map = Some(sub);
    let entry =
        |name: &str, doc: Option<&str>, span: usize, body: Vec<TsStmt>| TsObjectEntry::Method {
            name: name.to_string(),
            is_async: false,
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            doc: doc.map(str::to_owned),
            inline: false,
            body,
            span: sp(span),
        };
    let init = TsExpr::multiline_object_ending_at(
        vec![
            entry("a", Some("Does a."), 10, vec![raw]),
            entry(
                "b",
                None,
                20,
                vec![TsStmt::return_stmt(Some(id("x")), sp(25))],
            ),
        ],
        Span::new(90, 91),
    );
    let decl = TsDecl::ConstDecl {
        name: "S".to_string(),
        ty: None,
        init,
    };
    let mut out = String::new();
    let mut map = SourceMapBuilder::new();
    print_stmt_and_merge(&mut out, &TsStmt::decl(decl, None), 0, &mut map, 0);
    let lines: Vec<(&str, usize)> = map
        .checkpoint_spans()
        .iter()
        .map(|(o, s)| (line_at(&out, *o), s.start))
        .collect();
    assert_eq!(
        lines,
        [
            ("  /**", 10),
            ("    carried();", 41),
            ("  b() {", 20),
            ("    return x;", 25),
            ("};", 90),
        ]
    );
}

/// `clear_spans` removes the span of a statement and of every statement nested in it, through
/// an `if`, a block, and an arrow's block body, so a printed map records nothing for it.
#[test]
fn clear_spans_clears_every_nested_statement() {
    let span = Span::new(0, 4);
    let inner = TsStmt::expr_stmt(TsExpr::Ident("x".to_string()), Some(span));
    let arrow = TsExpr::Arrow {
        params: Vec::new(),
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Block(vec![TsStmt::return_stmt(
            Some(TsExpr::Ident("y".to_string())),
            Some(span),
        )])),
    };
    let mut stmt = TsStmt::if_stmt(arrow, TsStmt::block(vec![inner], Some(span)), Some(span));
    assert!(!print_stmt_with_spans(&stmt, 0).1.is_empty());
    stmt.clear_spans();
    assert!(print_stmt_with_spans(&stmt, 0).1.is_empty());
}

/// A switch case's own span, a class method's span and a class's closing span are cleared too
/// (1B.5c: a stub class maps nothing).
#[test]
fn clear_spans_clears_case_method_and_class_end_spans() {
    let span = Span::new(0, 4);
    let case = TsSwitchCase {
        labels: vec![TsExpr::Lit(TsLit::Num("0".to_string()))],
        body: vec![TsStmt::return_stmt(None, None)],
        default_braced: false,
        case_braced: true,
        span: Some(span),
    };
    let switch = TsStmt::switch_stmt(TsExpr::Ident("k".to_string()), vec![case], None);
    let method = TsClassMethod {
        span: Some(span),
        ..TsClassMethod::new("m", false, Vec::new(), None, vec![switch])
    };
    let class = TsDecl::class("C", Vec::new(), None, vec![method]).ending_at(span);
    let mut stmt = TsStmt::decl(class, None);
    assert!(!print_stmt_with_spans(&stmt, 0).1.is_empty());
    stmt.clear_spans();
    assert!(print_stmt_with_spans(&stmt, 0).1.is_empty());
}

/// With no span set, no member or closing line is recorded, so every existing caller's map is
/// unchanged (1A.32a).
#[test]
fn a_class_and_a_const_object_without_spans_record_nothing() {
    let class = TsDecl::class(
        "C",
        Vec::new(),
        None,
        vec![TsClassMethod::new("a", false, Vec::new(), None, Vec::new())],
    );
    let object = TsDecl::ConstDecl {
        name: "S".to_string(),
        ty: None,
        init: TsExpr::multiline_object_entries(vec![TsObjectEntry::method(
            "a",
            false,
            Vec::new(),
            None,
            Vec::new(),
        )]),
    };
    for decl in [class, object] {
        let mut out = String::new();
        let mut map = SourceMapBuilder::new();
        print_stmt_and_merge(&mut out, &TsStmt::decl(decl, None), 0, &mut map, 0);
        assert!(map.checkpoint_spans().is_empty(), "{out}");
    }
}

/// The statements of a labelled loop record their checkpoints exactly as they would in an
/// unlabelled one (1A.35a part B): the label does not hide them from the source map.
#[test]
fn a_labelled_loops_statements_record_their_spans() {
    let inner = TsStmt::return_stmt(Some(id("x")), sp(7));
    let looped = TsStmt::labelled(
        "L",
        TsStmt::while_stmt(id("c"), TsStmt::block(vec![inner.clone()], None), None),
        sp(1),
    );
    let (text, spans) = print_stmt_with_spans(&looped, 0);
    assert_eq!(text, "L: while (c) {\n  return x;\n}\n");
    assert_eq!(
        spans,
        vec![
            (0, Span::new(1, 2)),
            (text.find("  return").unwrap(), Span::new(7, 8))
        ]
    );
    // The same loop unlabelled records the same inner checkpoint.
    let bare = TsStmt::while_stmt(id("c"), TsStmt::block(vec![inner], None), None);
    let (text, spans) = print_stmt_with_spans(&bare, 0);
    assert_eq!(
        spans,
        vec![(text.find("  return").unwrap(), Span::new(7, 8))]
    );
}
