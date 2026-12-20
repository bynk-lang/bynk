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

/// The backend a `Sql` is consumed by: it picks the placeholder (`?1`, `$1`, `?`) and the family of
/// value (`SqlValue`, `PgValue`, `MySqlValue`) each hole binds as. A literal does not know it; the
/// consuming call, or the read-out method, does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    D1,
    Postgres,
    MySql,
}

impl Backend {
    /// The backend of a derived instance of the platform capability `base`.
    pub fn of_base(base: &str) -> Option<Backend> {
        match base {
            "D1" => Some(Backend::D1),
            "Postgres" => Some(Backend::Postgres),
            "MySql" => Some(Backend::MySql),
            _ => None,
        }
    }

    /// The tag the run-time lowering takes.
    pub fn tag(self) -> &'static str {
        match self {
            Backend::D1 => "d1",
            Backend::Postgres => "pg",
            Backend::MySql => "mysql",
        }
    }

    /// The record the backend's multi-statement call takes.
    fn statement_type(self) -> &'static str {
        match self {
            Backend::D1 => super::d1::SQL_STATEMENT,
            Backend::Postgres => super::d1::PG_STATEMENT,
            Backend::MySql => super::d1::MYSQL_STATEMENT,
        }
    }

    /// The operation that takes a list of statements.
    fn batch_op(self) -> &'static str {
        match self {
            Backend::D1 => "batch",
            Backend::Postgres | Backend::MySql => "transaction",
        }
    }

    /// The read-out method of a `Sql` for this backend.
    pub fn read_out(self) -> &'static str {
        match self {
            Backend::D1 => "asD1",
            Backend::Postgres => "asPostgres",
            Backend::MySql => "asMySql",
        }
    }

    /// Where the statement's `n`th parameter (counting from 1) is written.
    fn placeholder(self, n: usize) -> String {
        match self {
            Backend::D1 => format!("?{n}"),
            Backend::Postgres => format!("${n}"),
            Backend::MySql => "?".to_string(),
        }
    }

    /// The name of the value type a hole of this backend's own family is written as.
    fn value_type(self) -> &'static str {
        match self {
            Backend::D1 => "SqlValue",
            Backend::Postgres => "PgValue",
            Backend::MySql => "MySqlValue",
        }
    }
}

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
    /// A `SqlValue`, `PgValue` or `MySqlValue`: written by hand, so it binds as itself, in a
    /// statement of its own backend.
    Value(Backend),
    /// An `Option[T]`: `NULL` for `None`, else as `T`.
    Optional(Box<SqlHole>),
}

