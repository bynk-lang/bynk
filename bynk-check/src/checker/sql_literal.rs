//! The sql-prefix track (spine #5492), slice 2: the `sql"…"` literal and its type `Sql`.
//!
//! A `sql"…"` literal is an opaque `Sql` (declared by the platform standard library): constant text, with each
//! `\(hole)` a value bound to a parameter and never spliced into the text. A hole's *type* picks the
//! value it binds (the table in `classify`), one table for every backend; the backend picks the
//! family (`Text`, `PgText`, `MySqlText`) where a statement is consumed. A `Sql` has no constructor
//! and no conversion from a `String`, so every `Sql`, wherever it came from, has constant text and
//! bound holes.
//!
//! Where a `Sql` is consumed by a derived `D1` (`all`, `first`, `run`, `batch`) the call is lowered
//! to the two-argument operation, and its statement is recorded as a [`D1SqlSite`] so the migrations
//! check it as they check a literal `String`. `site_text` and `follow` say which statement a
//! `Sql` operand is: a literal written in the argument, a hole-free constant, or a call of a function
//! whose body is a single `sql` literal.

use super::*;

/// The gate's synthetic path for the literal, as `bynk.html.typed.literal` is for a fragment.
pub const LITERAL_ITEM: &str = "bynk.sql.typed.literal";

/// The type the platform standard library declares.
pub(crate) const SQL_TYPE: &str = "Sql";

/// D1's limit on bound parameters in one statement.
pub const MAX_PARAMETERS: usize = 100;

/// The code of a hole of a type no value binds from.
pub const HOLE_TYPE: &str = "bynk.sql.hole_type";
/// The code of a hole holding another backend's value.
pub const VALUE_BACKEND_MISMATCH: &str = "bynk.sql.value_backend_mismatch";
/// The code of a statement with more bound parameters than D1 takes.
pub const TOO_MANY_PARAMETERS: &str = "bynk.sql.too_many_parameters";
/// The code of a literal that needs a type its unit does not name.
pub const NEEDS_TYPE: &str = "bynk.sql.type_not_in_scope";
/// The code of a placeholder (`?`, `?1`) written in a literal's text.
pub const PLACEHOLDER_IN_LITERAL: &str = "bynk.sql.placeholder_in_literal";

/// What a hole of a `sql` literal binds, from its static type. The emitter reads it to build the
/// value; the backend's family is chosen where the statement is consumed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlHole {
    Text,
    Integer,
    Real,
    Boolean,
    Numeric,
    Timestamp,
    Blob,
    /// A `SqlValue`: written by hand, so it binds as itself.
    Value,
    /// An `Option[T]`: `NULL` for `None`, else as `T`.
    Optional(Box<SqlHole>),
}

impl SqlHole {
    /// The name of the value this binds for D1, as the platform's `SqlValue` spells it.
    pub fn d1_variant(&self) -> &'static str {
        match self {
            SqlHole::Text => "Text",
            SqlHole::Integer => "Integer",
            SqlHole::Real => "Real",
            SqlHole::Boolean => "Boolean",
            SqlHole::Numeric => "Numeric",
            SqlHole::Timestamp => "Timestamp",
            SqlHole::Blob => "Blob",
            SqlHole::Value => "SqlValue",
            SqlHole::Optional(inner) => inner.d1_variant(),
        }
    }
}

/// The platform's `Sql`, when the unit has it in scope.
pub(crate) fn sql_ty(ctx: &Ctx) -> Option<TyId> {
    let decl = ctx.input.types.get(SQL_TYPE)?;
    super::d1::is_cloudflare_type(SQL_TYPE, &ctx.input.types)
        .then(|| crate::checker::named_ty(decl, ctx.tys))
}

/// Whether `ty` is `Sql`.
pub(crate) fn is_sql(ty: TyId, ctx: &Ctx) -> bool {
    matches!(&*ctx.tys.get(ty), Ty::Named { name, .. }
        if name == SQL_TYPE && super::d1::is_cloudflare_type(name, &ctx.input.types))
}

fn needs_type(span: Span, what: &str, ctx: &mut Ctx) {
    ctx.errors.push(
        CompileError::new(
            NEEDS_TYPE,
            span,
            format!("{what} needs `Sql` in scope, which this unit does not name"),
        )
        .with_note(super::d1::consume_note(SQL_TYPE)),
    );
}

