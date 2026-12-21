//! P4c (#2628): the checker's half of `bynk.cloudflare`'s `D1`.
//!
//! - **Literal-only SQL.** `all`/`first`/`run`'s SQL argument, and every
//!   `SqlStatement`'s `sql`, must be a string literal (`bynk.types.sql_not_literal`),
//!   so data reaches a statement only through its bound `SqlValue` parameters.
//! - **`SqlStatement` stays in-process.** A decoded statement would carry SQL
//!   that was never a literal, so the type is non-storable and non-boundary
//!   (`bynk.types.sql_statement_at_boundary`), and no `Json` codec target.
//! - **`Json.decodeSql[T]`'s row shape** (`bynk.types.sql_row_shape`): `T` is a
//!   record of scalar columns, or a `List` of one.

use super::sql_literal::Backend;
use super::*;

/// The first-party record a `D1.batch` statement is.
pub(crate) const SQL_STATEMENT: &str = "SqlStatement";

/// The `D1` operations whose first argument is SQL text.
const SQL_TEXT_OPS: &[&str] = &["all", "first", "run"];

/// Hyperdrive H3 (#3320): the first-party record a `Postgres.transaction`
/// statement is. It is held to the same rules as [`SQL_STATEMENT`].
pub(crate) const PG_STATEMENT: &str = "PgStatement";

/// Hyperdrive H5 (#3322): the first-party record a `MySql.transaction`
/// statement is, held to the same rules.
pub(crate) const MYSQL_STATEMENT: &str = "MySqlStatement";

/// Whether `name`, in the project's type table, is `bynk.cloudflare`'s own
/// `SqlStatement` or `PgStatement`, found by its declaration's file as the
/// crypto key types are.
pub(crate) fn is_sql_statement_type(name: &str, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    (name == SQL_STATEMENT
        || name == PG_STATEMENT
        || name == MYSQL_STATEMENT
        || name == super::sql_literal::SQL_TYPE)
        && types.get(name).is_some_and(|decl| {
            crate::firstparty::unit(crate::firstparty::CLOUDFLARE_UNIT).is_some_and(|unit| {
                decl.span.file == crate::project_model::firstparty_file_id(unit)
            })
        })
}

/// Whether the type named `name` in `types` is the platform library's own, found by its
/// declaration's file as [`is_sql_statement_type`] finds the statement records.
pub(crate) fn is_cloudflare_type(name: &str, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    types.get(name).is_some_and(|decl| {
        crate::firstparty::unit(crate::firstparty::CLOUDFLARE_UNIT)
            .is_some_and(|unit| decl.span.file == crate::project_model::firstparty_file_id(unit))
    })
}

/// Whether `unit` is the platform library, the one that declares `D1`, `Postgres` and `MySql`.
pub(crate) fn is_platform_unit(unit: &str) -> bool {
    unit == crate::firstparty::CLOUDFLARE_UNIT
}

/// The note that tells a unit how to bring the platform type `name` into scope.
pub(crate) fn consume_note(name: &str) -> String {
    format!("add `consumes bynk.cloudflare {{ {name} }}`")
}

/// #3070: one literal SQL statement of a derived `D1` instance, as the project
/// phase prepares it against the migrations' schema.
#[derive(Debug, Clone)]
pub struct D1SqlSite {
    /// The capability the call is on (`Orders`), whose instance names the database.
    pub cap: String,
    /// The method (`all`, `first`, `run`, `select`, `firstAs`).
    pub op: String,
    /// The statement as SQLite sees it; for `select`/`firstAs` the composed
    /// `SELECT <columns> <tail>`.
    pub text: String,
    /// The literal's span: where every diagnostic is reported.
    pub span: Span,
    /// For `select`/`firstAs`: the row type and its field names (the columns the
    /// compiler wrote), so a missing one is reported against the type.
    pub row: Option<(String, Vec<String>)>,
    /// #4200: the row's `Decimal` fields, which a SQLite column holds exactly only as
    /// `TEXT`: the numeric affinities hand the value back as a JSON number.
    pub decimals: Vec<String>,
    /// #4046: the row's other columns with a storage convention (see [`Conventions`]).
    pub conventions: Box<Conventions>,
    /// The number of values passed, when the list is a list literal.
    pub passed: Option<usize>,
    /// #3108: for `select`/`firstAs`, the literal's own decoded text and where it
    /// begins in [`text`](Self::text) (a signed offset: the compiler's
    /// `SELECT <columns> ` prefix, less the leading whitespace trimmed from the
    /// literal), so an error offset in `text` maps back into the literal. `None`
    /// when `text` is the literal itself.
    pub literal: Option<(String, isize)>,
    /// #3197: for a statement written inline in a `batch` list literal, the
    /// batch (the list's start offset, which is unique per call) and the
    /// statement's position in the list. A batch's statements are checked in
    /// order, each against the schema the earlier ones leave. `None` for any
    /// other call.
    pub batch: Option<BatchPosition>,
    /// #3147: for a statement read through `D1.peek`, the participant whose
    /// database it reads (`shop.orders`) and its capability (`Orders`; `cap`
    /// is the handle's own name). Such a statement must not write.
    pub peek: Option<(String, String)>,
    /// #3563: set with `peek` for a statement written through `D1.seed`: it
    /// belongs to the participant's database all the same, but it must write
    /// data, and must not change the schema.
    pub seed: bool,
}

/// #3197: where a statement sits in its `batch` list literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchPosition {
    /// The list literal's start offset: identifies the batch call.
    pub group: usize,
    /// The statement's zero-based position in the list.
    pub index: usize,
}

/// #3139: which value a name holds, on the way from a literal D1 read to the
/// `Json.decodeSql` that decodes its rows.
#[derive(Debug, Clone)]
pub struct RowLink {
    /// The statement whose rows these are.
    pub site: D1SqlSite,
    /// `false`: the read's whole `Result` (`let r <- Cap.all(…)`); `true`: the
    /// text inside its `Ok` (`Ok(x)`, or `Ok(Some(x))` for `first`).
    pub payload: bool,
}

/// #3139: a `Json.decodeSql[T](x)` linked to the statement `x`'s rows came from.
#[derive(Debug, Clone)]
pub struct D1DecodeSite {
    pub site: D1SqlSite,
    /// The row record decoded.
    pub row: String,
    /// The row's required fields: those not of an `Option` type.
    pub required: Vec<String>,
    /// #4200: the row's `Decimal` fields (see [`D1SqlSite::decimals`]).
    pub decimals: Vec<String>,
    /// #4046: see [`D1SqlSite::conventions`].
    pub conventions: Box<Conventions>,
    /// The `decodeSql` call, where a missing column is reported.
    pub span: Span,
}

