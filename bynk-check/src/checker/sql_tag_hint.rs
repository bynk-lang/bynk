//! The sql-prefix track (spine #5492), slice 6: the hint on a `"""sql` statement.
//!
//! A multi-line string tagged `sql` is a plain `String` (the tag is editor metadata). Where one is the
//! SQL text of a `D1` statement, either the text argument of `all`, `first` and `run` or the `sql` field
//! of a `SqlStatement`, a `sql"""…"""` literal says the same with its values as holes, bound and never
//! spliced, so the hint points at it. A statement kept in a `const` draws it too, and there it
//! suggests the function form, since a `const` cannot hold holes; a call of a function whose body is a
//! single `sql` literal is checked against the migrations as the `const` was.
//!
//! The hint never points at an experimental form: it is raised only where the literal itself would be
//! accepted, so a project that has not opted into `bynk.sql.typed` hears nothing.
//!
//! `--fix` rewrites only what it can prove equal: an inline literal text with a list-literal `params`
//! at the same call. Everything else is a suggestion in words.

use super::*;

/// The code of the hint.
pub const CODE: &str = "bynk.sql.tagged_statement";

/// The variants of `SqlValue` that wrap a plain value: `Text(x)` binds as the hole `\(x)` does.
const WRAPPING_VARIANTS: &[&str] = &[
    "Integer",
    "Real",
    "Text",
    "Blob",
    "Boolean",
    "Numeric",
    "Timestamp",
];

/// How a `"""sql` literal is written: where its tag and its body sit in the file.
struct Written {
    /// The tag's span, where the hint is reported.
    tag: Span,
    /// The offset just after the tag (the rest of the opening line, then the body).
    after_tag: usize,
}

/// The `"""sql` tag of the string literal at `lit`, when it is written that way.
fn written(source: &str, lit: Span) -> Option<Written> {
    let text = source.get(lit.range())?;
    // A raw literal (`r"""sql`) reads the same once it holds no backslash, which `rewrite` requires.
    let rest = text.strip_prefix('r').unwrap_or(text);
    let after_quotes = rest.strip_prefix("\"\"\"")?;
    let tag_len = after_quotes
        .bytes()
        .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
        .count();
    if &after_quotes[..tag_len] != "sql" {
        return None;
    }
    let tag_start = lit.start + (text.len() - after_quotes.len());
    Some(Written {
        tag: Span::new_in(lit.file, tag_start, tag_start + tag_len),
        after_tag: tag_start + tag_len,
    })
}

/// Where a statement's text comes from.
enum Origin<'a> {
    /// A literal written in the argument itself.
    Inline(&'a Expr),
    /// A literal bound to a `const` of this file.
    Const(&'a Expr, &'a str),
}

/// The literal a text operand is, when it is a plain string literal or a `const` bound to one in
/// this file.
fn origin<'a>(e: &'a Expr, ctx: &'a Ctx) -> Option<Origin<'a>> {
    match &e.kind {
        ExprKind::StrLit(_) => Some(Origin::Inline(e)),
        ExprKind::Ident(id) if ctx.lookup(id.name.as_str()).is_none() => {
            let mut current = ctx.input.consts.get(id.name.as_str())?;
            for _ in 0..=ctx.input.consts.len() {
                match &current.init.kind {
                    // Another file's constant is written in text this check is not reading.
                    ExprKind::StrLit(_) if current.init.span.file == e.span.file => {
                        return Some(Origin::Const(&current.init, current.name.name.as_str()));
                    }
                    ExprKind::Ident(next) => current = ctx.input.consts.get(next.name.as_str())?,
                    _ => return None,
                }
            }
            None
        }
        _ => None,
    }
}

/// The hint for the text argument `text` of a `D1` `all`, `first` or `run` whose parameters are
/// `params`.
pub(super) fn text_argument(text: &Expr, params: Option<&Expr>, ctx: &mut Ctx) {
    raise(text, params, false, ctx);
}