fn refused(span: Span, shown: &str, why: &str) -> CompileError {
    CompileError::new(
        HOLE_TYPE,
        span,
        format!("a `{shown}` cannot be a hole of a `sql` literal"),
    )
    .with_note(why.to_string())
}

/// What a hole of type `ty` binds, or why none does. The one table for every backend: the hole's
/// type picks the variant, and the backend picks the family.
fn classify(ty: TyId, span: Span, ctx: &Ctx) -> Result<SqlHole, CompileError> {
    let shown = ty.display(ctx.tys);
    let types = &ctx.input.types;
    match &*ctx.tys.get(ty) {
        Ty::Base(b) => match b {
            BaseType::String => Ok(SqlHole::Text),
            BaseType::Int => Ok(SqlHole::Integer),
            BaseType::Float => Ok(SqlHole::Real),
            BaseType::Bool => Ok(SqlHole::Boolean),
            BaseType::Decimal => Ok(SqlHole::Numeric),
            BaseType::Instant => Ok(SqlHole::Timestamp),
            BaseType::Bytes => Ok(SqlHole::Blob),
            _ => Err(refused(
                span,
                &shown,
                "bind a `Duration` as its milliseconds, `\\(d.toMillis())`, which is the integer a \
                 column holds",
            )),
        },
        Ty::Option(inner) => match classify(*inner, span, ctx)? {
            SqlHole::Optional(_) => Err(refused(
                span,
                &shown,
                "an `Option` of an `Option` has two kinds of absence, and a column has one `NULL`; \
                 flatten it first",
            )),
            hole => Ok(SqlHole::Optional(Box::new(hole))),
        },
        Ty::List(_) => Err(refused(
            span,
            &shown,
            "a list is one parameter per element, and the statement's text would depend on how many \
             there are; bind it as one JSON text and expand it in the statement: \
             `WHERE id IN (SELECT value FROM json_each(\\(Json.encode(ids))))`",
        )),
        Ty::Named { name, kind, .. } => {
            if let Some(decl) = types.get(name) {
                if crate::context_checks::secret_kind(decl).is_some() {
                    return Err(refused(
                        span,
                        &shown,
                        "a `Secret` has no text to bind, and a SQL parameter is the wrong place for one",
                    ));
                }
                if super::d1::is_cloudflare_type(name, types) {
                    return match name.as_str() {
                        "SqlValue" => Ok(SqlHole::Value),
                        "PgValue" | "MySqlValue" => Err(CompileError::new(
                            VALUE_BACKEND_MISMATCH,
                            span,
                            format!("a `{shown}` binds only in a statement of its own backend"),
                        )
                        .with_note(
                            "a `sql` literal is consumed by `D1` here, whose values are `SqlValue`s; \
                             bind the hole from a `String`, an `Int` or another plain value",
                        )),
                        _ => Err(refused(
                            span,
                            &shown,
                            "only a plain value, an `Option` of one, or a `SqlValue` binds",
                        )),
                    };
                }
            } else if matches!(name.as_str(), "Secret" | "Authorization" | "ApiKeyValue") {
                return Err(refused(
                    span,
                    &shown,
                    "a `Secret` has no text to bind, and a SQL parameter is the wrong place for one",
                ));
            }
            match kind {
                NamedKind::Refined(b) => classify(ctx.tys.intern(Ty::Base(*b)), span, ctx),
                // A project's opaque type binds as its base; another first-party one (`Html`,
                // `Href`, a queue handle) is no value to store.
                NamedKind::Opaque(b)
                    if types.get(name).is_some_and(|d| {
                        d.span.file.0 < crate::project_model::FIRSTPARTY_FILE_ID_BASE
                    }) =>
                {
                    classify(ctx.tys.intern(Ty::Base(*b)), span, ctx)
                }
                NamedKind::Opaque(_) => Err(refused(
                    span,
                    &shown,
                    "markup, a URL and the other first-party opaque types are not values a column holds",
                )),
                _ => Err(refused(
                    span,
                    &shown,
                    "a record, a sum or an enum is not one value; bind the field or the name you mean, \
                     as a `String` or an `Int`",
                )),
            }
        }
        _ => Err(refused(
            span,
            &shown,
            "only a plain value, an `Option` of one, or a `SqlValue` binds",
        )),
    }
}