/// The statement a recorded SQL argument names: a literal's own site, or the
/// one a `const` carries.
fn site_of(callee: Option<&Callee>) -> Option<&D1SqlSite> {
    match callee? {
        Callee::D1Sql(site) => Some(site),
        Callee::Const(_, Some(site)) => Some(site),
        _ => None,
    }
}

/// #3139: after `let r <- Cap.all(<literal>, …)` (or `first`) binds `r`, link it
/// to the statement. The `let … else` form binds a hidden name the same way.
pub(crate) fn link_effect_let(l: &LetStmt, ctx: &mut Ctx) {
    let ExprKind::MethodCall { method, args, .. } = &l.value.kind else {
        return;
    };
    if !matches!(method.name.as_str(), "all" | "first") {
        return;
    }
    let Some(sql) = args.first() else { return };
    let Some(site) = site_of(ctx.callees.get(&sql.id)) else {
        return;
    };
    if site.op != method.name {
        return;
    }
    let site = site.clone();
    let depth = ctx.scopes.len() - 1;
    ctx.row_links.insert(
        (depth, l.name.name.clone()),
        RowLink {
            site,
            payload: false,
        },
    );
}

/// #3139: in `match r { Ok(x) => … }` (`Ok(Some(x))` for a `first`), where `r`
/// holds a D1 read's `Result`, link the binder `x` to the same statement. Called
/// in the arm's own scope, after the pattern bound its names.
pub(crate) fn link_match_arm(discriminant: &Expr, pattern: &Pattern, ctx: &mut Ctx) {
    let ExprKind::Ident(id) = &discriminant.kind else {
        return;
    };
    let Some(link) = ctx.row_link(&id.name).filter(|l| !l.payload).cloned() else {
        return;
    };
    // The payload pattern of `Ok(…)`, then through `Some(…)` for a `first`.
    fn payload<'p>(p: &'p Pattern, variant: &str) -> Option<&'p Pattern> {
        match p {
            Pattern::Variant {
                variant: v,
                bindings,
                type_name: None,
                ..
            } if v.name == variant && bindings.len() == 1 => Some(bindings[0].pattern()),
            _ => None,
        }
    }
    let Some(mut inner) = payload(pattern, "Ok") else {
        return;
    };
    if link.site.op == "first" {
        let Some(some) = payload(inner, "Some") else {
            return;
        };
        inner = some;
    }
    let Pattern::Binding(x) = inner else { return };
    let depth = ctx.scopes.len() - 1;
    ctx.row_links.insert(
        (depth, x.name.clone()),
        RowLink {
            site: link.site,
            payload: true,
        },
    );
}

/// #3139: `Json.decodeSql[t](arg)` where `arg` is the text of a literal D1 read:
/// record the pairing for the project phase. `t` has passed `check_row_shape`.
pub(crate) fn record_decode(arg: &Expr, call_span: Span, t: TyId, ctx: &mut Ctx) {
    let ExprKind::Ident(id) = &arg.kind else {
        return;
    };
    let Some(link) = ctx.row_link(&id.name).filter(|l| l.payload).cloned() else {
        return;
    };
    let row = match &*ctx.tys.get(t) {
        Ty::List(r) => *r,
        _ => t,
    };
    let Ty::Named { name, .. } = &*ctx.tys.get(row) else {
        return;
    };
    let name = name.clone();
    let Some(TypeBody::Record(record)) = ctx.input.types.get(&name).map(|d| &d.body) else {
        return;
    };
    let required = record
        .fields
        .iter()
        .filter(|f| !matches!(f.type_ref, TypeRef::Option(..)))
        .map(|f| f.name.name.clone())
        .collect();
    ctx.callees.insert(
        arg.id,
        Callee::D1Decode(D1DecodeSite {
            site: link.site,
            decimals: row_base_fields(&name, &ctx.input.types, BaseType::Decimal),
            conventions: Box::new(row_conventions(&name, &ctx.input.types)),
            row: name,
            required,
            span: call_span,
        }),
    );
}

/// The length of a list-literal argument; `None` when the list is a name, a
/// call or anything whose length is not fixed by the text.
fn literal_list_len(e: Option<&Expr>, ctx: &Ctx) -> Option<usize> {
    match &e?.kind {
        ExprKind::ListLit(items, ..) => Some(items.len()),
        // #3108: a `let` bound to a list literal in scope.
        ExprKind::Ident(id) => ctx.let_list_len(&id.name),
        _ => None,
    }
}