impl SqlHole {
    /// The backend of a hand-written value this hole is, through an `Option`.
    fn explicit(&self) -> Option<Backend> {
        match self {
            SqlHole::Value(b) => Some(*b),
            SqlHole::Optional(inner) => inner.explicit(),
            _ => None,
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

fn needs_type(span: Span, what: &str, name: &str, ctx: &mut Ctx) {
    ctx.errors.push(
        CompileError::new(
            NEEDS_TYPE,
            span,
            format!("{what} needs `{name}` in scope, which this unit does not name"),
        )
        .with_note(super::d1::consume_note(name)),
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
                        "SqlValue" => Ok(SqlHole::Value(Backend::D1)),
                        "PgValue" => Ok(SqlHole::Value(Backend::Postgres)),
                        "MySqlValue" => Ok(SqlHole::Value(Backend::MySql)),
                        _ => Err(refused(
                            span,
                            &shown,
                            "only a plain value, an `Option` of one, or a backend's value type binds",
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
            "only a plain value, an `Option` of one, or a backend's value type binds",
        )),
    }
}

/// The literal's chunks: the text between the holes, so `chunks.len()` is one more than the holes.
pub fn chunks_of(parts: &[InterpPart]) -> Vec<String> {
    let mut chunks = vec![String::new()];
    for part in parts {
        match part {
            InterpPart::Chunk(text) => {
                if let Some(last) = chunks.last_mut() {
                    last.push_str(text);
                }
            }
            InterpPart::Hole(_) => chunks.push(String::new()),
        }
    }
    chunks
}

/// Whether `text` holds a placeholder (`?`, `?1`, `$1`) outside a SQL string, a quoted identifier and a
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
            b'$' if b.get(i + 1).is_some_and(u8::is_ascii_digit) => return true,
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
        needs_type(expr.span, "a `sql\"…\"` literal", SQL_TYPE, ctx);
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
                    "a `sql` literal's text holds a `?` or `$n` placeholder",
                )
                .with_note(
                    "the literal numbers its own holes, so write each value as a hole, `\\(value)`, \
                     in place of the placeholder",
                ),
            );
            break;
        }
    }
    if ctx.errors.len() == before && kinds.len() == holes.len() {
        ctx.callees.insert(expr.id, Callee::SqlLit(kinds.clone()));
        // A hand-written value belongs to one backend, and a `Sql` carries none, so it is allowed
        // only where the consuming call is in view: the call that takes the literal as written, or
        // `asD1()`, `asPostgres()` or `asMySql()` on it. Those calls lift this refusal; any other
        // place the literal is written (a `let`, a constant, a function body) leaves it.
        if let Some((i, b)) = kinds
            .iter()
            .enumerate()
            .find_map(|(i, k)| k.explicit().map(|b| (i, b)))
        {
            ctx.errors.push(
                CompileError::new(
                    VALUE_BACKEND_MISMATCH,
                    expr.span,
                    format!(
                        "{BACKEND_NOT_IN_VIEW} (hole {} is a `{}`)",
                        i + 1,
                        b.value_type()
                    ),
                )
                .with_note(
                    "write the literal directly in the call that consumes it (`Db.run(sql\"…\")`) \
                     or read it out on the literal itself (`sql\"…\".asPostgres()`); or bind the \
                     hole from a `String`, an `Int`, an `Option[…]` or another plain value, which \
                     binds in any backend",
                ),
            );
        }
    }
    Some(sql)
}

/// What a backend-specific hole is refused with where no consuming call is in view.
const BACKEND_NOT_IN_VIEW: &str =
    "a hole of a backend-specific value type binds only where the statement's backend is in view";

/// A `sql` literal written as `e` (looking through parentheses) is in view of the call that
/// consumes it, so its backend-specific holes are judged against that backend there: lifts the
/// refusal the literal itself raised.
pub(crate) fn in_view(e: &Expr, ctx: &mut Ctx) {
    let mut e = e;
    while let ExprKind::Paren(inner) = &e.kind {
        e = inner;
    }
    if matches!(e.kind, ExprKind::SqlLit(_)) {
        let span = e.span;
        ctx.errors.retain(|err| {
            !(err.category == VALUE_BACKEND_MISMATCH
                && err.span == span
                && err.message.starts_with(BACKEND_NOT_IN_VIEW))
        });
    }
}

/// What a `Sql` operand of a consuming call is, known at compile time.
pub(crate) struct Statement {
    /// The literal's text between its holes: one more than the holes there are.
    pub chunks: Vec<String>,
    /// What each hole binds, when the literal was typed in this unit (it is written in the call).
    pub kinds: Option<Vec<SqlHole>>,
    /// Where a diagnostic about it is reported: the literal.
    pub span: Span,
}

impl Statement {
    /// The number of values it binds.
    pub fn holes(&self) -> usize {
        self.chunks.len() - 1
    }

    /// The statement as `backend` reads it: the chunks, with a placeholder where each hole was. A
    /// hole's own value is never part of the text.
    pub fn text(&self, backend: Backend) -> String {
        let mut out = String::new();
        for (i, chunk) in self.chunks.iter().enumerate() {
            if i > 0 {
                out.push_str(&backend.placeholder(i));
            }
            out.push_str(chunk);
        }
        out
    }
}

