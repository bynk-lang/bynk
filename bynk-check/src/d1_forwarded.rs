//! #5775: the SQL of a commons function that takes its database as a capability parameter
//! (`fn forget(id: Int) -> … given Store: D1`), checked for each database a context binds to it.
//!
//! A commons has no database, so [`D1Sql::check_unit`] has no schema for its statements. The schema
//! is known where a context binds the parameter (`forget(id, given Store = Orders)`), and the
//! function can forward its parameter to another commons function. [`ForwardedSql`] records, for
//! each unit, the statements of its parameterised functions and the calls that bind a parameter;
//! then, for a context, it follows each such call and checks the statements it reaches against the
//! database it binds.
//!
//! Units are checked dependency-first, so a context's commons are recorded before it. Functions are
//! keyed by their [`body_id`], as [`crate::agent_reach`] keys them.

use std::collections::{BTreeMap, HashMap, HashSet};

use bynk_syntax::ast::{Block, CommonsItem, ExprId, ExprKind};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::{FileId, Span};

use crate::agent_reach::body_id;
use crate::checker::{Callee, D1DecodeSite, D1SqlSite, TypedCommons};
use crate::d1_migrations::{d1_database_name, is_d1};
use crate::d1_sql::D1Sql;
use crate::exec_plan::visit_block;
use crate::symbols::UnitTable;
use bynk_project::discovery::ParsedFile;

/// A commons function that declares a capability parameter.
#[derive(Debug)]
struct Function {
    name: String,
    file: FileId,
    /// It belongs to a package, so the project cannot edit its statements.
    packaged: bool,
    sites: Vec<D1SqlSite>,
    decodes: Vec<D1DecodeSite>,
    calls: Vec<Call>,
}

/// A call that binds capability parameters.
#[derive(Debug)]
struct Call {
    callee: ExprId,
    at: Span,
    /// Each parameter of the callee, with the caller's capability bound to it.
    bindings: Vec<(String, String)>,
}

/// The text of the file `id` in `parsed`.
fn source_in(parsed: &[ParsedFile], id: FileId) -> Option<&str> {
    parsed
        .iter()
        .find(|pf| {
            pf.abs_path()
                .is_some_and(|p| bynk_project::parse_cache::file_id_for(&p) == id)
        })
        .map(ParsedFile::source)
}

/// The databases a function's parameters stand for, by parameter name.
type Databases = BTreeMap<String, String>;

/// The parameterised functions of every unit checked so far.
#[derive(Debug, Default)]
pub struct ForwardedSql {
    functions: HashMap<ExprId, Function>,
    /// What has been reported, so a statement wrong for two callers is one error.
    reported: HashSet<(Span, &'static str, String)>,
}

impl ForwardedSql {
    /// Record one unit's `files`, and check the calls of a context (whose `table` names its
    /// databases) against `d1_sql`. `parsed` has each file's text, to point an error inside the SQL.
    pub fn extend(
        &mut self,
        unit: &str,
        files: &[&TypedCommons],
        context: Option<&UnitTable>,
        d1_sql: Option<&D1Sql>,
        parsed: &[ParsedFile],
    ) -> Vec<CompileError> {
        let Some(d1_sql) = d1_sql else {
            return Vec::new();
        };
        let callees: HashMap<ExprId, &Callee> = files
            .iter()
            .flat_map(|f| f.callees.iter().map(|(id, c)| (*id, c)))
            .collect();
        let items = || files.iter().flat_map(|f| &f.commons.items);
        for item in items() {
            if let CommonsItem::Fn(f) = item
                && f.given.iter().any(|g| g.is_parameter())
            {
                let function = record(f.name.display(), unit, &f.body, &callees);
                self.functions.insert(body_id(&f.body), function);
            }
        }
        let Some(table) = context else {
            return Vec::new();
        };
        let worker = d1_sql.worker(unit);
        let mut errors = Vec::new();
        for call in items().flat_map(bodies).flat_map(|b| calls(b, &callees)) {
            let databases = call.bound(|cap| {
                let instance = table.derived.get(cap).filter(|d| is_d1(d))?;
                Some(d1_database_name(&worker, &instance.binding))
            });
            let mut walk = Walk {
                functions: &self.functions,
                d1_sql,
                parsed,
                seen: HashSet::new(),
                path: Vec::new(),
                errors: Vec::new(),
            };
            walk.follow(call.callee, call.at, databases);
            errors.extend(walk.errors);
        }
        errors.retain(|e| {
            self.reported
                .insert((e.span, e.category, e.message.clone()))
        });
        errors
    }
}

impl Call {
    /// The databases this call binds, where `database` answers for the caller's own capabilities.
    fn bound(&self, database: impl Fn(&str) -> Option<String>) -> Databases {
        self.bindings
            .iter()
            .filter_map(|(param, cap)| Some((param.clone(), database(cap)?)))
            .collect()
    }
}

/// One context's call, followed through the functions it reaches.
struct Walk<'a> {
    functions: &'a HashMap<ExprId, Function>,
    d1_sql: &'a D1Sql,
    parsed: &'a [ParsedFile],
    seen: HashSet<(ExprId, Databases)>,
    /// The functions from the context's call to the one being checked.
    path: Vec<&'a str>,
    errors: Vec<CompileError>,
}

