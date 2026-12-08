//! #3147: `D1.peek(<participant>.<Cap>)`, the case-only handle on a
//! participant's test D1 database.
//!
//! A `system` (or `integration`) case drives the whole deployable app through
//! its real boundaries, so it cannot name a capability. `D1.peek` is the one
//! built-in that reaches behind them, and only to **read**: the handle offers
//! `all`, `first`, `select[T]` and `firstAs[T]`, with the capability's own
//! signatures, and the SQL of each is checked against the migrations' schema
//! like any other D1 call. A write is refused: by operation here, and by the
//! prepared statement's `readonly` flag in [`crate::d1_sql`] (and at run time).
//!
//! The handle is a case-local value, bound by `let` (`let db =
//! D1.peek(shop.orders.Orders)`, `bynk.test.peek_not_bound` otherwise), whose
//! only use is as the receiver of those four operations.
//!
//! #3563: `D1.seed(<participant>.<Cap>)` is the same shape for the other
//! direction: a handle on the same database whose only operations are `run` and
//! `batch`, and whose literal SQL may write data but not change the schema. The
//! two are one `Kind` of handle, with their own type, codes and operations.

use super::*;
use std::collections::BTreeMap;

/// The type of a peek handle: `D1Peek[shop.orders.Orders]`, one per peeked
/// capability. It has no declaration and cannot be written in source. The
/// handle is tracked by this type, so a binding that shadows it, in a lambda,
/// a pattern or an inner block, is the new binding's, and one that leaves scope
/// leaves the outer one as it was.
const PEEK_TYPE: &str = "D1Peek";

/// #3563: the type of a seed handle, `D1Seed[shop.orders.Orders]`; as [`PEEK_TYPE`].
const SEED_TYPE: &str = "D1Seed";

/// Which handle a `D1.<kind>(…)` call builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// `D1.peek`: reads.
    Peek,
    /// `D1.seed` (#3563): writes data.
    Seed,
}

impl Kind {
    /// The built-in's name after `D1.`.
    fn method(self) -> &'static str {
        match self {
            Kind::Peek => "peek",
            Kind::Seed => "seed",
        }
    }

    fn type_prefix(self) -> &'static str {
        match self {
            Kind::Peek => PEEK_TYPE,
            Kind::Seed => SEED_TYPE,
        }
    }

    /// The operations the handle offers, as the capability declares them.
    fn ops(self) -> &'static [&'static str] {
        match self {
            Kind::Peek => READ_OPS,
            Kind::Seed => WRITE_OPS,
        }
    }

    /// The operations of the other direction, named so the refusal can say why.
    fn other_ops(self) -> &'static [&'static str] {
        match self {
            Kind::Peek => WRITE_OPS,
            Kind::Seed => READ_OPS,
        }
    }

    /// What the handle offers, for a note.
    fn offers(self) -> &'static str {
        match self {
            Kind::Peek => "the handle offers `all`, `first`, `select[T]` and `firstAs[T]`",
            Kind::Seed => "the handle offers `run` and `batch`",
        }
    }

    fn outside_case(self) -> &'static str {
        match self {
            Kind::Peek => "bynk.test.peek_outside_case",
            Kind::Seed => "bynk.test.seed_outside_case",
        }
    }

    fn not_bound(self) -> &'static str {
        match self {
            Kind::Peek => "bynk.test.peek_not_bound",
            Kind::Seed => "bynk.test.seed_not_bound",
        }
    }

    fn unknown_capability(self) -> &'static str {
        match self {
            Kind::Peek => "bynk.test.peek_unknown_capability",
            Kind::Seed => "bynk.test.seed_unknown_capability",
        }
    }

    fn not_a_database(self) -> &'static str {
        match self {
            Kind::Peek => "bynk.test.peek_not_a_database",
            Kind::Seed => "bynk.test.seed_not_a_database",
        }
    }

    /// The refusal of a seed statement that is not a single row write.
    fn not_a_row_write() -> &'static str {
        "bynk.test.seed_not_a_row_write"
    }

    /// The operation of the other direction is asked for.
    fn wrong_direction(self) -> &'static str {
        match self {
            Kind::Peek => "bynk.test.peek_write",
            Kind::Seed => "bynk.test.seed_read",
        }
    }
}