/// The text of a statement of `parts` as D1 reads it: the literal's chunks, with `?1`, `?2`, … where
/// the holes were. A hole's own value is never part of the text.
pub fn lowered_text(parts: &[InterpPart]) -> String {
    let mut out = String::new();
    let mut n = 0;
    for part in parts {
        match part {
            InterpPart::Chunk(text) => out.push_str(text),
            InterpPart::Hole(_) => {
                n += 1;
                out.push('?');
                out.push_str(&n.to_string());
            }
        }
    }
    out
}

/// The number of holes of `parts`.
pub fn hole_count(parts: &[InterpPart]) -> usize {
    parts
        .iter()
        .filter(|p| matches!(p, InterpPart::Hole(_)))
        .count()
}

/// Whether `text` holds a placeholder (`?`, `?1`) outside a SQL string, a quoted identifier and a
/// comment. A literal binds its holes itself, numbering them in order, so one the author wrote would
/// share a number with a hole and bind to it silently.
fn has_placeholder(text: &str) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < b.len() {
                    if b[i] == q {
                        // A doubled quote is an escaped one.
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
            b'?' => return true,
            _ => i += 1,
        }
    }
    false
}

/// Type `sql"…"`: `Sql`, each hole judged by its type. The treatment of each hole is recorded for
/// the emitter as [`Callee::SqlLit`].
pub(super) fn check_sql_literal(expr: &Expr, parts: &[InterpPart], ctx: &mut Ctx) -> Option<TyId> {
    super::calls::refuse_experimental(LITERAL_ITEM, expr.span, ctx);
    let before = ctx.errors.len();
    // Type every hole first, so a hole's own error is reported whatever the statement is.
    let holes: Vec<(&Expr, Option<TyId>)> = parts
        .iter()
        .filter_map(|p| match p {
            InterpPart::Hole(h) => Some(h.as_ref()),
            InterpPart::Chunk(_) => None,
        })
        .map(|h| (h, type_of(h, None, ctx)))
        .collect();
    let Some(sql) = sql_ty(ctx) else {
        needs_type(expr.span, "a `sql\"…\"` literal", ctx);
        return None;
    };
    let mut kinds = Vec::with_capacity(holes.len());
    for (hole, ty) in &holes {
        let Some(ty) = ty else { continue };
        match classify(*ty, hole.span, ctx) {
            Ok(kind) => kinds.push(kind),
            Err(err) => ctx.errors.push(err),
        }
    }
    for part in parts {
        if let InterpPart::Chunk(text) = part
            && has_placeholder(text)
        {
            ctx.errors.push(
                CompileError::new(
                    PLACEHOLDER_IN_LITERAL,
                    expr.span,
                    "a `sql` literal's text holds a `?` placeholder",
                )
                .with_note(
                    "the literal numbers its own holes, so write each value as a hole, `\\(value)`, \
                     in place of `?1`",
                ),
            );
            break;
        }
    }
    if holes.len() > MAX_PARAMETERS {
        ctx.errors.push(
            CompileError::new(
                TOO_MANY_PARAMETERS,
                expr.span,
                format!(
                    "this statement binds {} parameters, and D1 takes at most {MAX_PARAMETERS}",
                    holes.len()
                ),
            )
            .with_note(
                "bind a list as one JSON text and expand it with `json_each`, or split the \
                 statement; a value used twice is bound twice",
            ),
        );
    }
    if ctx.errors.len() == before && kinds.len() == holes.len() {
        ctx.callees.insert(expr.id, Callee::SqlLit(kinds));
    }
    Some(sql)
}

/// What a `Sql` operand of a consuming call is, known at compile time.
pub(crate) struct Statement {
    /// The statement as D1 reads it.
    pub text: String,
    /// The number of values it binds.
    pub holes: usize,
    /// Where a diagnostic about it is reported: the literal.
    pub span: Span,
}