/// The statement a `Sql` operand is, when it is fixed at compile time: a literal written in place, a
/// constant declared `Sql` whose value is a hole-free literal (constants are static), or a call of a
/// function whose body is a single `sql` literal. `None` for anything else, which is not checked
/// against the schema.
pub(crate) fn site_text(e: &Expr, ctx: &Ctx) -> Option<Statement> {
    match &e.kind {
        ExprKind::SqlLit(parts) => Some(statement(parts, e, ctx)),
        ExprKind::Paren(inner) => site_text(inner, ctx),
        ExprKind::Ident(id) if ctx.lookup(id.name.as_str()).is_none() => {
            // A chain longer than the constants in scope is a cycle, already reported.
            let mut current = ctx.input.consts.get(id.name.as_str())?;
            for _ in 0..=ctx.input.consts.len() {
                match &current.init.kind {
                    ExprKind::SqlLit(parts) => return Some(statement(parts, &current.init, ctx)),
                    ExprKind::Ident(next) => current = ctx.input.consts.get(next.name.as_str())?,
                    _ => return None,
                }
            }
            None
        }
        ExprKind::Call { .. } => match ctx.callees.get(&e.id)? {
            Callee::Fn(decl, _) => follow(decl, ctx),
            _ => None,
        },
        _ => None,
    }
}

fn statement(parts: &[InterpPart], literal: &Expr, ctx: &Ctx) -> Statement {
    let kinds = match ctx.callees.get(&literal.id) {
        Some(Callee::SqlLit(kinds)) => Some(kinds.clone()),
        _ => None,
    };
    Statement {
        chunks: chunks_of(parts),
        kinds,
        span: literal.span,
    }
}

/// The statement of a function whose body is a single `sql` literal (a block with no statement,
/// ending in one): what the function returns, whatever its arguments. A function with any other body
/// is not followed.
fn follow(decl: &FnDecl, ctx: &Ctx) -> Option<Statement> {
    let body = &decl.body;
    if !body.statements.is_empty() {
        return None;
    }
    match &body.tail.kind {
        ExprKind::SqlLit(parts) => Some(statement(parts, &body.tail, ctx)),
        _ => None,
    }
}

/// The record `backend`'s multi-statement call takes, when the unit has it in scope.
fn statement_ty(backend: Backend, ctx: &Ctx) -> Option<TyId> {
    let name = backend.statement_type();
    let decl = ctx.input.types.get(name)?;
    super::d1::is_cloudflare_type(name, &ctx.input.types)
        .then(|| crate::checker::named_ty(decl, ctx.tys))
}

/// What consuming `s` as `backend` refuses: more holes than D1 binds, and a hand-written value of
/// another backend's family. Only a statement typed in this unit (a literal written in the call)
/// has its holes known; any other is held to the same rules where the run-time lowering writes it.
pub(crate) fn consume_checks(backend: Backend, s: &Statement, at: Span, ctx: &mut Ctx) {
    if backend == Backend::D1 && s.holes() > MAX_PARAMETERS {
        ctx.errors.push(
            CompileError::new(
                TOO_MANY_PARAMETERS,
                at,
                format!(
                    "this statement binds {} parameters, and D1 takes at most {MAX_PARAMETERS}",
                    s.holes()
                ),
            )
            .with_note(
                "bind a list as one JSON text and expand it with `json_each`, or split the \
                 statement; a value used twice is bound twice",
            ),
        );
    }
    let Some(kinds) = &s.kinds else { return };
    if let Some((i, other)) = kinds
        .iter()
        .enumerate()
        .find_map(|(i, k)| k.explicit().filter(|b| *b != backend).map(|b| (i, b)))
    {
        ctx.errors.push(
            CompileError::new(
                VALUE_BACKEND_MISMATCH,
                at,
                format!(
                    "hole {} is a `{}`, which binds only in a statement of its own backend",
                    i + 1,
                    other.value_type()
                ),
            )
            .with_note(format!(
                "this statement is consumed by `{}`, whose values are `{}`s; bind the hole from a \
                 `String`, an `Int` or another plain value, which binds in any backend",
                backend_name(backend),
                backend.value_type()
            )),
        );
    }
}

fn backend_name(backend: Backend) -> &'static str {
    match backend {
        Backend::D1 => "D1",
        Backend::Postgres => "Postgres",
        Backend::MySql => "MySql",
    }
}