/// The hint for the `sql` field value `text` of a `SqlStatement`, written with `params` beside it.
pub(super) fn statement_field(text: &Expr, ctx: &mut Ctx) {
    raise(text, None, true, ctx);
}

fn raise(text: &Expr, params: Option<&Expr>, field: bool, ctx: &mut Ctx) {
    let Some(source) = ctx.input.source.clone() else {
        return;
    };
    // Only where the literal would be accepted: the hint never names an experimental form.
    if ctx
        .input
        .stability
        .policy
        .blocks(super::sql_literal::LITERAL_ITEM)
    {
        return;
    }
    let Some(origin) = origin(text, ctx) else {
        return;
    };
    let (lit, name) = match origin {
        Origin::Inline(lit) => (lit, None),
        Origin::Const(lit, name) => (lit, Some(name.to_string())),
    };
    let Some(w) = written(&source, lit.span) else {
        return;
    };
    // One hint per literal, however many statements use it.
    if ctx
        .errors
        .iter()
        .any(|e| e.category == CODE && e.span == w.tag)
    {
        return;
    }
    let mut err = CompileError::new(
        CODE,
        w.tag,
        "this `\"\"\"sql` string is a D1 statement: as a `sql` literal its values would be holes",
    );
    match name {
        Some(name) => {
            let holes = placeholders(&source, &w, lit.span).map(|p| p.len());
            err = err.with_note(const_note(&name, holes));
        }
        None if field => {
            err = err.with_note(
                "write `sql\"\"\"…\"\"\"` and each `?N` as a hole, `\\(value)`: the values are bound \
                 and never spliced into the text. `--fix` leaves a `SqlStatement` as it is",
            );
        }
        None => match rewrite(&source, &w, lit, params) {
            Ok(edits) => {
                err = err
                    .with_note(
                        "write `sql\"\"\"…\"\"\"` and each `?N` as a hole, `\\(value)`: the values \
                         are bound and never spliced into the text",
                    )
                    .with_suggestion(
                        "write the statement as a `sql` literal, with its values as holes",
                        edits,
                        Applicability::MachineApplicable,
                    );
            }
            Err(why) => {
                err = err.with_note(format!(
                    "write `sql\"\"\"…\"\"\"` and each `?N` as a hole, `\\(value)`: the values are \
                     bound and never spliced into the text. `--fix` leaves this one, because {why}"
                ));
            }
        },
    }
    ctx.errors.push(err);
}

/// The note for a statement kept in a `const`.
fn const_note(name: &str, holes: Option<usize>) -> String {
    let mut fn_name: String = name
        .chars()
        .next()
        .map(|c| c.to_ascii_lowercase())
        .into_iter()
        .collect();
    fn_name.push_str(name.get(1..).unwrap_or_default());
    if !fn_name.ends_with("Sql") {
        fn_name.push_str("Sql");
    }
    let params = match holes {
        Some(0) | None => String::new(),
        Some(_) => "a: A, b: B".to_string(),
    };
    format!(
        "a `const` cannot hold holes, so write a function: `fn {fn_name}({params}) -> Sql {{ \
         sql\"\"\"…\"\"\" }}`, each `?N` as the hole `\\(value)`, and pass `{fn_name}(…)` where \
         `{name}` and its parameters went. The compiler follows a function whose body is a single \
         `sql` literal and checks it against the migrations as it checks the `const`. `--fix` does \
         not rewrite a `const`"
    )
}

/// A placeholder written in a statement's text: where it is, how long, and its number.
struct Placeholder {
    start: usize,
    end: usize,
    index: usize,
}