/// #3065: the text of a SQL argument that is fixed at compile time: a string
/// literal, or a bare reference to a `String` constant whose value, following
/// constant-to-constant references, is a plain string literal. A constant's
/// initialiser is a closed static set (`consts::static_error`: no operators,
/// calls or interpolation), so such a name can carry no run-time input, and the
/// checker judges the very text the call sends. `None` for anything else: a
/// parameter, a `let` binding (locals shadow a constant of the same name), a
/// field, a call, or a constant not declared exactly `String`.
pub(crate) fn sql_literal_text(e: &Expr, ctx: &Ctx) -> Option<String> {
    match &e.kind {
        ExprKind::StrLit(s, ..) => Some(s.clone()),
        ExprKind::Ident(id) if ctx.lookup(id.name.as_str()).is_none() => {
            // A chain longer than the constants in scope is a cycle, already
            // `bynk.resolve.const_cycle`; the bound keeps this total.
            let start = ctx.input.consts.get(id.name.as_str())?;
            let lit = crate::consts::chain_literal(
                start,
                BaseType::String,
                ctx.input.consts.len(),
                |n| ctx.input.consts.get(n),
            )?;
            match &lit.kind {
                ExprKind::StrLit(s, ..) => Some(s.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn sql_not_literal(span: Span, what: &str) -> CompileError {
    sql_not_literal_with(span, what, "`?1`, `?2`")
}

/// [`sql_not_literal`], naming the placeholders of the dialect the call is in
/// (`$1`, `$2` for `Postgres`, #3318).
pub(crate) fn sql_not_literal_with(span: Span, what: &str, placeholders: &str) -> CompileError {
    CompileError::new(
        "bynk.types.sql_not_literal",
        span,
        format!("{what} must be a string literal or a `String` constant bound to one"),
    )
    .with_note(format!(
        "pass values as {placeholders}, … parameters in `params`, which are bound, never \
         spliced into the text; SQL built at run time could be injected. A `const` \
         `String` bound to a literal is accepted, since its value is fixed at compile time"
    ))
}

/// A call to a derived instance of `D1`: its SQL argument must be a literal.
/// Keyed on the resolved base, not the method name, so a user capability
/// with an `all` operation is untouched.
pub(crate) fn check_sql_argument(
    derived_from: Option<&(String, String)>,
    cap: &str,
    method: &str,
    args: &[Expr],
    ctx: &mut Ctx,
) {
    let Some((unit, base)) = derived_from else {
        return;
    };
    if unit != crate::firstparty::CLOUDFLARE_UNIT {
        return;
    }
    // Hyperdrive H1 (#3318, ADR 0666 B): a `Postgres` statement's SQL is a
    // literal too. It is not recorded as a site: the schema a site is prepared
    // against is a D1 migration's SQLite, which says nothing of Postgres.
    if base == "Postgres" && SQL_TEXT_OPS.contains(&method) {
        if let Some(sql) = args.first() {
            match sql_literal_text(sql, ctx) {
                None => ctx.errors.push(sql_not_literal_with(
                    sql.span,
                    &format!("the SQL of `{cap}.{method}`"),
                    "`$1`, `$2`",
                )),
                // Hyperdrive H4 (#3321): with a `schema.sql`, the text is checked.
                Some(text) => {
                    super::sql_tag_hint::text_argument(Backend::Postgres, sql, args.get(1), ctx);
                    check_pg_text(&text, sql.span, args.get(1), ctx)
                }
            }
        }
        return;
    }
    if base == "Postgres" && method == "transaction" {
        check_pg_transaction(args.first(), ctx);
        return;
    }
    // Hyperdrive H5 (#3322): a `MySql` statement is held to the same rules, with
    // `?` placeholders and MySQL's parser for the `schema.sql` check.
    if base == "MySql" && SQL_TEXT_OPS.contains(&method) {
        if let Some(sql) = args.first() {
            match sql_literal_text(sql, ctx) {
                None => ctx.errors.push(sql_not_literal_with(
                    sql.span,
                    &format!("the SQL of `{cap}.{method}`"),
                    "`?`",
                )),
                Some(text) => {
                    super::sql_tag_hint::text_argument(Backend::MySql, sql, args.get(1), ctx);
                    check_mysql_text(&text, sql.span, args.get(1), ctx)
                }
            }
        }
        return;
    }
    if base == "MySql" && method == "transaction" {
        check_mysql_transaction(args.first(), ctx);
        return;
    }
    if base != "D1" {
        return;
    }
    if method == "batch" {
        record_batch_sites(cap, args.first(), ctx);
        return;
    }
    if !SQL_TEXT_OPS.contains(&method) {
        return;
    }
    if let Some(sql) = args.first() {
        if let Some(text) = sql_literal_text(sql, ctx) {
            super::sql_tag_hint::text_argument(Backend::D1, sql, args.get(1), ctx);
            ctx.callees.insert(
                sql.id,
                Callee::D1Sql(D1SqlSite {
                    cap: cap.to_string(),
                    op: method.to_string(),
                    text,
                    span: sql.span,
                    row: None,
                    decimals: Vec::new(),
                    conventions: Box::default(),
                    passed: literal_list_len(args.get(1), ctx),
                    literal: None,
                    batch: None,
                    peek: None,
                    seed: false,
                }),
            );
        } else {
            ctx.errors.push(sql_not_literal(
                sql.span,
                &format!("the SQL of `{cap}.{method}`"),
            ));
        }
    }
}

/// #4104: whether this call is `AnalyticsSql.query` of `bynk.cloudflare`, found by the unit the
/// name was consumed from, so a user capability of the same name is untouched.
pub(crate) fn is_analytics_sql_query(cap: &str, method: &str, ctx: &Ctx) -> bool {
    cap == "AnalyticsSql"
        && method == "query"
        && ctx
            .input
            .cross_context
            .flattened_caps
            .get(cap)
            .is_some_and(|unit| unit == crate::firstparty::CLOUDFLARE_UNIT)
}

/// #4104: what to write instead of SQL built at run time, or of the old two-argument call.
pub(crate) const ANALYTICS_QUERY_HELP: &str = "name the dataset with `{dataset}` and pass the `Analytics` instance: \
     `AnalyticsSql.query(Signups, \"… FROM {dataset} …\", params)`";

/// Whether `info` is an instance of `bynk.cloudflare`'s `Analytics`.
fn is_analytics_instance(info: &CapabilityInfo) -> bool {
    info.derived_from.as_ref().is_some_and(|(unit, base)| {
        unit == crate::firstparty::CLOUDFLARE_UNIT && base == "Analytics"
    })
}

/// #4104: `AnalyticsSql.query(dataset, sql, params)`. The SQL is a literal or a `String` constant,
/// as for the other SQL capabilities, so no request data can reach the text and reach another
/// dataset; the dataset is named by a `{dataset}` placeholder, filled from the `Analytics`
/// instance passed first, which must itself be in `given`. The instance is not an ordinary value
/// (a capability is not one), so it is checked here and left out of the generic argument typing.
/// The instance's identifier is recorded as a `dataset` read of that capability, which is how the
/// emitter knows to pass its table: the rule is decided once, here.
pub(crate) fn check_analytics_sql_query(op: &str, args: &[Expr], ctx: &mut Ctx) {
    check_analytics_instance(op, args, ctx);
    if let Some(sql) = args.get(1)
        && sql_literal_text(sql, ctx).is_none()
    {
        ctx.errors.push(
            sql_not_literal_with(
                sql.span,
                &format!("the SQL of `AnalyticsSql.{op}`"),
                "`$1`, `$2`",
            )
            .with_note(ANALYTICS_QUERY_HELP),
        );
    }
}

/// The first argument of `AnalyticsSql.query` / `select`: the `Analytics` instance whose dataset is
/// read, recorded as a `dataset` read of that capability.
pub(crate) fn check_analytics_instance(op: &str, args: &[Expr], ctx: &mut Ctx) {
    if let Some(first) = args.first() {
        let instance = match &first.kind {
            ExprKind::Ident(id) => Some(id),
            _ => None,
        };
        match instance {
            Some(id)
                if ctx
                    .caps
                    .capabilities
                    .get(&id.name)
                    .is_some_and(is_analytics_instance) =>
            {
                ctx.refs.record(id.span, SymbolKind::Capability, &id.name);
                ctx.caps.given_used.insert(id.name.clone());
                ctx.callees.insert(
                    first.id,
                    Callee::Capability {
                        cap: id.name.clone(),
                        op: "dataset".to_string(),
                        wire: None,
                        first_party: None,
                        event: None,
                        type_args: Vec::new(),
                        sql_sites: Vec::new(),
                        sql_backend: None,
},
                );
            }
            // An `Analytics` instance the handler does not list: the only case "add it to `given`"
            // is the advice for.
            Some(id)
                if !ctx.caps.capabilities.contains_key(&id.name)
                    && ctx
                        .caps
                        .declared_capabilities
                        .get(&id.name)
                        .is_some_and(is_analytics_instance) =>
            {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.given.undeclared_capability",
                        id.span,
                        format!(
                            "capability `{}` is used but not listed in the handler's `given` clause",
                            id.name
                        ),
                    )
                    .with_note(format!(
                        "add `{}` to the handler's `given` clause: the dataset named in `AnalyticsSql.query` is a capability this handler uses",
                        id.name
                    )),
                );
            }
            _ => ctx.errors.push(
                CompileError::new(
                    "bynk.types.argument_mismatch",
                    first.span,
                    format!(
                        "the first argument of `AnalyticsSql.{op}` is the `Analytics` instance whose dataset the query reads"
                    ),
                )
                .with_note(ANALYTICS_QUERY_HELP),
            ),
        }
    }
}

/// #3108: `batch([SqlStatement { sql: "…", params: […] }, …])`. Each statement
/// written inline in the list literal is a site on the batch's own binding
/// (a statement built elsewhere isn't tied to one, so it stays unchecked). A
/// non-literal `sql` is already `bynk.types.sql_not_literal`, from
/// [`check_statement_fields`].
fn record_batch_sites(cap: &str, list: Option<&Expr>, ctx: &mut Ctx) {
    let Some(Expr {
        kind: ExprKind::ListLit(items, ..),
        ..
    }) = list
    else {
        return;
    };
    let group = list.map_or(0, |l| l.span.start);
    for (index, item) in items.iter().enumerate() {
        let ExprKind::RecordConstruction {
            type_name, fields, ..
        } = &item.kind
        else {
            continue;
        };
        if type_name.name != SQL_STATEMENT {
            continue;
        }
        let field = |name: &str| {
            fields
                .iter()
                .find(|f| f.name.name == name)
                .and_then(|f| f.value.as_ref())
        };
        let Some(sql) = field("sql") else { continue };
        let Some(text) = sql_literal_text(sql, ctx) else {
            continue;
        };
        let passed = literal_list_len(field("params"), ctx);
        ctx.callees.insert(
            sql.id,
            Callee::D1Sql(D1SqlSite {
                cap: cap.to_string(),
                op: "batch".to_string(),
                text,
                span: sql.span,
                row: None,
                decimals: Vec::new(),
                conventions: Box::default(),
                passed,
                literal: None,
                batch: Some(BatchPosition { group, index }),
                peek: None,
                seed: false,
            }),
        );
    }
}

/// Hyperdrive H4 (#3321, ADR 0799 G): the checks of a literal `Postgres`
/// statement's text, when the project supplies a `schema.sql`; nothing without
/// one. `params` is the call's parameter list, whose length is checked when it
/// is written out.
fn check_pg_text(text: &str, span: Span, params: Option<&Expr>, ctx: &mut Ctx) {
    let passed = literal_list_len(params, ctx);
    check_pg_text_counted(text, span, passed, ctx);
}

/// [`check_pg_text`] for a statement whose parameter count is already known (a `sql` literal's holes).
pub(crate) fn check_pg_text_counted(text: &str, span: Span, passed: Option<usize>, ctx: &mut Ctx) {
    if !ctx.input.stability.policy.pg_sql {
        return;
    }
    for problem in crate::pg_sql::check_statement(text, passed) {
        ctx.errors.push(pg_problem(problem, span));
    }
}

/// `Postgres.transaction([PgStatement { sql: "…", params: […] }, …])`: each
/// statement written inline in the list literal is checked as a call's SQL is. A
/// non-literal `sql` is already `bynk.types.sql_not_literal`, from
/// [`check_statement_fields`]; a statement built elsewhere stays unchecked.
fn check_pg_transaction(list: Option<&Expr>, ctx: &mut Ctx) {
    let Some(Expr {
        kind: ExprKind::ListLit(items, ..),
        ..
    }) = list
    else {
        return;
    };
    for item in items {
        let ExprKind::RecordConstruction {
            type_name, fields, ..
        } = &item.kind
        else {
            continue;
        };
        if type_name.name != PG_STATEMENT {
            continue;
        }
        let field = |name: &str| {
            fields
                .iter()
                .find(|f| f.name.name == name)
                .and_then(|f| f.value.as_ref())
        };
        let Some(sql) = field("sql") else { continue };
        let Some(text) = sql_literal_text(sql, ctx) else {
            continue;
        };
        check_pg_text(&text, sql.span, field("params"), ctx);
    }
}

/// Hyperdrive H5 (#3322): [`check_pg_text`] for a `MySql` statement.
fn check_mysql_text(text: &str, span: Span, params: Option<&Expr>, ctx: &mut Ctx) {
    let passed = literal_list_len(params, ctx);
    check_mysql_text_counted(text, span, passed, ctx);
}

/// [`check_mysql_text`] for a statement whose parameter count is already known.
pub(crate) fn check_mysql_text_counted(
    text: &str,
    span: Span,
    passed: Option<usize>,
    ctx: &mut Ctx,
) {
    if !ctx.input.stability.policy.pg_sql {
        return;
    }
    for problem in crate::mysql_sql::check_statement(text, passed) {
        ctx.errors.push(mysql_problem(problem, span));
    }
}

/// [`check_pg_transaction`] for `MySql.transaction([MySqlStatement { … }, …])`.
fn check_mysql_transaction(list: Option<&Expr>, ctx: &mut Ctx) {
    let Some(Expr {
        kind: ExprKind::ListLit(items, ..),
        ..
    }) = list
    else {
        return;
    };
    for item in items {
        let ExprKind::RecordConstruction {
            type_name, fields, ..
        } = &item.kind
        else {
            continue;
        };
        if type_name.name != MYSQL_STATEMENT {
            continue;
        }
        let field = |name: &str| {
            fields
                .iter()
                .find(|f| f.name.name == name)
                .and_then(|f| f.value.as_ref())
        };
        let Some(sql) = field("sql") else { continue };
        let Some(text) = sql_literal_text(sql, ctx) else {
            continue;
        };
        check_mysql_text(&text, sql.span, field("params"), ctx);
    }
}

/// The diagnostic for a problem with a `MySql` statement at its `span`.
fn mysql_problem(problem: crate::pg_sql::PgSqlProblem, span: Span) -> CompileError {
    use crate::pg_sql::PgSqlProblem;
    match problem {
        PgSqlProblem::Invalid(message) => CompileError::new(
            "bynk.mysql.sql_invalid",
            span,
            format!("this may not be a MySQL statement: {message}"),
        )
        .with_note(
            "a warning, not an error: the parser is a pure-Rust one, not MySQL's own, and can refuse valid SQL. It runs because the project has a `schema.sql`; delete that file to turn the check off",
        ),
        PgSqlProblem::ParamCount { expected, passed } => CompileError::new(
            "bynk.mysql.sql_param_count",
            span,
            format!(
                "the statement uses {expected} parameter{}, but {passed} {} passed",
                if expected == 1 { "" } else { "s" },
                if passed == 1 { "is" } else { "are" },
            ),
        )
        .with_note(
            "each `?` placeholder takes the next element of `params`, so the list needs as many elements as the statement has `?` outside string literals, quoted identifiers and comments",
        ),
    }
}

/// The diagnostic for a [`PgSqlProblem`](crate::pg_sql::PgSqlProblem) at the
/// statement's `span`.
fn pg_problem(problem: crate::pg_sql::PgSqlProblem, span: Span) -> CompileError {
    use crate::pg_sql::PgSqlProblem;
    match problem {
        PgSqlProblem::Invalid(message) => CompileError::new(
            "bynk.postgres.sql_invalid",
            span,
            format!("this may not be a Postgres statement: {message}"),
        )
        .with_note(
            "a warning, not an error: the parser is a pure-Rust one, not Postgres' own, and can refuse valid SQL. It runs because the project has a `schema.sql`; delete that file to turn the check off",
        ),
        PgSqlProblem::ParamCount { expected, passed } => CompileError::new(
            "bynk.postgres.sql_param_count",
            span,
            format!(
                "the statement uses {expected} parameter{}, but {passed} {} passed",
                if expected == 1 { "" } else { "s" },
                if passed == 1 { "is" } else { "are" },
            ),
        )
        .with_note(
            "a `$n` placeholder takes the n-th element of `params`, so the list needs as many elements as the highest `$n`",
        ),
    }
}

/// A `SqlStatement { … }` construction, or a spread over one that overrides
/// `sql`: the field's value must be a literal. A shorthand `sql` field reads a
/// binding, so it is not one. A spread that keeps `sql` copies a statement
/// that was itself built from a literal.
pub(crate) fn check_statement_fields(ty: TyId, fields: &[FieldInit], ctx: &mut Ctx) {
    let statement = match &*ctx.tys.get(ty) {
        Ty::Named {
            name,
            kind: NamedKind::Record,
            ..
        } if is_sql_statement_type(name, &ctx.input.types) => name.clone(),
        _ => return,
    };
    for f in fields.iter().filter(|f| f.name.name == "sql") {
        let literal = f
            .value
            .as_ref()
            .is_some_and(|v| sql_literal_text(v, ctx).is_some());
        if literal && let Some(v) = f.value.as_ref() {
            let backend = if statement == PG_STATEMENT {
                Backend::Postgres
            } else if statement == MYSQL_STATEMENT {
                Backend::MySql
            } else {
                Backend::D1
            };
            super::sql_tag_hint::statement_field(backend, v, ctx);
        }
        if let Some(v) = f.value.as_ref()
            && ctx
                .expr_types
                .get(&v.id)
                .is_some_and(|te| super::sql_literal::is_sql(te.ty, ctx))
        {
            // A `Sql` is not a statement's text, and the field's own type check has already said so
            // in its own words; one error, which says where a `Sql` goes.
            ctx.errors.retain(|e| {
                !(e.category == "bynk.types.field_value_mismatch" && e.span == v.span)
            });
            let op = batch_operation(&statement);
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.sql_not_literal",
                    v.span,
                    format!("a `Sql` cannot be a `{statement}`'s `sql`"),
                )
                .with_note(format!(
                    "a `Sql` already carries its parameters, so it is a whole statement: pass the \
                     `Sql` values to `{op}` directly, as a `List[Sql]`, instead of wrapping them in \
                     `{statement}` records"
                )),
            );
            continue;
        }
        if !literal {
            let span = f.value.as_ref().map_or(f.name.span, |v| v.span);
            let what = format!("a `{statement}`'s `sql`");
            ctx.errors.push(if statement == PG_STATEMENT {
                sql_not_literal_with(span, &what, "`$1`, `$2`")
            } else if statement == MYSQL_STATEMENT {
                sql_not_literal_with(span, &what, "`?`")
            } else {
                sql_not_literal(span, &what)
            });
        }
    }
}

/// The operation that runs a list of statements: `D1.batch`, or `transaction` on the other two.
pub(crate) fn batch_operation(statement: &str) -> &'static str {
    if statement == PG_STATEMENT || statement == MYSQL_STATEMENT {
        "transaction"
    } else {
        "batch"
    }
}