/// The statement a `Sql` operand is, when it is fixed at compile time: a literal written in place, a
/// constant declared `Sql` whose value is a hole-free literal (constants are static), or a call of a
/// function whose body is a single `sql` literal. `None` for anything else, which is not checked
/// against the migrations.
pub(crate) fn site_text(e: &Expr, ctx: &Ctx) -> Option<Statement> {
    match &e.kind {
        ExprKind::SqlLit(parts) => Some(statement(parts, e.span)),
        ExprKind::Paren(inner) => site_text(inner, ctx),
        ExprKind::Ident(id) if ctx.lookup(id.name.as_str()).is_none() => {
            // A chain longer than the constants in scope is a cycle, already reported.
            let mut current = ctx.input.consts.get(id.name.as_str())?;
            for _ in 0..=ctx.input.consts.len() {
                match &current.init.kind {
                    ExprKind::SqlLit(parts) => return Some(statement(parts, current.init.span)),
                    ExprKind::Ident(next) => current = ctx.input.consts.get(next.name.as_str())?,
                    _ => return None,
                }
            }
            None
        }
        ExprKind::Call { .. } => match ctx.callees.get(&e.id)? {
            Callee::Fn(decl, _) => follow(decl),
            _ => None,
        },
        _ => None,
    }
}

fn statement(parts: &[InterpPart], span: Span) -> Statement {
    Statement {
        text: lowered_text(parts),
        holes: hole_count(parts),
        span,
    }
}

/// The statement of a function whose body is a single `sql` literal (a block with no statement,
/// ending in one): what the function returns, whatever its arguments. A function with any other body
/// is not followed.
fn follow(decl: &FnDecl) -> Option<Statement> {
    let body = &decl.body;
    if !body.statements.is_empty() {
        return None;
    }
    match &body.tail.kind {
        ExprKind::SqlLit(parts) => Some(statement(parts, body.tail.span)),
        _ => None,
    }
}

/// The platform's `SqlStatement`, when the unit has it in scope.
fn statement_ty(ctx: &Ctx) -> Option<TyId> {
    let decl = ctx.input.types.get(super::d1::SQL_STATEMENT)?;
    super::d1::is_cloudflare_type(super::d1::SQL_STATEMENT, &ctx.input.types)
        .then(|| crate::checker::named_ty(decl, ctx.tys))
}

/// `q.asD1()` on a `Sql`: the `SqlStatement` it lowers to, whose text is a literal's and whose
/// parameters are the holes' values. Reading out is no use of a capability, and the result is a
/// record the statement checks already trust (its text came from a literal), so it is allowed
/// wherever a `Sql` is. `None` when the receiver is not a `Sql` or the method is not a read-out.
pub(super) fn check_read_out(
    recv_ty: TyId,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    if !is_sql(recv_ty, ctx) {
        return None;
    }
    if method.name != "asD1" {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!("`Sql` has no method `{}`", method.name),
            )
            .with_note(
                "a `Sql` is read out with `asD1()`, as the `SqlStatement` a `D1` call binds",
            ),
        );
        return Some(None);
    }
    if !args.is_empty() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`asD1` takes no arguments, but {} given", args.len()),
        ));
        return Some(None);
    }
    let Some(statement) = statement_ty(ctx) else {
        needs_type(span, "`asD1()`", ctx);
        return Some(None);
    };
    ctx.callees.insert(expr_id, Callee::SqlAsD1);
    Some(Some(statement))
}