/// `q.asD1()`, `q.asPostgres()` and `q.asMySql()` on a `Sql`: the statement record each lowers to,
/// whose text is a literal's and whose parameters are the holes' values. Reading out is no use of
/// a capability, and the result is a record the statement checks already trust (its text came from
/// a literal), so it is allowed wherever a `Sql` is. `None` when the receiver is not a `Sql`.
pub(super) fn check_read_out(
    recv: &Expr,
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
    let Some(backend) = [Backend::D1, Backend::Postgres, Backend::MySql]
        .into_iter()
        .find(|b| b.read_out() == method.name)
    else {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!("`Sql` has no method `{}`", method.name),
            )
            .with_note(
                "a `Sql` is read out with `asD1()`, `asPostgres()` or `asMySql()`, as the statement \
                 record that backend's call binds",
            ),
        );
        return Some(None);
    };
    if !args.is_empty() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`{}` takes no arguments, but {} given",
                backend.read_out(),
                args.len()
            ),
        ));
        return Some(None);
    }
    let Some(statement) = statement_ty(backend, ctx) else {
        needs_type(
            span,
            &format!("`{}()`", backend.read_out()),
            backend.statement_type(),
            ctx,
        );
        return Some(None);
    };
    in_view(recv, ctx);
    if let Some(s) = site_text(recv, ctx) {
        consume_checks(backend, &s, span, ctx);
    }
    ctx.callees.insert(expr_id, Callee::SqlAsStatement(backend));
    Some(Some(statement))
}

/// A call of a derived `D1`, `Postgres` or `MySql` operation whose statement is a `Sql` (`all`,
/// `first` and `run` with the one argument, `batch` or `transaction` with a `List[Sql]`), or `None`
/// when the call is any other. The call is the existing operation: the emitter binds the lowered
/// text and values, so no signature changes, and `stub D1.all(…)` and `expect D1.all called with
/// sql == …` see the lowered text (`?1…`, `$1…` or `?`). A D1 statement fixed at compile time is
/// recorded as a site, so the migrations check it as they check a literal `String`; a Postgres or
/// MySQL one is checked at once against the `schema.sql`, as a literal one is.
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
    let Some((unit, base)) = derived_from else {
        return check_analytics_operand(cap, method, op, args, span, ctx);
    };
    let backend = Backend::of_base(base).filter(|_| super::d1::is_platform_unit(unit))?;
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
            in_view(arg, ctx);
            match site_text(arg, ctx) {
                Some(s) => {
                    consume_checks(backend, &s, arg.span, ctx);
                    check_text(backend, &s, ctx);
                    sites_of(backend, cap, method, s, None)
                }
                None => Vec::new(),
            }
        }
        m if m == backend.batch_op() && is_sql_batch_candidate(arg) => {
            let Some(ty) = type_of(arg, None, ctx) else {
                return Some(None);
            };
            let is_sql_list = matches!(&*ctx.tys.get(ty), Ty::List(e) if is_sql(*e, ctx));
            if !is_sql_list {
                // Not a list of `Sql`: judged as the declared `List` of statement records it is.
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
            batch_sites(backend, cap, method, arg, ctx)
        }
        _ => return None,
    };
    if let Some(Callee::Capability {
        sql_sites,
        sql_backend,
        ..
    }) = ctx.callees.get_mut(&expr_id)
    {
        *sql_sites = sites;
        *sql_backend = Some(backend);
    }
    Some(Some(op.return_ty))
}

/// The H4 and H5 checks of a statement consumed by Postgres or MySQL, against its lowered text, when
/// the project has a `schema.sql`. D1's are the migrations' sites.
fn check_text(backend: Backend, s: &Statement, ctx: &mut Ctx) {
    let text = s.text(backend);
    let passed = Some(s.holes());
    let before = ctx.errors.len();
    match backend {
        Backend::D1 => {}
        Backend::Postgres => super::d1::check_pg_text_counted(&text, s.span, passed, ctx),
        Backend::MySql => super::d1::check_mysql_text_counted(&text, s.span, passed, ctx),
    }
    // A function followed from several calls is the same literal: report it once.
    let added = ctx.errors.split_off(before);
    for err in added {
        let seen = ctx.errors[..before]
            .iter()
            .any(|e| e.category == err.category && e.span == err.span && e.message == err.message);
        if !seen {
            ctx.errors.push(err);
        }
    }
}