/// The diagnostic for a `SqlStatement` or `PgStatement` (`statement`) in a
/// storable or boundary position.
pub(crate) fn statement_at_boundary(span: Span, what: &str, statement: &str) -> CompileError {
    CompileError::new(
        "bynk.types.sql_statement_at_boundary",
        span,
        format!(
            "a `{statement}` cannot appear in {what} — a statement received or restored from outside would carry SQL that was never a literal"
        ),
    )
    .with_note("send or store the values, and build the statement where it runs")
}

/// The statement type (`SqlStatement` or `PgStatement`) a `Json` codec target
/// is, or holds. A user type cannot hold one (its declaration is refused), so
/// only the built-in containers need looking through.
pub(crate) fn carried_statement(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<String> {
    match &*tys.get(t) {
        Ty::Named { name, args, .. } => {
            if is_sql_statement_type(name, types) {
                Some(name.clone())
            } else {
                args.iter().find_map(|a| carried_statement(*a, types, tys))
            }
        }
        Ty::Result(a, b) | Ty::Map(a, b) => {
            carried_statement(*a, types, tys).or_else(|| carried_statement(*b, types, tys))
        }
        Ty::Option(a) | Ty::List(a) | Ty::Set(a) => carried_statement(*a, types, tys),
        _ => None,
    }
}

/// The typed reads of a derived `D1` instance, which the compiler lowers over
/// `all`/`first` (#2865); they are not declared operations of the capability.
pub(crate) fn is_typed_read(derived_from: Option<&(String, String)>, method: &str) -> bool {
    matches!(derived_from, Some((unit, base)) if unit == crate::firstparty::CLOUDFLARE_UNIT && matches!(base.as_str(), "D1" | "Postgres" | "MySql"))
        && matches!(method, "select" | "firstAs")
}

/// Hyperdrive H3 (#3320): whether the derived instance is a `Postgres` one, so
/// its typed reads use `PgValue`, `PgReadError` and Postgres' column types.
pub(crate) fn is_postgres(derived_from: Option<&(String, String)>) -> bool {
    matches!(derived_from, Some((unit, base)) if unit == crate::firstparty::CLOUDFLARE_UNIT && base == "Postgres")
}

/// Hyperdrive H5 (#3322): whether the derived instance is a `MySql` one, so its
/// typed reads use `MySqlValue`, `MySqlReadError` and MySQL's column rules, and
/// quote a column with backticks.
pub(crate) fn is_mysql(derived_from: Option<&(String, String)>) -> bool {
    matches!(derived_from, Some((unit, base)) if unit == crate::firstparty::CLOUDFLARE_UNIT && base == "MySql")
}

/// The column list the compiler writes for a row record: each field's name as
/// a quoted identifier (an embedded `"` doubled), in declaration order.
pub fn select_columns(row: &str, types: &HashMap<String, Arc<TypeDecl>>) -> String {
    select_columns_quoted(row, types, '"')
}

/// [`select_columns`] for a dialect's identifier quote: `"` (SQLite, Postgres)
/// or a backtick (MySQL), doubled where it occurs in a name.
pub fn select_columns_quoted(
    row: &str,
    types: &HashMap<String, Arc<TypeDecl>>,
    quote: char,
) -> String {
    match types.get(row).map(|d| &d.body) {
        Some(TypeBody::Record(record)) => record
            .fields
            .iter()
            .map(|f| {
                let doubled = format!("{quote}{quote}");
                format!("{quote}{}{quote}", f.name.name.replace(quote, &doubled))
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// Whether a literal tail fails to start at `FROM` (case-insensitive, after
/// whitespace): the compiler writes `SELECT` and the column list ahead of it.
pub(crate) fn begins_without_from(tail: &str) -> bool {
    let t = tail.trim_start();
    !t.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("from"))
        || t[4..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// Whether a literal tail itself begins with the `SELECT` keyword.
fn begins_with_select(tail: &str) -> bool {
    let t = tail.trim_start();
    t.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("select"))
        && !t[6..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// The backend of a derived `D1`, `Postgres` or `MySql` instance, which a `Sql` is consumed by.
fn sql_backend_of(derived_from: Option<&(String, String)>) -> Option<super::sql_literal::Backend> {
    let (unit, base) = derived_from?;
    super::sql_literal::Backend::of_base(base).filter(|_| is_platform_unit(unit))
}

/// The sql-prefix track (#5492): on a `D1`, `Postgres` or `MySql` instance, one argument that is a `Sql` is the tail of a
/// typed read and its holes are the parameters. `Some(true)` for that form, `Some(false)` when the
/// call is not one argument, and `None` (reported) for one argument that is not a `Sql`.
fn typed_read_sql_tail(
    derived_from: Option<&(String, String)>,
    name: &str,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<bool> {
    let [tail] = args else { return Some(false) };
    if sql_backend_of(derived_from).is_none() {
        return Some(false);
    }
    match type_of(tail, None, ctx) {
        Some(t) if super::sql_literal::is_sql(t, ctx) => Some(true),
        _ => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.capability.op_arity",
                    span,
                    format!("capability operation `{name}` expects 2 argument(s), but 1 given"),
                )
                .with_note(
                    "pass the tail and its `params`, or one `Sql` (`sql\"FROM …\"`), whose holes are \
                     its parameters",
                ),
            );
            None
        }
    }
}

/// `D1.select[T](tail, params)` / `D1.firstAs[T](tail, params)` on a derived
/// instance (#2865): `T` is a row record, the tail a string literal from
/// `FROM` on. Records the lowering (`Callee::D1Select`) and types the call
/// `Effect[Result[List[T], SqlReadError]]` (`firstAs`: `Option[T]`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_typed_read(
    derived_from: Option<&(String, String)>,
    cap: &str,
    method: &Ident,
    type_args: &[TypeRef],
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if let Some((unit, base)) = derived_from {
        super::calls::refuse_experimental(
            &format!("{unit}.{base}.{}", method.name),
            method.span,
            ctx,
        );
    }
    let pg = is_postgres(derived_from);
    let mysql = is_mysql(derived_from);
    let name = format!("{cap}.{}", method.name);
    let bail = |ctx: &mut Ctx| {
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        None
    };
    if type_args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.generics.type_arg_mismatch",
            span,
            format!(
                "`{name}` takes exactly one type argument (the row type), got {}",
                type_args.len()
            ),
        ));
        return bail(ctx);
    }
    let sql_tail = typed_read_sql_tail(derived_from, &name, args, span, ctx)?;
    if args.len() != 2 && !sql_tail {
        ctx.errors.push(CompileError::new(
            "bynk.capability.op_arity",
            span,
            format!(
                "capability operation `{name}` expects 2 argument(s), but {} given",
                crate::arity_text::count_given(args.len())
            ),
        ));
        return bail(ctx);
    }
    let Some(t) = resolve_expr_type_ref(&type_args[0], ctx) else {
        return bail(ctx);
    };
    // The first-party `SqlValue` / `SqlReadError`, which the consumer sees
    // through `bynk.cloudflare`'s transparent exports.
    let named = |n: &str, ctx: &Ctx| {
        ctx.input.types.contains_key(n).then(|| {
            tys.intern(Ty::Named {
                name: n.to_string(),
                kind: NamedKind::Sum,
                args: Vec::new(),
            })
        })
    };
    let (value_name, read_name) = if pg {
        ("PgValue", "PgReadError")
    } else if mysql {
        ("MySqlValue", "MySqlReadError")
    } else {
        ("SqlValue", "SqlReadError")
    };
    let (Some(value_ty), Some(read_err)) = (named(value_name, ctx), named(read_name, ctx)) else {
        ctx.errors.push(CompileError::new(
            "bynk.capability.unknown_operation",
            span,
            format!("`{name}` needs `bynk.cloudflare`'s `{value_name}` and `{read_name}` in scope"),
        ));
        return bail(ctx);
    };
    let mut ok = true;
    let as_list = matches!(&*tys.get(t), Ty::List(_));
    let shape = if as_list {
        Err(format!(
            "`{}` is not a row record; `{}` already returns a `List` of rows",
            t.display(tys),
            method.name
        ))
    } else {
        check_row_shape_for(t, &ctx.input.types, tys).and_then(|()| match &*tys.get(t) {
            Ty::Named { name, .. } if select_columns(name, &ctx.input.types).is_empty() => {
                Err(format!("`{name}` has no fields to select"))
            }
            _ => Ok(()),
        })
    };
    if let Err(why) = shape {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.sql_row_shape",
                type_args[0].span(),
                format!("`{name}` reads SQL rows, but {why}"),
            )
            .with_note(
                "the row is a record whose fields are `Int`, `Float`, `String`, `Bool`, \
                 `Bytes`, `Decimal`, `Instant`, `Duration` or a payload-less enum (or a \
                 refined or opaque type over a scalar one, or an `Option` of either), the \
                 same for `D1`, `Postgres` and `MySql`",
            ),
        );
        ok = false;
    }
    let mut sql = None;
    // A `Sql` tail fixed at compile time: a literal, a constant or a call of a function whose body
    // is one literal. Its text is the tail, with `?1…` for its holes, which the generated column
    // list leaves free: the `SELECT` clause binds nothing, so the holes are `?1` on.
    let backend = sql_backend_of(derived_from).unwrap_or(super::sql_literal::Backend::D1);
    let sql_statement = sql_tail
        .then(|| {
            super::sql_literal::in_view(&args[0], ctx);
            super::sql_literal::site_text(&args[0], ctx)
        })
        .flatten();
    if let Some(s) = &sql_statement {
        super::sql_literal::consume_checks(backend, s, args[0].span, ctx);
    }
    let tail_text = if sql_tail {
        sql_statement.as_ref().map(|s| s.text(backend))
    } else {
        sql_literal_text(&args[0], ctx)
    };
    match tail_text.as_ref() {
        Some(tail) => {
            // A constant tail is read at compile time (the composed SQL is
            // recorded below); still type the name so hover and references
            // see it.
            if !sql_tail && matches!(args[0].kind, ExprKind::Ident(_)) {
                let _ = type_of(&args[0], None, ctx);
            }
            if begins_with_select(tail) {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.select_tail_has_select",
                        args[0].span,
                        format!("the SQL of `{name}` must start at `FROM`, not `SELECT`"),
                    )
                    .with_note(
                        "the compiler writes `SELECT` and the column list from the row type; \
                         use `all` and `Json.decodeSql` to spell the columns yourself",
                    ),
                );
                ok = false;
            } else if begins_without_from(tail) {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.select_tail_has_select",
                        args[0].span,
                        format!("the SQL of `{name}` must start at `FROM`"),
                    )
                    .with_note(
                        "the compiler writes `SELECT` and the column list from the row type, \
                         so the literal continues from `FROM`; use `all` and `Json.decodeSql` \
                         for a `WITH` or parenthesised query",
                    ),
                );
                ok = false;
            } else if ok && let Ty::Named { name: row, .. } = &*tys.get(t) {
                let cols =
                    select_columns_quoted(row, &ctx.input.types, if mysql { '`' } else { '"' });
                sql = Some(format!("SELECT {cols} {}", tail.trim_start()));
            }
        }
        None if sql_tail => {
            // A `Sql` the checker cannot see into (a parameter, a field, a call of a longer
            // function) may begin anywhere, so the tail rule cannot be applied to it.
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.sql_not_literal",
                    args[0].span,
                    format!(
                        "the tail of `{cap}.{}` must be a `sql` literal the checker can read",
                        method.name
                    ),
                )
                .with_note(
                    "write the `sql\"FROM …\"` literal here, or in a constant or a function whose \
                     body is that one literal, so that it can be checked to start at `FROM`",
                ),
            );
            ok = false;
        }
        None => {
            ctx.errors.push(sql_not_literal_with(
                args[0].span,
                &format!("the SQL of `{cap}.{}`", method.name),
                if pg {
                    "`$1`, `$2`"
                } else if mysql {
                    "`?`"
                } else {
                    "`?1`, `?2`"
                },
            ));
            // The tail is not an ordinary argument here; still type it for hover.
            let _ = type_of(&args[0], None, ctx);
            ok = false;
        }
    }
    let params_ty = tys.intern(Ty::List(value_ty));
    if !sql_tail
        && let Some(actual) = type_of(&args[1], Some(params_ty), ctx)
        && !compatible(actual, params_ty, tys)
    {
        ctx.errors.push(CompileError::new(
            "bynk.types.argument_mismatch",
            args[1].span,
            format!(
                "argument 2 to capability `{name}` has type `{}`, but parameter expects `{}`",
                actual.display(tys),
                params_ty.display(tys)
            ),
        ));
    }
    let first = method.name == "firstAs";
    // #3108: where the literal begins in the composed text, for sub-literal spans.
    let select_literal = match (&sql, &tail_text) {
        // A `sql"…"` tail's source has a longer opening than the lowered text's, so its spans
        // are not narrowed to the literal.
        _ if sql_tail => None,
        (Some(composed), Some(tail)) => {
            let trimmed = tail.len() - tail.trim_start().len();
            let prefix = composed.len() - (tail.len() - trimmed);
            Some((tail.clone(), prefix as isize - trimmed as isize))
        }
        _ => None,
    };
    let sql = sql.filter(|_| ok)?;
    let mut sql_site = None;
    // A `Postgres` read is not recorded as a site: the schema a site is
    // prepared against is a D1 migration's SQLite, which says nothing of
    // Postgres (as for `all`, `first` and `run`).
    if !pg
        && !mysql
        && let Ty::Named { name: row, .. } = &*tys.get(t)
        && let Some(TypeBody::Record(record)) = ctx.input.types.get(row).map(|d| &d.body)
    {
        let site = D1SqlSite {
            cap: cap.to_string(),
            op: method.name.clone(),
            text: sql.clone(),
            span: sql_statement.as_ref().map_or(args[0].span, |s| s.span),
            row: Some((
                row.clone(),
                record.fields.iter().map(|f| f.name.name.clone()).collect(),
            )),
            decimals: row_base_fields(row, &ctx.input.types, BaseType::Decimal),
            conventions: Box::new(row_conventions(row, &ctx.input.types)),
            passed: match &sql_statement {
                Some(s) => Some(s.holes()),
                None => literal_list_len(args.get(1), ctx),
            },
            literal: select_literal,
            batch: None,
            peek: None,
            seed: false,
        };
        if sql_tail {
            // The tail's own entry is its `Sql` literal's, so the site rides on the read.
            sql_site = Some(Box::new(site));
        } else {
            ctx.callees.insert(args[0].id, Callee::D1Sql(site));
        }
    }
    ctx.callees.insert(
        expr_id,
        Callee::D1Select {
            cap: cap.to_string(),
            row: t,
            sql,
            first,
            pg,
            mysql,
            sql_tail,
            sql_site,
        },
    );
    let rows = if first {
        tys.intern(Ty::Option(t))
    } else {
        tys.intern(Ty::List(t))
    };
    Some(tys.intern(Ty::Effect(tys.intern(Ty::Result(rows, read_err)))))
}

