//! The sql-prefix track (spine #5492), slice 6: the hint on a `"""sql` statement.
//!
//! A multi-line string tagged `sql` is a plain `String` (the tag is editor metadata). Where one is the
//! SQL text of a `D1`, `Postgres` or `MySql` statement, either the text argument of `all`, `first` and
//! `run` or the `sql` field of a statement record (which is also what `transaction` takes), a
//! `sql"""…"""` literal says the same with its values as holes, bound and never spliced, so the hint
//! points at it. Each backend writes its placeholders its own way (`?1`, `$1`, a bare `?`), and the
//! rewrite reads the backend's own. A statement kept in a `const` draws it too, and there it
//! suggests the function form, since a `const` cannot hold holes; a call of a function whose body is a
//! single `sql` literal is checked against the migrations as the `const` was.
//!
//! The hint never points at an experimental form: it is raised only where the literal itself would be
//! accepted, so a project that has not opted into `bynk.sql.typed` hears nothing.
//!
//! `--fix` rewrites only what it can prove equal: an inline literal text with a list-literal `params`
//! at the same call. Everything else is a suggestion in words.

use super::sql_literal::Backend;
use super::*;
use bynk_syntax::ast::StrTag;
use bynk_syntax::print::expr_to_string;

/// The code of the hint.
pub const CODE: &str = "bynk.sql.tagged_statement";

/// The variants of the backend's value type that wrap a plain value, so that `Text(x)` binds as the
/// hole `\(x)` does. The others (`PgJson`, `MySqlUnsigned`, …) have no plain type to stand for them and
/// keep their constructor.
fn wrapping_variants(backend: Backend) -> &'static [&'static str] {
    match backend {
        Backend::D1 => &[
            "Integer",
            "Real",
            "Text",
            "Blob",
            "Boolean",
            "Numeric",
            "Timestamp",
        ],
        Backend::Postgres => &[
            "PgInteger",
            "PgReal",
            "PgText",
            "PgBytea",
            "PgBoolean",
            "PgNumeric",
            "PgTimestamp",
        ],
        Backend::MySql => &[
            "MySqlInteger",
            "MySqlReal",
            "MySqlText",
            "MySqlBytes",
            "MySqlBoolean",
            "MySqlDecimal",
            "MySqlTimestamp",
        ],
    }
}

/// How the backend is named in a hint, the record its statements are, and how it writes a placeholder.
fn backend_name(backend: Backend) -> &'static str {
    match backend {
        Backend::D1 => "D1",
        Backend::Postgres => "Postgres",
        Backend::MySql => "MySQL",
    }
}

fn statement_record(backend: Backend) -> &'static str {
    match backend {
        Backend::D1 => super::d1::SQL_STATEMENT,
        Backend::Postgres => super::d1::PG_STATEMENT,
        Backend::MySql => super::d1::MYSQL_STATEMENT,
    }
}

fn placeholder_form(backend: Backend) -> &'static str {
    match backend {
        Backend::D1 => "`?N`",
        Backend::Postgres => "`$N`",
        Backend::MySql => "`?`",
    }
}

/// The literal a text operand is, with its text and tag, when it is a plain string literal or a
/// `const` bound to one: where the statement's text is written.
struct Origin<'a> {
    /// The string literal.
    lit: &'a Expr,
    /// Its decoded text.
    text: &'a str,
    /// Its `sql` tag.
    tag: &'a StrTag,
    /// The `const` it is bound to, when it is not written in the operand.
    constant: Option<&'a str>,
}