impl Walk<'_> {
    /// Check the function declared at `callee`, its parameters standing for `databases`, and the
    /// functions it forwards them to. `root` is the context's call.
    fn follow(&mut self, callee: ExprId, root: Span, databases: Databases) {
        let Some(function) = self.functions.get(&callee) else {
            return;
        };
        if databases.is_empty() || !self.seen.insert((callee, databases.clone())) {
            return;
        }
        self.path.push(&function.name);
        let found = self.d1_sql.check_sites(
            function.sites.iter().collect(),
            function.decodes.iter().collect(),
            &|cap| databases.get(cap).cloned(),
            source_in(self.parsed, function.file),
        );
        let path = self.path.join("` → `");
        self.errors
            .extend(found.into_iter().map(|e| at_call(e, function, root, &path)));
        for call in &function.calls {
            let forwarded = call.bound(|cap| databases.get(cap).cloned());
            self.follow(call.callee, root, forwarded);
        }
        self.path.pop();
    }
}

/// The error `e` of a statement in `function`, for the context's call at `root`. It stays at the
/// statement, which is what to correct, unless a package owns it: then it is at the call, which is
/// all the project can change.
fn at_call(mut e: CompileError, function: &Function, root: Span, path: &str) -> CompileError {
    if function.packaged {
        let statement = std::mem::replace(&mut e.span, root);
        e = e
            .with_label(statement, "the statement, in a package")
            .with_note(
                "the function belongs to a package: bind a database whose migrations build the schema it expects",
            );
    } else {
        e = e.with_label(root, "this call binds the database");
    }
    e.with_note(format!("reached through `{path}`"))
}

fn record(name: String, unit: &str, body: &Block, callees: &HashMap<ExprId, &Callee>) -> Function {
    let mut sites = Vec::new();
    let mut decodes = Vec::new();
    visit_block(body, &mut |e| match callees.get(&e.id) {
        Some(Callee::D1Decode(d)) => decodes.push(d.clone()),
        Some(c) => sites.extend(c.d1_sites().into_iter().cloned()),
        None => {}
    });
    Function {
        name,
        file: body.span.file,
        packaged: bynk_project::display_names(unit) != unit,
        sites,
        decodes,
        calls: calls(body, callees),
    }
}

/// The calls in `body` that bind a capability parameter.
fn calls(body: &Block, callees: &HashMap<ExprId, &Callee>) -> Vec<Call> {
    let mut out = Vec::new();
    visit_block(body, &mut |e| {
        if let ExprKind::Call {
            bindings: Some(bindings),
            ..
        } = &e.kind
            && let Some(Callee::Fn(decl, _)) = callees.get(&e.id)
        {
            out.push(Call {
                callee: body_id(&decl.body),
                at: e.span,
                bindings: bindings
                    .iter()
                    .map(|b| (b.param.name.clone(), b.value.key().to_string()))
                    .collect(),
            });
        }
    });
    out
}

/// The bodies of an item that can hold a capability.
fn bodies(item: &CommonsItem) -> Vec<&Block> {
    match item {
        CommonsItem::Fn(f) => vec![&f.body],
        CommonsItem::Service(s) => s.handlers.iter().map(|h| &h.body).collect(),
        CommonsItem::Agent(a) => a.handlers.iter().map(|h| &h.body).collect(),
        CommonsItem::Provider(p) => p.ops.iter().map(|op| &op.body).collect(),
        _ => Vec::new(),
    }
}