fn handle_type_name(kind: Kind, participant: &str, cap: &str) -> String {
    format!("{}[{participant}.{cap}]", kind.type_prefix())
}

/// The kind, participant and capability a handle type names.
fn parse_handle_type(name: &str) -> Option<(Kind, String, String)> {
    let (kind, rest) = if let Some(rest) = name.strip_prefix(PEEK_TYPE) {
        (Kind::Peek, rest)
    } else {
        (Kind::Seed, name.strip_prefix(SEED_TYPE)?)
    };
    let path = rest.strip_prefix('[')?.strip_suffix(']')?;
    let (participant, cap) = path.rsplit_once('.')?;
    Some((kind, participant.to_string(), cap.to_string()))
}

/// The operations a handle offers: the reads, as the capability declares them.
const READ_OPS: &[&str] = &["all", "first", "select", "firstAs"];

/// The operations that would write, named so the refusal can say why. Any
/// other name is simply not an operation of the handle.
const WRITE_OPS: &[&str] = &["run", "batch"];

/// The capabilities a case can peek: each participant's own, by participant
/// name. Present only while checking a case of a suite the harness stands up: a
/// `system` suite (#3563: an `integration` or `unit` case is checked in its own unit's
/// scope, where there is none).
#[derive(Debug, Clone, Default)]
pub struct PeekEnv {
    pub participants: BTreeMap<String, BTreeMap<String, PeekCap>>,
    /// #5157: each participant's agents, by participant name, for `seed <participant>.<Agent>(key)`.
    pub agents: BTreeMap<String, BTreeMap<String, Arc<AgentDecl>>>,
    /// #5157: each participant's types, which an agent's key type is resolved in.
    pub types: BTreeMap<String, HashMap<String, Arc<TypeDecl>>>,
    /// #5157: each participant's agents' recorded schema history, for a typed seed.
    pub locks: BTreeMap<String, Arc<HashMap<String, bynk_project::schema_registry::AgentEntry>>>,
}

/// One capability of a participant: its signatures, and for a `D1` instance
/// the Worker binding its database is on.
#[derive(Debug, Clone)]
pub struct PeekCap {
    pub info: CapabilityInfo,
    pub binding: Option<String>,
}

/// The name the emitted case holds a peeked capability under, as
/// `deps.<local>`. It is made from the participant and capability alone, so
/// two peeks of one database share it (and the one provider it holds), and no
/// binding's name can collide with it.
fn local_name(kind: Kind, participant: &str, cap: &str) -> String {
    format!(
        "{}{}_{}",
        local_prefix(kind),
        participant.replace('.', "_"),
        cap
    )
}

fn local_prefix(kind: Kind) -> &'static str {
    match kind {
        Kind::Peek => LOCAL_PREFIX,
        Kind::Seed => SEED_LOCAL_PREFIX,
    }
}

/// Whether `cap` is the name of a peeked capability on `deps` (see
/// `local_name`), as a call on a handle records it.
pub const LOCAL_PREFIX: &str = "__peek_";

/// #3563: as [`LOCAL_PREFIX`], for a seeded capability.
pub const SEED_LOCAL_PREFIX: &str = "__seed_";

/// Whether `cap` names a handle's capability on `deps`, peeked or seeded.
pub fn is_handle_local(cap: &str) -> bool {
    cap.starts_with(LOCAL_PREFIX) || cap.starts_with(SEED_LOCAL_PREFIX)
}

/// The dotted path an expression spells (`shop.orders.Orders`), as segments.
fn path_of(e: &Expr) -> Option<Vec<String>> {
    match &e.kind {
        ExprKind::Ident(id) => Some(vec![id.name.clone()]),
        ExprKind::FieldAccess { receiver, field } => {
            let mut head = path_of(receiver)?;
            head.push(field.name.clone());
            Some(head)
        }
        _ => None,
    }
}