/// A call of a derived `D1` operation whose statement is a `Sql` (`all`, `first` and `run` with the
/// one argument, `batch` with a `List[Sql]`), or `None` when the call is any other. The call is the
/// existing operation: the emitter binds the lowered text and values, so no signature changes, and
/// `stub D1.all(…)` and `expect D1.all called with sql == …` see the lowered `?1…` text. Each
/// statement fixed at compile time is recorded as a site, so the migrations check it as they check
/// a literal `String`.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_operand(
    derived_from: Option<&(String, String)>,
    cap: &str,
    method: &str,
    op: &CapabilityOpInfo,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    let Some(from) = derived_from else {
        return check_analytics_operand(cap, method, op, args, span, ctx);
    };
    if !super::d1::is_d1_instance(from) {
        return None;
    }
    let [arg] = args else { return None };
    let sites = match method {
        "all" | "first" | "run" if op.params.len() == 2 => {
            let ty = type_of(arg, None, ctx);
            if !ty.is_some_and(|t| is_sql(t, ctx)) {
                if ty.is_some() {
                    let mut err = CompileError::new(
                        "bynk.capability.op_arity",
                        span,
                        format!(
                            "capability operation `{cap}.{method}` expects 2 argument(s), but 1 given"
                        ),
                    );
                    err = err.with_note(
                        "pass the SQL text and its `params`, or one `Sql` (`sql\"…\"`), whose holes are \
                         its parameters",
                    );
                    ctx.errors.push(err);
                }
                return Some(None);
            }
            site_text(arg, ctx)
                .map(|s| single_site(cap, method, s))
                .into_iter()
                .collect()
        }
        "batch" if is_sql_batch_candidate(arg) => {
            let Some(ty) = type_of(arg, None, ctx) else {
                return Some(None);
            };
            let is_sql_list = matches!(&*ctx.tys.get(ty), Ty::List(e) if is_sql(*e, ctx));
            if !is_sql_list {
                // Not a list of `Sql`: judged as the declared `List[SqlStatement]` it is.
                let param = op.params[0];
                if !compatible(ty, param, ctx.tys) {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.argument_mismatch",
                        arg.span,
                        format!(
                            "argument 1 to capability `{cap}.{method}` has type `{}`, but parameter expects `{}`",
                            ty.display(ctx.tys),
                            param.display(ctx.tys)
                        ),
                    ));
                }
                return Some(Some(op.return_ty));
            }
            batch_sites(cap, arg, ctx)
        }
        _ => return None,
    };
    if let Some(Callee::Capability { sql_sites, .. }) = ctx.callees.get_mut(&expr_id) {
        *sql_sites = sites;
    }
    Some(Some(op.return_ty))
}

/// `AnalyticsSql.query(Instance, q)` with a `Sql`, or `None` when the call is not that form. The
/// holes are the query's parameters, bound `$1`, `$2`, … as Analytics Engine's SQL API reads them, so
/// the call is the declared three-argument operation once lowered. `{dataset}` is no hole: it is a
/// literal brace in the text, which the binding fills with the instance's table. The query is not
/// checked against a schema (the platform alone checks it), so nothing is recorded as a site.
pub(super) fn check_analytics_operand(
    cap: &str,
    method: &str,
    op: &CapabilityOpInfo,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    if !super::d1::is_analytics_sql_query(cap, method, ctx) || op.params.len() != 3 {
        return None;
    }
    let [_, query] = args else { return None };
    if !type_of(query, None, ctx).is_some_and(|t| is_sql(t, ctx)) {
        let mut err = CompileError::new(
            "bynk.capability.op_arity",
            span,
            format!("capability operation `{cap}.{method}` expects 3 argument(s), but 2 given"),
        );
        err = err.with_note(super::d1::ANALYTICS_QUERY_HELP);
        ctx.errors.push(err);
        return Some(None);
    }
    super::d1::check_analytics_instance(method, args, ctx);
    Some(Some(op.return_ty))
}

/// Whether a `batch` argument may be a list of `Sql`, so its type is read before it is judged: a
/// list literal of record constructions is the existing form and is left to the usual check.
fn is_sql_batch_candidate(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::ListLit(items, ..) => items
            .first()
            .is_some_and(|i| !matches!(i.kind, ExprKind::RecordConstruction { .. })),
        _ => true,
    }
}

fn single_site(cap: &str, method: &str, s: Statement) -> Box<super::d1::D1SqlSite> {
    Box::new(site(cap, method, s, None))
}

fn site(
    cap: &str,
    op: &str,
    s: Statement,
    batch: Option<super::d1::BatchPosition>,
) -> super::d1::D1SqlSite {
    super::d1::D1SqlSite {
        cap: cap.to_string(),
        op: op.to_string(),
        text: s.text,
        span: s.span,
        row: None,
        decimals: Vec::new(),
        conventions: Box::default(),
        passed: Some(s.holes),
        literal: None,
        batch,
        peek: None,
        seed: false,
    }
}

/// The statements of a `batch` list literal that are fixed at compile time, each in its position, so
/// the batch is checked in order against the schema the earlier statements leave.
#[allow(clippy::vec_box)]
fn batch_sites(cap: &str, list: &Expr, ctx: &Ctx) -> Vec<Box<super::d1::D1SqlSite>> {
    let ExprKind::ListLit(items, ..) = &list.kind else {
        return Vec::new();
    };
    let group = list.span.start;
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let s = site_text(item, ctx)?;
            Some(Box::new(site(
                cap,
                "batch",
                s,
                Some(super::d1::BatchPosition { group, index }),
            )))
        })
        .collect()
}