/// The `?N` placeholders of the literal's body, or `None` when the text uses a form this does not
/// read (`?`, `:name`, `@name`, `$name`). A `?` inside a SQL string, a quoted identifier or a
/// comment is not a placeholder.
fn placeholders(source: &str, w: &Written, lit: Span) -> Option<Vec<Placeholder>> {
    let body = source.get(w.after_tag..lit.end)?;
    let b = body.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < b.len() {
                    if b[i] == q {
                        if b.get(i + 1) == Some(&q) {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'[' => {
                while i < b.len() && b[i] != b']' {
                    i += 1;
                }
                i += 1;
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            b'?' => {
                let start = i;
                i += 1;
                let digits = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                if i == digits {
                    return None;
                }
                let index: usize = body[digits..i].parse().ok()?;
                if index == 0 {
                    return None;
                }
                out.push(Placeholder {
                    start: w.after_tag + start,
                    end: w.after_tag + i,
                    index,
                });
            }
            b':' | b'@' | b'$' => {
                // A named parameter: a different form, left alone.
                if b.get(i + 1)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
                {
                    return None;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    Some(out)
}

/// The expression a parameter's hole holds: the payload of a wrapping variant (`Text(name)` binds as
/// `\(name)` does), or the element itself, which is a `SqlValue` and binds as one.
fn hole_expr(item: &Expr) -> &Expr {
    match &item.kind {
        ExprKind::Call {
            name,
            type_args,
            args,
            bindings: None,
            ..
        } if type_args.is_empty()
            && args.len() == 1
            && WRAPPING_VARIANTS.contains(&name.name.as_str()) =>
        {
            &args[0]
        }
        _ => item,
    }
}

/// The edits that turn the call's `"""sql` text and list-literal `params` into one `sql` literal, or
/// why they cannot be made safely.
fn rewrite(
    source: &str,
    w: &Written,
    lit: &Expr,
    params: Option<&Expr>,
) -> Result<Vec<(Span, String)>, &'static str> {
    let body = source
        .get(w.after_tag..lit.span.end)
        .ok_or("its text cannot be read")?;
    if body.contains('\\') {
        return Err("its text has a backslash, which a `sql` literal reads as an escape or a hole");
    }
    let marks = placeholders(source, w, lit.span)
        .ok_or("its text uses `?` or a named parameter rather than `?1`, `?2`")?;
    let items: &[Expr] = match params {
        Some(Expr {
            kind: ExprKind::ListLit(items, ..),
            ..
        }) => items,
        Some(_) => return Err("`params` is not a list written at the call"),
        None => &[],
    };
    let max = marks.iter().map(|m| m.index).max().unwrap_or(0);
    if max != items.len() {
        return Err("the placeholders and the parameters disagree in number");
    }
    // The text each placeholder becomes, and how often each is used.
    let mut uses = vec![0usize; items.len()];
    for m in &marks {
        uses[m.index - 1] += 1;
    }
    let mut holes: Vec<Option<String>> = vec![None; items.len()];
    for (n, item) in items.iter().enumerate() {
        if uses[n] == 0 {
            continue;
        }
        let expr = hole_expr(item);
        let text = source
            .get(expr.span.range())
            .ok_or("a parameter's text cannot be read")?;
        if text.contains(['\n', '"', '\\']) {
            return Err("a parameter is written over several lines or holds a string");
        }
        // A reused `?N` repeats its expression; only a name is as cheap and as plain repeated.
        if uses[n] > 1 && !matches!(expr.kind, ExprKind::Ident(_)) {
            return Err("a parameter used by more than one `?N` is not a bare name");
        }
        holes[n] = Some(format!("\\({text})"));
    }
    let mut out = String::from("sql\"\"\"");
    let mut at = w.after_tag;
    for m in &marks {
        out.push_str(&source[at..m.start]);
        out.push_str(holes[m.index - 1].as_deref().unwrap_or_default());
        at = m.end;
    }
    out.push_str(&source[at..lit.span.end]);
    let mut edits = vec![(lit.span, out)];
    if let Some(params) = params {
        // `, [..]` goes; a comment between the two arguments would go with it, so that is left.
        let between = source
            .get(lit.span.end..params.span.start)
            .ok_or("the arguments' text cannot be read")?;
        if between.trim() != "," {
            return Err("there is a comment between the arguments");
        }
        edits.push((
            Span::new_in(lit.span.file, lit.span.end, params.span.end),
            String::new(),
        ));
    }
    Ok(edits)
}