/// Whether `sql` begins with a statement that writes, by its leading keyword.
/// It needs no schema, so it holds under `[check] d1_sql = false`; a write it
/// cannot see from the keyword (`WITH … DELETE`) is found from the prepared
/// statement's `readonly` flag when the schema is there, and at run time.
pub(crate) fn begins_with_write(sql: &str) -> bool {
    let mut rest = sql;
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, tail)| tail);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, tail)| tail);
        } else {
            break;
        }
    }
    let word: String = rest
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_uppercase();
    matches!(
        word.as_str(),
        "INSERT"
            | "UPDATE"
            | "DELETE"
            | "REPLACE"
            | "CREATE"
            | "DROP"
            | "ALTER"
            | "VACUUM"
            | "REINDEX"
            | "ANALYZE"
            | "ATTACH"
            | "DETACH"
    )
}

/// Skip whitespace and SQL comments (`-- …` to the end of the line, `/* … */`) from `at`.
fn skip_trivia(b: &[u8], mut at: usize) -> usize {
    loop {
        match b.get(at) {
            Some(c) if c.is_ascii_whitespace() => at += 1,
            Some(b'-') if b.get(at + 1) == Some(&b'-') => {
                at = b[at..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .map_or(b.len(), |n| at + n + 1);
            }
            Some(b'/') if b.get(at + 1) == Some(&b'*') => {
                at = b[at + 2..]
                    .windows(2)
                    .position(|w| w == b"*/")
                    .map_or(b.len(), |n| at + 2 + n + 2);
            }
            _ => return at,
        }
    }
}

/// #3563: whether `sql` is exactly one `INSERT`, `UPDATE`, `DELETE` or `REPLACE` statement, the
/// only things a seed may run. An allowlist on the leading keyword (after whitespace and
/// comments), so a schema change, a `SELECT`, a transaction statement (`BEGIN`, `SAVEPOINT`), a
/// `PRAGMA` and a `WITH … INSERT` are all refused; and a statement that continues after its
/// terminating `;` (outside a string, a quoted name or a comment) is refused too, so a second
/// statement cannot ride behind a data one. A leading `;` is no keyword, so SQLite's "empty
/// statement then a `DROP`" is refused with the rest. It needs no schema, so it holds under
/// `[check] d1_sql = false`, as [`begins_with_write`] does.
pub(crate) fn is_single_row_write(sql: &str) -> bool {
    let b = sql.as_bytes();
    let mut at = skip_trivia(b, 0);
    let start = at;
    while b.get(at).is_some_and(u8::is_ascii_alphabetic) {
        at += 1;
    }
    let word = sql[start..at].to_ascii_uppercase();
    if !matches!(word.as_str(), "INSERT" | "UPDATE" | "DELETE" | "REPLACE") {
        return false;
    }
    while let Some(&c) = b.get(at) {
        match c {
            // A string, a quoted name: to its closing quote, a doubled quote being its own.
            b'\'' | b'"' | b'`' => {
                at += 1;
                while let Some(&d) = b.get(at) {
                    at += 1;
                    if d == c {
                        if b.get(at) == Some(&c) {
                            at += 1;
                        } else {
                            break;
                        }
                    }
                }
            }
            b'[' => {
                at = b[at..]
                    .iter()
                    .position(|&d| d == b']')
                    .map_or(b.len(), |n| at + n + 1)
            }
            b'-' | b'/' if skip_trivia(b, at) != at => at = skip_trivia(b, at),
            // The statement ends here: only whitespace and comments may follow.
            b';' => return skip_trivia(b, at + 1) == b.len(),
            _ => at += 1,
        }
    }
    true
}

fn is_d1(info: &CapabilityInfo) -> bool {
    matches!(&info.derived_from, Some((unit, base))
        if unit == crate::firstparty::CLOUDFLARE_UNIT && base == "D1")
}

/// `D1.peek(…)` and `<handle>.<op>(…)`: `Some(result)` when the call is one of
/// them, `None` to let the ordinary call checks have it.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_peek_call(
    receiver: &Expr,
    method: &Ident,
    type_args: &[TypeRef],
    args: &[Expr],
    span: Span,
    expected: Option<TyId>,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    let ExprKind::Ident(root) = &receiver.kind else {
        return None;
    };
    if let Some(ty) = ctx.lookup(&root.name) {
        let handle = match &*ctx.tys.get(ty) {
            Ty::Named { name, .. } => parse_handle_type(name),
            _ => None,
        }?;
        return Some(check_handle_op(
            &handle, root, method, type_args, args, span, expected, expr_id, ctx,
        ));
    }
    if root.name == "D1" && !ctx.input.types.contains_key("D1") {
        let kind = match method.name.as_str() {
            "peek" => Kind::Peek,
            "seed" => Kind::Seed,
            _ => return None,
        };
        return Some(check_create(kind, args, span, expr_id, ctx));
    }
    None
}