fn origin<'a>(e: &'a Expr, ctx: &'a Ctx) -> Option<Origin<'a>> {
    let tagged = |lit: &'a Expr, constant| match &lit.kind {
        ExprKind::StrLit(text, Some(tag)) if tag.name == "sql" => Some(Origin {
            lit,
            text,
            tag,
            constant,
        }),
        _ => None,
    };
    match &e.kind {
        ExprKind::StrLit(..) => tagged(e, None),
        ExprKind::Ident(id) if ctx.lookup(id.name.as_str()).is_none() => {
            let mut current = ctx.input.consts.get(id.name.as_str())?;
            for _ in 0..=ctx.input.consts.len() {
                match &current.init.kind {
                    ExprKind::StrLit(..) => {
                        return tagged(&current.init, Some(current.name.name.as_str()));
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

/// The hint for the text argument `text` of an `all`, `first` or `run` of `backend` whose parameters
/// are `params`.
pub(super) fn text_argument(backend: Backend, text: &Expr, params: Option<&Expr>, ctx: &mut Ctx) {
    raise(backend, text, params, false, ctx);
}

/// The hint for the `sql` field value `text` of a statement record of `backend`.
pub(super) fn statement_field(backend: Backend, text: &Expr, ctx: &mut Ctx) {
    raise(backend, text, None, true, ctx);
}

fn raise(backend: Backend, operand: &Expr, params: Option<&Expr>, field: bool, ctx: &mut Ctx) {
    // Only where the literal would be accepted: the hint never names an experimental form.
    if ctx
        .input
        .stability
        .policy
        .blocks(super::sql_literal::LITERAL_ITEM)
    {
        return;
    }
    let Some(o) = origin(operand, ctx) else {
        return;
    };
    // A hint is reported in the file being checked: a `const` of another file is reported where it
    // is used, at the operand, and one of this file at its tag.
    let at = match o.constant {
        Some(_) if o.lit.span.file != operand.span.file => operand.span,
        _ => o.tag.span,
    };
    // One hint per literal, however many statements use it.
    if ctx
        .errors
        .iter()
        .any(|e| e.category == CODE && e.span == at)
    {
        return;
    }
    let mut err = CompileError::new(
        CODE,
        at,
        format!(
            "this `\"\"\"sql` string is a {} statement: as a `sql` literal its values would be holes",
            backend_name(backend)
        ),
    );
    let form = placeholder_form(backend);
    match o.constant {
        Some(name) => {
            let holes = placeholders(o.text, backend).map(|p| p.len());
            err = err.with_note(const_note(name, holes, form));
        }
        None if field => {
            err = err.with_note(format!(
                "write `sql\"\"\"…\"\"\"` and each {form} as a hole, `\\(value)`: the values are bound \
                 and never spliced into the text. `--fix` leaves a `{record}` as it is. A `sql` \
                 literal is a whole statement, so a list of them goes to `{op}` directly, as a \
                 `List[Sql]`, in place of the `{record}` records",
                record = statement_record(backend),
                op = super::d1::batch_operation(statement_record(backend))
            ));
        }
        None => match rewrite(&o, backend, params) {
            Ok(edits) => {
                err = err
                    .with_note(format!(
                        "write `sql\"\"\"…\"\"\"` and each {form} as a hole, `\\(value)`: the values \
                         are bound and never spliced into the text"
                    ))
                    .with_suggestion(
                        "write the statement as a `sql` literal, with its values as holes",
                        edits,
                        Applicability::MachineApplicable,
                    );
            }
            Err(why) => {
                err = err.with_note(format!(
                    "write `sql\"\"\"…\"\"\"` and each {form} as a hole, `\\(value)`: the values are \
                     bound and never spliced into the text. `--fix` leaves this one, because {why}"
                ));
            }
        },
    }
    ctx.errors.push(err);
}

/// The note for a statement kept in a `const`.
fn const_note(name: &str, holes: Option<usize>, form: &str) -> String {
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
         sql\"\"\"…\"\"\" }}`, each {form} as the hole `\\(value)`, and pass `{fn_name}(…)` where \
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

/// The placeholders of the literal's body in the way `backend` writes them (`?1`, `$1`, a bare `?`
/// counted in order), or `None` when the text uses a form this does not read (a bare `?` for D1 or
/// Postgres, a named parameter, a dollar-quoted string). A placeholder-looking character inside a SQL
/// string, a quoted identifier or a comment is not one.
fn placeholders(body: &str, backend: Backend) -> Option<Vec<Placeholder>> {
    let b = body.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'\'' | b'"') => i = skip_quoted(b, i, q),
            b'`' if backend != Backend::Postgres => i = skip_quoted(b, i, b'`'),
            b'[' if backend == Backend::D1 => {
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
            // A `#` comment is one the literal's own placeholder check does not read as a comment, so
            // a `?` in it would be refused after the rewrite: left alone.
            b'#' if backend == Backend::MySql => return None,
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
                match backend {
                    Backend::D1 => {
                        if i == digits {
                            return None;
                        }
                        let index: usize = body[digits..i].parse().ok()?;
                        if index == 0 {
                            return None;
                        }
                        out.push(Placeholder {
                            start,
                            end: i,
                            index,
                        });
                    }
                    // MySQL's `?` is positional: the nth one is the nth parameter.
                    Backend::MySql => {
                        if i != digits {
                            return None;
                        }
                        out.push(Placeholder {
                            start,
                            end: i,
                            index: out.len() + 1,
                        });
                    }
                    // In Postgres a `?` is an operator or an error, never a parameter.
                    Backend::Postgres => return None,
                }
            }
            b'$' if backend == Backend::Postgres => {
                let start = i;
                i += 1;
                let digits = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                if i == digits {
                    // `$$…$$`, `$tag$…$tag$` or a name: not read.
                    return None;
                }
                let index: usize = body[digits..i].parse().ok()?;
                if index == 0 {
                    return None;
                }
                out.push(Placeholder {
                    start,
                    end: i,
                    index,
                });
            }
            b':' | b'@' | b'$' if backend == Backend::D1 => {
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

/// The offset after the quoted run that opens at `i`, a doubled quote being an escaped one.
fn skip_quoted(b: &[u8], mut i: usize, q: u8) -> usize {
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
    i + 1
}

/// The expression a parameter's hole holds: the payload of a wrapping variant (`Text(name)` binds as
/// `\(name)` does), or the element itself, which is a value of the backend and binds as one.
fn hole_expr(item: &Expr, backend: Backend) -> &Expr {
    match &item.kind {
        ExprKind::Call {
            name,
            type_args,
            args,
            bindings: None,
            ..
        } if type_args.is_empty()
            && args.len() == 1
            && wrapping_variants(backend).contains(&name.name.as_str()) =>
        {
            &args[0]
        }
        _ => item,
    }
}

/// The edits that turn the call's `"""sql` text and list-literal `params` into one `sql` literal, or
/// why they cannot be made safely.
fn rewrite(
    o: &Origin,
    backend: Backend,
    params: Option<&Expr>,
) -> Result<Vec<(Span, String)>, &'static str> {
    if o.text.contains('\\') {
        return Err("its text has a backslash, which a `sql` literal reads as an escape or a hole");
    }
    let marks = placeholders(o.text, backend)
        .ok_or("its text uses a placeholder form this does not read, or a named parameter")?;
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
        let expr = hole_expr(item, backend);
        let text = expr_to_string(expr);
        if text.contains(['\n', '"', '\\']) {
            return Err("a parameter is written over several lines or holds a string");
        }
        // A reused placeholder repeats its expression; only a name is as cheap and as plain repeated.
        if uses[n] > 1 && !matches!(expr.kind, ExprKind::Ident(_)) {
            return Err("a parameter used by more than one placeholder is not a bare name");
        }
        holes[n] = Some(format!("\\({text})"));
    }
    let mut body = String::new();
    let mut at = 0;
    for m in &marks {
        body.push_str(&o.text[at..m.start]);
        body.push_str(holes[m.index - 1].as_deref().unwrap_or_default());
        at = m.end;
    }
    body.push_str(&o.text[at..]);
    // The body again, each line under the indentation the closing delimiter had.
    let indent = &o.tag.indent;
    let mut out = String::from("sql\"\"\"\n");
    for line in body.split('\n') {
        if !line.is_empty() {
            out.push_str(indent);
            out.push_str(line);
        }
        out.push('\n');
    }
    out.push_str(indent);
    out.push_str("\"\"\"");
    let mut edits = vec![(o.lit.span, out)];
    if let Some(params) = params {
        // `, [..]` goes. Only a gap of one comma and whitespace is read (`text, [..]`, or the two
        // on separate lines as `bynk fmt` lays out a long call), since a comment in a longer gap
        // would go with it.
        let follow = &o.tag.follow;
        if !follow.starts_with(',') || params.span.start != o.lit.span.end + follow.len() {
            return Err(
                "the arguments are not written `text, [params]`, with only whitespace between",
            );
        }
        edits.push((
            Span::new_in(o.lit.span.file, o.lit.span.end, params.span.end),
            String::new(),
        ));
    }
    Ok(edits)
}