/// The D1 sites of a statement: one, or none for Postgres and MySQL, whose text is checked at once.
#[allow(clippy::vec_box)]
fn sites_of(
    backend: Backend,
    cap: &str,
    op: &str,
    s: Statement,
    batch: Option<super::d1::BatchPosition>,
) -> Vec<Box<super::d1::D1SqlSite>> {
    if backend == Backend::D1 {
        vec![Box::new(site(cap, op, s, batch))]
    } else {
        Vec::new()
    }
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

fn site(
    cap: &str,
    op: &str,
    s: Statement,
    batch: Option<super::d1::BatchPosition>,
) -> super::d1::D1SqlSite {
    super::d1::D1SqlSite {
        cap: cap.to_string(),
        op: op.to_string(),
        text: s.text(Backend::D1),
        span: s.span,
        row: None,
        decimals: Vec::new(),
        conventions: Box::default(),
        passed: Some(s.holes()),
        literal: None,
        batch,
        peek: None,
        seed: false,
    }
}

/// The statements of a `batch` or `transaction` list literal that are fixed at compile time, each
/// in its position, so a D1 batch is checked in order against the schema the earlier statements
/// leave.
#[allow(clippy::vec_box)]
fn batch_sites(
    backend: Backend,
    cap: &str,
    op: &str,
    list: &Expr,
    ctx: &mut Ctx,
) -> Vec<Box<super::d1::D1SqlSite>> {
    let ExprKind::ListLit(items, ..) = &list.kind else {
        return Vec::new();
    };
    let group = list.span.start;
    let mut sites = Vec::new();
    for (index, item) in items.iter().enumerate() {
        in_view(item, ctx);
        let Some(s) = site_text(item, ctx) else {
            continue;
        };
        consume_checks(backend, &s, item.span, ctx);
        check_text(backend, &s, ctx);
        sites.extend(sites_of(
            backend,
            cap,
            op,
            s,
            Some(super::d1::BatchPosition { group, index }),
        ));
    }
    sites
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statement(chunks: &[&str]) -> Statement {
        Statement {
            chunks: chunks.iter().map(|c| c.to_string()).collect(),
            kinds: None,
            span: Span::default(),
        }
    }

    #[test]
    fn a_statement_is_written_with_each_backends_placeholders() {
        let s = statement(&["select a where x = ", " or y = ", " and z = ", ""]);
        assert_eq!(s.holes(), 3);
        assert_eq!(
            s.text(Backend::D1),
            "select a where x = ?1 or y = ?2 and z = ?3"
        );
        assert_eq!(
            s.text(Backend::Postgres),
            "select a where x = $1 or y = $2 and z = $3"
        );
        assert_eq!(
            s.text(Backend::MySql),
            "select a where x = ? or y = ? and z = ?"
        );
    }

    #[test]
    fn a_hole_free_statement_is_its_text() {
        let s = statement(&["select 1"]);
        assert_eq!(s.holes(), 0);
        assert_eq!(s.text(Backend::Postgres), "select 1");
    }

    #[test]
    fn a_written_placeholder_is_found_outside_strings_and_comments_only() {
        assert!(has_placeholder("select ?"));
        assert!(has_placeholder("select ?1"));
        assert!(has_placeholder("select $1"));
        assert!(!has_placeholder("select '?' , \"?\", `?` -- ?\n"));
        assert!(!has_placeholder("select '$1' /* $2 ? */"));
        assert!(!has_placeholder("select $a"));
    }

    #[test]
    fn a_hand_written_value_has_its_own_backend_through_an_option() {
        let hole = SqlHole::Optional(Box::new(SqlHole::Value(Backend::Postgres)));
        assert_eq!(hole.explicit(), Some(Backend::Postgres));
        assert_eq!(SqlHole::Text.explicit(), None);
    }

    #[test]
    fn the_backends_are_found_by_the_capability_they_derive_from() {
        assert_eq!(Backend::of_base("D1"), Some(Backend::D1));
        assert_eq!(Backend::of_base("Postgres"), Some(Backend::Postgres));
        assert_eq!(Backend::of_base("MySql"), Some(Backend::MySql));
        assert_eq!(Backend::of_base("Kv"), None);
        assert_eq!(Backend::Postgres.read_out(), "asPostgres");
        assert_eq!(Backend::MySql.tag(), "mysql");
    }
}