fn refuse(code: &'static str, span: Span, message: String, note: &str, ctx: &mut Ctx) {
    ctx.errors
        .push(CompileError::new(code, span, message).with_note(note.to_string()));
}

fn check_create(
    kind: Kind,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let name = kind.method();
    let tys = ctx.tys;
    let Some(env) = ctx.caps.peek_env.clone() else {
        let note = match kind {
            Kind::Peek => {
                "it reads a participant's test database, which only a `system` suite stands up; a `unit` or `integration` case reads the capability it stubs or names, and the deployed app has no such handle"
            }
            Kind::Seed => {
                "it seeds a participant's test database, which only a `system` suite stands up; a `unit` or `integration` case seeds through a helper `fn` that names the capability, and the deployed app has no such handle"
            }
        };
        refuse(
            kind.outside_case(),
            span,
            format!("`D1.{name}` is only valid inside a `system` case"),
            note,
            ctx,
        );
        return None;
    };
    // The handle is a value of its own, held by a `let`: the emitted case
    // keeps it under a name made from that binding.
    if ctx.caps.peek_let_value != Some(expr_id) {
        let note = match kind {
            Kind::Peek => {
                "write `let db = D1.peek(<participant>.<Capability>)` and call `db.all(…)`"
            }
            Kind::Seed => {
                "write `let db = D1.seed(<participant>.<Capability>)` and call `db.run(…)`"
            }
        };
        refuse(
            kind.not_bound(),
            span,
            format!(
                "`D1.{name}` is bound with `let`, and is used only through the handle it binds"
            ),
            note,
            ctx,
        );
        return None;
    }
    let [arg] = args else {
        refuse(
            kind.unknown_capability(),
            span,
            format!(
                "`D1.{name}` takes one argument, a participant's D1 capability, but {} given",
                crate::arity_text::count_given(args.len())
            ),
            &format!(
                "write `D1.{name}(<participant>.<Capability>)`, for example `D1.{name}(shop.orders.Orders)`"
            ),
            ctx,
        );
        return None;
    };
    let Some(path) = path_of(arg).filter(|p| p.len() >= 2) else {
        refuse(
            kind.unknown_capability(),
            arg.span,
            format!(
                "`D1.{name}` names a capability by its participant, as `<participant>.<Capability>`"
            ),
            &format!("for example `D1.{name}(shop.orders.Orders)`"),
            ctx,
        );
        return None;
    };
    let (cap, participant) = (
        path[path.len() - 1].clone(),
        path[..path.len() - 1].join("."),
    );
    let Some(caps) = env.participants.get(&participant) else {
        refuse(
            kind.unknown_capability(),
            arg.span,
            format!("`{participant}` is not a participant of this suite"),
            &format!(
                "the participants here are: {}",
                env.participants
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ctx,
        );
        return None;
    };
    let Some(PeekCap { info, binding }) = caps.get(&cap) else {
        refuse(
            kind.unknown_capability(),
            arg.span,
            format!("`{participant}` declares no capability `{cap}`"),
            "name a capability the participant declares, `capability <Name> = D1`",
            ctx,
        );
        return None;
    };
    if !is_d1(info) {
        let (verb, note) = match kind {
            Kind::Peek => (
                "reads",
                "only a capability derived from `D1` has a test database to read",
            ),
            Kind::Seed => (
                "writes",
                "only a capability derived from `D1` has a test database to seed",
            ),
        };
        refuse(
            kind.not_a_database(),
            arg.span,
            format!(
                "`D1.{name}` {verb} a D1 database, but `{participant}.{cap}` is not a D1 binding"
            ),
            note,
            ctx,
        );
        return None;
    }
    // A `D1` capability always has a binding: `not_a_database` refused any
    // other above.
    let binding = binding.clone().expect("a D1 capability has a binding");
    let local = local_name(kind, &participant, &cap);
    ctx.callees.insert(
        expr_id,
        match kind {
            Kind::Peek => Callee::D1Peek {
                participant: participant.clone(),
                binding,
                local,
            },
            Kind::Seed => Callee::D1Seed {
                participant: participant.clone(),
                binding,
                local,
            },
        },
    );
    Some(tys.intern(Ty::Named {
        name: handle_type_name(kind, &participant, &cap),
        kind: NamedKind::Record,
        args: Vec::new(),
    }))
}

/// The value of a plain `let`, which is where a `D1.peek` may stand.
pub(super) fn expect_let(value: &Expr, ctx: &mut Ctx) {
    ctx.caps.peek_let_value = Some(value.id);
}

#[allow(clippy::too_many_arguments)]
fn check_handle_op(
    handle: &(Kind, String, String),
    receiver: &Ident,
    method: &Ident,
    type_args: &[TypeRef],
    args: &[Expr],
    span: Span,
    expected: Option<TyId>,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let (kind, participant, cap) = (handle.0, &handle.1, &handle.2);
    let info = ctx
        .caps
        .peek_env
        .as_ref()
        .and_then(|e| e.participants.get(participant))
        .and_then(|c| c.get(cap))
        .map(|c| c.info.clone());
    let info = info?;
    let name = kind.method();
    if !kind.ops().contains(&method.name.as_str()) {
        if kind.other_ops().contains(&method.name.as_str()) {
            let (message, note) = match kind {
                Kind::Peek => (
                    format!("`{}` writes, and `D1.peek` is read-only", method.name),
                    "the handle offers `all`, `first`, `select[T]` and `firstAs[T]`; a case makes the app write by driving the app, or seeds with `D1.seed`".to_string(),
                ),
                Kind::Seed => (
                    format!("`{}` reads, and a `D1.seed` handle only writes", method.name),
                    "the handle offers `run` and `batch`; read what the app stored with `D1.peek`".to_string(),
                ),
            };
            refuse(kind.wrong_direction(), method.span, message, &note, ctx);
        } else {
            refuse(
                "bynk.capability.unknown_operation",
                method.span,
                format!(
                    "a `D1.{name}` handle has no operation named `{}`",
                    method.name
                ),
                kind.offers(),
                ctx,
            );
        }
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    // The ordinary capability call, over the participant's own signatures, on
    // the name the emitted case holds the capability under (`deps.<local>`).
    let local = local_name(kind, participant, cap);
    let present = ctx.caps.capabilities.insert(local.clone(), info);
    let ident = Ident {
        name: local.clone(),
        span: receiver.span,
    };
    let out = super::calls::check_static_call(
        &ident, method, type_args, args, span, expected, expr_id, ctx,
    );
    match present {
        Some(p) => {
            ctx.caps.capabilities.insert(local.clone(), p);
        }
        None => {
            ctx.caps.capabilities.remove(&local);
        }
    }
    // Each literal statement of the call: the one a `run` takes, or the ones a
    // `batch` list literal holds.
    // #3563: a seed's `batch` is a list literal of inline `SqlStatement` records, so every
    // statement that reaches the writable database is seen here; a statement built elsewhere
    // (`let s = SqlStatement { … }`, `batch(s)`) would reach it unchecked.
    if kind == Kind::Seed
        && method.name == "batch"
        && let Some(list) = args.first()
        && !is_inline_statement_list(list)
    {
        refuse(
            "bynk.test.seed_batch_not_inline",
            list.span,
            "a `D1.seed` batch is a list literal of `SqlStatement` records written inline, so every statement is seen at check time".to_string(),
            "write `db.batch([SqlStatement { sql: \"…\", params: […] }, …])`; a statement held in a `let` or a list built elsewhere is not checked",
            ctx,
        );
    }
    let statements = statement_exprs(method, args);
    for sql in &statements {
        // A statement of the wrong kind is refused whether or not there is a
        // schema to prepare it against.
        let Some(text) = super::d1::sql_literal_text(sql, ctx) else {
            continue;
        };
        match kind {
            Kind::Peek if begins_with_write(&text) => refuse(
                "bynk.test.peek_write",
                sql.span,
                format!(
                    "the SQL of `D1.peek` reads, but this statement of `{}.{}` would write",
                    receiver.name, method.name
                ),
                "a peeked database is read-only: a case makes the app write by driving the app",
                ctx,
            ),
            Kind::Seed if !is_single_row_write(&text) => refuse(
                Kind::not_a_row_write(),
                sql.span,
                format!(
                    "the SQL of `D1.seed` may only insert, update or delete rows, in one statement; this statement of `{}.{}` is not one",
                    receiver.name, method.name
                ),
                "a seed is an `INSERT`, `UPDATE`, `DELETE` or `REPLACE`; change the schema in a migration, and read with `D1.peek`",
                ctx,
            ),
            _ => {}
        }
    }
    // The statement is the participant's: the project phase prepares it
    // against that participant's migrations (and, for a peek, refuses a write).
    for sql in &statements {
        if let Some(callee) = ctx.callees.get_mut(&sql.id) {
            let site = match callee {
                Callee::D1Sql(site) => Some(site),
                Callee::Const(_, Some(site)) => Some(site.as_mut()),
                _ => None,
            };
            if let Some(site) = site {
                site.peek = Some((participant.clone(), cap.clone()));
                site.seed = kind == Kind::Seed;
            }
        }
    }
    out
}

/// Whether `list` is a list literal whose every item is an inline `SqlStatement { … }` record.
fn is_inline_statement_list(list: &Expr) -> bool {
    let ExprKind::ListLit(items, ..) = &list.kind else {
        return false;
    };
    items.iter().all(|item| {
        matches!(&item.kind, ExprKind::RecordConstruction { type_name, .. } if type_name.name == "SqlStatement")
    })
}

/// The SQL expressions a handle call carries: a statement call's first argument
/// (`all`, `run`, …), or each `sql` of the `SqlStatement`s a `batch` list
/// literal writes inline.
fn statement_exprs<'a>(method: &Ident, args: &'a [Expr]) -> Vec<&'a Expr> {
    if method.name != "batch" {
        return args.first().into_iter().collect();
    }
    let Some(Expr {
        kind: ExprKind::ListLit(items, ..),
        ..
    }) = args.first()
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match &item.kind {
            ExprKind::RecordConstruction { fields, .. } => fields
                .iter()
                .find(|f| f.name.name == "sql")
                .and_then(|f| f.value.as_ref()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::is_single_row_write;

    /// #3563: the statements a seed may be, and every way one of them was smuggled past a
    /// denylist: a leading `;`, a second statement, a transaction or read statement.
    #[test]
    fn a_seed_statement_is_one_insert_update_delete_or_replace() {
        for ok in [
            "INSERT INTO t (a) VALUES (1)",
            "insert into t values (1);",
            "  /* c */ UPDATE t SET a = 1 WHERE b = ';'  -- trailing",
            "DELETE FROM t;\n-- done\n",
            "REPLACE INTO t VALUES (1)",
            "INSERT INTO t VALUES ('a;b', \"c;d\", `e;f`, [g;h]); /* x */",
            "INSERT INTO t VALUES ('it''s; fine')",
        ] {
            assert!(is_single_row_write(ok), "{ok}");
        }
        for bad in [
            "; DROP TABLE t",
            "/**/;CREATE TABLE x(a)",
            "INSERT INTO t VALUES (1); DROP TABLE t",
            "INSERT INTO t VALUES (1);;",
            "SELECT 1",
            "BEGIN",
            "SAVEPOINT s",
            "PRAGMA foreign_keys = OFF",
            "WITH o AS (SELECT 1) INSERT INTO t SELECT * FROM o",
            "CREATE TABLE x (a)",
            "DROP TABLE t",
            "INSERTED INTO t",
            "",
            "-- only a comment",
        ] {
            assert!(!is_single_row_write(bad), "{bad}");
        }
    }
}
