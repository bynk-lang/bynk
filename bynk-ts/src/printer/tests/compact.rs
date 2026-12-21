//! One-line (compact and inline) function, arrow and block bodies.

use super::{arrow_over, flat_probe_body, id, iife};
use crate::printer::compact::has_multiline_template;
use crate::printer::{print, print_expr};
use crate::program::{
    TsArrowBody, TsBinaryOp, TsBindingName, TsDecl, TsExpr, TsLit, TsProgram, TsStmt,
};

/// 1A.39a (Decision E): `TsArrowBody::Flat` prints each statement at depth 0 with its lines
/// trimmed and joined by single spaces, so a braced `if` sits on the one line.
#[test]
fn a_flat_body_joins_every_statement_onto_one_line() {
    assert_eq!(
        print_expr(&arrow_over(TsArrowBody::Flat(flat_probe_body()))),
        "(a) => { if (c) { return \"x\"; } const t: string = a; return t; }"
    );
    assert_eq!(
        print_expr(&arrow_over(TsArrowBody::Flat(Vec::new()))),
        "(a) => {}"
    );
}

/// 1A.39b: a single-line template literal flattens as any other text; a multi-line one is the
/// hazard the debug assertion names (flattening would trim the string's own whitespace).
#[test]
fn a_flat_body_allows_a_one_line_template_and_flags_a_multi_line_one() {
    assert!(!has_multiline_template("return `a ${b} c`;"));
    assert!(!has_multiline_template("if (c) {\n  return `x`;\n}"));
    assert!(has_multiline_template("return `a\n  b`;"));
    // A backtick inside a string literal is text: an odd one must not open a template.
    assert!(!has_multiline_template(
        "if (m) {\n  return \"press `Enter\";\n}"
    ));
    assert!(!has_multiline_template("if (m) {\n  return 'it`s';\n}"));
    assert!(!has_multiline_template("return \"a\\\"`\";\nx;"));
    let one_line = TsStmt::return_stmt(
        Some(TsExpr::template_lit(
            vec!["a".to_string(), "b".to_string()],
            vec![TsExpr::Ident("x".to_string())],
        )),
        None,
    );
    assert_eq!(
        print_expr(&arrow_over(TsArrowBody::Flat(vec![one_line]))),
        "(a) => { return `a${x}b`; }"
    );
}

/// 1A.39b (review): a message string holding an odd backtick (an ICU `select` arm's text,
/// which `escape_ts_literal` leaves as is), followed by the multi-line braced `if`, is a valid
/// `Flat` body: the backtick is string text, not a template delimiter.
#[test]
fn a_flat_body_with_a_backtick_in_a_string_literal_is_valid() {
    let body = vec![TsStmt::if_stmt(
        TsExpr::Ident("missing".to_string()),
        TsStmt::block(
            vec![TsStmt::return_stmt(
                Some(TsExpr::Lit(TsLit::Str("press `Enter".to_string()))),
                None,
            )],
            None,
        ),
        None,
    )];
    assert_eq!(
        print_expr(&arrow_over(TsArrowBody::Flat(body))),
        "(a) => { if (missing) { return \"press `Enter\"; } }"
    );
}

/// 1A.39a (Decision E): a `Block` body whose statement spans lines prints as the multi-line
/// body, where it used to trip `render_compact_stmts`'s assertion. A `Block` whose statements
/// each fit on one line is unchanged.
#[test]
fn a_block_body_falls_back_to_multiline_when_a_statement_spans_lines() {
    assert_eq!(
        print_expr(&arrow_over(TsArrowBody::Block(flat_probe_body()))),
        print_expr(&arrow_over(TsArrowBody::Multiline(flat_probe_body())))
    );
    let one_line = vec![
        TsStmt::const_stmt(
            TsBindingName::Ident("t".to_string()),
            None,
            TsExpr::Ident("a".to_string()),
            None,
        ),
        TsStmt::return_stmt(Some(TsExpr::Ident("t".to_string())), None),
    ];
    assert_eq!(
        print_expr(&arrow_over(TsArrowBody::Block(one_line))),
        "(a) => { const t = a; return t; }"
    );
}

/// 1A.39a (Decision E): `TsDecl::Function { inline: true }` is one line when its body fits,
/// and the ordinary multi-line function when a statement spans lines.
#[test]
fn an_inline_function_falls_back_to_multiline_when_its_body_spans_lines() {
    let function = |body: Vec<TsStmt>, inline: bool| {
        let mut program = TsProgram::new();
        program.push(TsStmt::decl(
            TsDecl::Function {
                name: "f".to_string(),
                generics: Vec::new(),
                params: Vec::new(),
                return_type: None,
                body,
                is_async: false,
                inline,
            },
            None,
        ));
        print(&program, "", "", "").text
    };
    let short = vec![TsStmt::return_stmt(
        Some(TsExpr::Ident("a".to_string())),
        None,
    )];
    assert_eq!(function(short, true), "function f() { return a; }\n");
    assert_eq!(
        function(flat_probe_body(), true),
        function(flat_probe_body(), false)
    );
}

/// An `if` whose inline block holds a multi-line expression (a block-bodied arrow in a
/// call argument, 1A.21) cannot be one line, so it takes the braced form, while a block of
/// one-line statements keeps `{ a; }`.
#[test]
fn an_inline_block_with_a_multiline_statement_takes_braces() {
    let id = |n: &str| TsExpr::Ident(n.to_string());
    let arrow = TsExpr::Arrow {
        params: vec![],
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Multiline(vec![TsStmt::return_stmt(
            Some(id("x")),
            None,
        )])),
    };
    let throw = |e: TsExpr| {
        TsStmt::throw_stmt(
            TsExpr::Call {
                callee: Box::new(id("fail")),
                args: vec![e],
            },
            None,
        )
    };
    let text = |stmt: TsStmt| {
        let mut program = TsProgram::new();
        program.push(stmt);
        print(&program, "x.bynk", "", "x.ts").text
    };
    assert_eq!(
        text(TsStmt::if_stmt(
            id("c"),
            TsStmt::inline_block(vec![throw(id("m"))], None),
            None
        )),
        "if (c) { throw fail(m); }\n"
    );
    assert_eq!(
        text(TsStmt::if_stmt(
            id("c"),
            TsStmt::inline_block(vec![throw(TsExpr::Paren(Box::new(arrow)))], None),
            None
        )),
        "if (c) {\n  throw fail((() => {\n    return x;\n  }));\n}\n"
    );
}

/// 1A.14 (Decision B of #3715, which asked for an `InlineBlock` arrow body):
/// the compact `{ s1; s2; }` form already exists as [`TsArrowBody::Block`],
/// so the short-circuit IIFEs use it. It prints on one line with a `const`
/// and a `return`, inside brackets and a call.
#[test]
fn a_compact_arrow_body_prints_a_const_and_a_return_on_one_line() {
    let arrow = TsExpr::Arrow {
        params: Vec::new(),
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Block(vec![
            TsStmt::const_stmt(
                TsBindingName::Ident("n".to_string()),
                None,
                TsExpr::Member {
                    object: Box::new(id("r")),
                    property: "value".to_string(),
                },
                None,
            ),
            TsStmt::return_stmt(Some(id("n")), None),
        ])),
    };
    let call = TsExpr::Paren(Box::new(iife(arrow)));
    let and = TsExpr::Binary {
        op: TsBinaryOp::And,
        left: Box::new(id("ok")),
        right: Box::new(call),
    };
    assert_eq!(
        print_expr(&and),
        "ok && ((() => { const n = r.value; return n; })())"
    );
}