/// `Json.decodeSql[T]`: `T` must be a row record, or a `List` of one. `Err`
/// carries the reason, for `bynk.types.sql_row_shape`.
pub(crate) fn check_row_shape(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Result<(), String> {
    check_row_shape_for(t, types, tys)
}

/// The row-shape rule, one for every SQL capability (#4046): `D1`, `Postgres`,
/// `MySql` and `Json.decodeSql` read the same column types.
pub(crate) fn check_row_shape_for(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Result<(), String> {
    let row = match &*tys.get(t) {
        Ty::List(r) => *r,
        _ => t,
    };
    let (name, args) = match &*tys.get(row) {
        Ty::Named {
            name,
            kind: NamedKind::Record,
            args,
        } => (name.clone(), args.clone()),
        _ => {
            return Err(format!(
                "`{}` is not a row record or a `List` of one",
                row.display(tys)
            ));
        }
    };
    if !args.is_empty() {
        return Err(format!("`{name}` is generic; a row record is not"));
    }
    let Some(TypeBody::Record(record)) = types.get(&name).map(|d| &d.body) else {
        return Err(format!("`{name}` is not a row record"));
    };
    for f in &record.fields {
        if !is_column(&f.type_ref, types) {
            return Err(format!(
                "field `{}` of `{name}` is not a column type",
                f.name.name
            ));
        }
    }
    Ok(())
}

/// A type a SQL column decodes to: a scalar (`Bytes` from base64), a payload-less
/// enum (its variant's name as text), a refined or opaque type over a scalar, or
/// an `Option` of any of them.
fn is_column(r: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    match r {
        TypeRef::Option(inner, _) => {
            !matches!(**inner, TypeRef::Option(..)) && is_column(inner, types)
        }
        TypeRef::Base(b, _) => is_column_base(*b),
        TypeRef::Named(id) => types.get(&id.name).is_some_and(|d| match &d.body {
            TypeBody::Refined { base, .. } | TypeBody::Opaque { base, .. } => is_column_base(*base),
            TypeBody::RefinedCollection { .. } => false,
            TypeBody::Sum(sum) => sum.variants.iter().all(|v| v.payload.is_empty()),
            TypeBody::Record(_) => false,
        }),
        _ => false,
    }
}

/// The base types a row column decodes to, listed so a new base type is not
/// admitted by accident (#4200). `Decimal` is canonical `TEXT`, `Instant` and
/// `Duration` are `INTEGER` milliseconds (#4046); `check_decimal_affinity` and
/// `check_column_affinity` warn on a SQLite column declared otherwise.
fn is_column_base(b: BaseType) -> bool {
    match b {
        BaseType::Int
        | BaseType::String
        | BaseType::Bool
        | BaseType::Float
        | BaseType::Bytes
        | BaseType::Decimal
        | BaseType::Instant
        | BaseType::Duration => true,
    }
}

/// #4046: the row fields whose storage convention a SQLite column's declared type can
/// contradict. `Decimal` has its own check (`bynk.d1.decimal_numeric_affinity`).
#[derive(Debug, Clone, Default)]
pub struct Conventions {
    /// `Instant` and `Duration` fields: `INTEGER` milliseconds.
    pub integers: Vec<String>,
    /// Payload-less enum fields: `TEXT`, the variant's name.
    pub texts: Vec<String>,
}

/// The [`Conventions`] of `row`'s fields.
pub(crate) fn row_conventions(row: &str, types: &HashMap<String, Arc<TypeDecl>>) -> Conventions {
    let mut integers = row_base_fields(row, types, BaseType::Instant);
    integers.extend(row_base_fields(row, types, BaseType::Duration));
    Conventions {
        integers,
        texts: row_enum_fields(row, types),
    }
}

/// The names of `row`'s fields that are a payload-less enum (directly, or through an `Option`).
fn row_enum_fields(row: &str, types: &HashMap<String, Arc<TypeDecl>>) -> Vec<String> {
    fn is_enum(r: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
        match r {
            TypeRef::Option(inner, _) => is_enum(inner, types),
            TypeRef::Named(id) => types
                .get(&id.name)
                .is_some_and(|d| matches!(d.body, TypeBody::Sum(_))),
            _ => false,
        }
    }
    match types.get(row).map(|d| &d.body) {
        Some(TypeBody::Record(record)) => record
            .fields
            .iter()
            .filter(|f| is_enum(&f.type_ref, types))
            .map(|f| f.name.name.clone())
            .collect(),
        _ => Vec::new(),
    }
}

/// The names of `T`'s row fields that decode as `Bool` (directly, through an
/// `Option`, or under a refined or opaque type), for `Json.decodeSql`'s pass
/// over SQLite's `0`/`1`. `T` has passed `check_row_shape`.
pub fn row_bool_fields(row: &str, types: &HashMap<String, Arc<TypeDecl>>) -> Vec<String> {
    row_base_fields(row, types, BaseType::Bool)
}

/// The names of `T`'s row fields whose type is `base` (directly, through an
/// `Option`, or under a refined or opaque type): the columns a dialect's pass
/// over the parsed rows converts before the codec runs (`Bool` for SQLite's
/// `0`/`1`; `Int` and `Instant` for Postgres' text forms, #3320).
pub fn row_base_fields(
    row: &str,
    types: &HashMap<String, Arc<TypeDecl>>,
    base: BaseType,
) -> Vec<String> {
    fn is_base(r: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>, want: BaseType) -> bool {
        match r {
            TypeRef::Option(inner, _) => is_base(inner, types, want),
            TypeRef::Base(b, _) => *b == want,
            TypeRef::Named(id) => types.get(&id.name).is_some_and(|d| match &d.body {
                TypeBody::Refined { base, .. } | TypeBody::Opaque { base, .. } => *base == want,
                _ => false,
            }),
            _ => false,
        }
    }
    match types.get(row).map(|d| &d.body) {
        Some(TypeBody::Record(record)) => record
            .fields
            .iter()
            .filter(|f| is_base(&f.type_ref, types, base))
            .map(|f| f.name.name.clone())
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tail_tests {
    use super::*;

    #[test]
    fn select_prefix_is_boundary_safe() {
        assert!(begins_with_select("select * from t"));
        assert!(begins_with_select("  SELECT x"));
        assert!(!begins_with_select("selected_x from t"));
        assert!(!begins_with_select("éé"));
        assert!(!begins_with_select("sélect"));
    }

    #[test]
    fn tail_must_start_at_from() {
        assert!(!begins_without_from("FROM t"));
        assert!(!begins_without_from("  from t"));
        assert!(begins_without_from("WITH x AS (SELECT 1) SELECT * FROM x"));
        assert!(begins_without_from("(SELECT 1)"));
        assert!(begins_without_from("fromage"));
        assert!(begins_without_from("éé"));
    }
}

#[cfg(test)]
mod column_base_tests {
    use super::*;

    /// #4200: the admitted row bases are listed, so a new base type is a compile
    /// error here until someone decides about it.
    #[test]
    fn the_admitted_row_bases_are_the_listed_ones() {
        for b in [
            BaseType::Int,
            BaseType::String,
            BaseType::Bool,
            BaseType::Float,
            BaseType::Bytes,
            BaseType::Decimal,
            BaseType::Instant,
            BaseType::Duration,
        ] {
            assert!(is_column_base(b), "{b:?}");
        }
    }
}
