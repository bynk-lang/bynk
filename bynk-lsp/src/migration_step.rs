//! #3794: write the migration step for a non-additive agent state change.
//!
//! On `bynk.agent.non_additive_state_change` the action **Add migration from
//! version N** inserts, for the agent class,
//!
//! - `type <Agent>V<N> = { … }` right after the agent, declaring the fields
//!   version `N` stored (read from `bynk.schema.lock`) that the step has to
//!   read, and
//! - `migrate from N (old: <Agent>V<N>) { … }` in the agent, after its `store`
//!   fields, invariants and transitions and after any migration already there.
//!
//! It mirrors what the reconcile demands of a step (`check_step`), and nothing
//! more: a field the new shape keeps unchanged is carried across by the
//! language, so it is left out. Everything that is a decision is left for the
//! author (DECISION B, never an invented default):
//!
//! - a retyped (or re-kinded) field gets `field := _`, with a comment naming
//!   its old and new storage;
//! - a field new in this version gets `field := _` too, to be filled or
//!   deleted (a new field starts from its zero value without a line);
//! - a removed field is read through `old` (it is in the old type) or
//!   discarded with `drop`, which the action only writes as a comment, since
//!   discarding stored data is the author's call;
//! - a `Set`, `Log` or `Cache` field cannot be read or assigned, so a changed
//!   one gets the one thing a step can do with it, `drop`.
//!
//! A step with a `_` hole does not parse until the holes are filled, and one
//! with only commented `drop`s (a removed field) fails `migrate_incomplete`
//! until the author reads or drops it, so there is no re-check on the way out
//! (unlike the `refactor` actions): it checks once they are done, and the
//! reconcile then accepts the change. The action is
//! read-only on the lock, like the rest of the editor.

use std::collections::BTreeMap;

use bynk_check::schema_registry::{SchemaRegistry, StoreShape};
use bynk_syntax::ast::{AgentDecl, CommonsItem, SourceUnit};
use bynk_syntax::lexer::tokenize;
use bynk_syntax::parser::parse_unit_with_recovery;
use bynk_syntax::span::Span;
use tower_lsp::lsp_types::*;

pub const CATEGORY: &str = "bynk.agent.non_additive_state_change";

/// The planned step: its title and the edits that write it.
pub struct Plan {
    pub version: i64,
    pub edits: Vec<(Span, String)>,
}

/// The storage kinds a step can neither read nor assign.
fn no_value(kind: &str) -> bool {
    matches!(kind, "Set" | "Log" | "Cache")
}

/// The type a stored field's recorded structure spells in source, or `None`
/// when it is not a plain Bynk type (a record or sum is recorded
/// structurally, with its names erased).
fn render(ty: &str) -> Option<String> {
    const NAMES: [&str; 12] = [
        "Int", "String", "Bool", "Float", "Duration", "Instant", "Bytes", "Decimal", "Option",
        "List", "Set", "Map",
    ];
    let ty = ty.trim();
    let (head, args) = match ty.find('[') {
        Some(i) => {
            let inner = ty[i + 1..].strip_suffix(']')?;
            (&ty[..i], Some(inner))
        }
        None => (ty, None),
    };
    if !NAMES.contains(&head) {
        return None;
    }
    let Some(inner) = args else {
        return Some(head.to_string());
    };
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (i, c) in inner.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                parts.push(render(&inner[start..i])?);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(render(&inner[start..])?);
    Some(format!("{head}[{}]", parts.join(", ")))
}

/// A stored field as the old type declares it: its type, or `_` (with the
/// recorded structure in a comment) when it cannot be spelled.
fn old_field(f: &StoreShape) -> String {
    let ty = match f.kind.as_str() {
        "Cell" => render(&f.ty),
        "Map" => render(&format!("Map[{}]", f.ty)),
        _ => None,
    };
    match ty {
        Some(ty) => format!("{}: {ty}", f.name),
        None => format!(
            "{}: _ /* declare as version stored it: {} of {} */",
            f.name, f.kind, f.ty
        ),
    }
}

fn describe(f: &StoreShape) -> String {
    format!("{}[{}]", f.kind, f.ty)
}

/// The agent whose name `span` is, in `text`.
fn agent_at(text: &str, span: Span) -> Option<AgentDecl> {
    let tokens = tokenize(text).ok()?;
    let (unit, _) = parse_unit_with_recovery(&tokens, text);
    let items = match unit? {
        SourceUnit::Context(c) => c.items,
        SourceUnit::Adapter(a) => a.items,
        _ => return None,
    };
    items.into_iter().find_map(|i| match i {
        CommonsItem::Agent(a) if (a.name.span.start, a.name.span.end) == (span.start, span.end) => {
            Some(a)
        }
        _ => None,
    })
}

/// `base`, or `base2`, … — the first that is not a word of `text`.
fn fresh_name(text: &str, declared: &dyn Fn(&str) -> bool, base: &str) -> String {
    let taken = |name: &str| {
        declared(name)
            || text.match_indices(name).any(|(i, _)| {
                let before = text[..i].chars().next_back();
                let after = text[i + name.len()..].chars().next();
                !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                    && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
    };
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}{n}"))
        .find(|name| !taken(name))
        .expect("an unused name")
}

/// The step for the agent whose name is at `agent_name`, against the lock's
/// current version of its class. `unit` is the context's name and `current`
/// the agent's live `store` shape. `None` when there is nothing to offer:
/// the lock does not record the class, or a step from that version exists.
pub fn plan(
    text: &str,
    agent_name: Span,
    unit: &str,
    lock: &SchemaRegistry,
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
    current: impl FnOnce(&AgentDecl) -> Vec<StoreShape>,
) -> Option<Plan> {
    let agent = agent_at(text, agent_name)?;
    // `agent New replaces Old` reads the recorded history under `Old`.
    let entry = lock
        .get_agent(&format!("{unit}.{}", agent.name.name))
        .or_else(|| {
            let old = agent.replaces.as_ref()?;
            lock.get_agent(&format!("{unit}.{}", old.name))
        })?;
    let n = entry.version;
    let stored = &entry.shape(n)?.fields;
    if agent.migrations.iter().any(|m| m.from == n) {
        return None;
    }
    let now_fields = current(&agent);
    let stored: BTreeMap<&str, &StoreShape> = stored.iter().map(|f| (f.name.as_str(), f)).collect();
    let now: BTreeMap<&str, &StoreShape> =
        now_fields.iter().map(|f| (f.name.as_str(), f)).collect();

    let mut old_fields: Vec<String> = Vec::new();
    let mut body: Vec<String> = Vec::new();
    for (name, s) in &stored {
        match now.get(name) {
            None if no_value(&s.kind) => body.push(format!(
                "// `{name}` was removed ({}); it cannot be read, only dropped\n    drop {name}",
                describe(s)
            )),
            None => {
                old_fields.push(old_field(s));
                body.push(format!(
                    "// `{name}` ({}) was removed: read it as `old.{name}` in a field above, or \
                     discard it\n    // drop {name}",
                    describe(s)
                ));
            }
            Some(c) if c.kind != s.kind || c.ty != s.ty => {
                if no_value(&c.kind) || no_value(&s.kind) {
                    body.push(format!(
                        "// `{name}` changed from {} to {}; it can only be dropped, which \
                         starts it afresh\n    drop {name}",
                        describe(s),
                        describe(c)
                    ));
                } else {
                    old_fields.push(old_field(s));
                    body.push(format!(
                        "// `{name}` changed from {} (`old.{name}`) to {}\n    {name} := _",
                        describe(s),
                        describe(c)
                    ));
                }
            }
            Some(_) => {}
        }
    }
    for (name, c) in &now {
        if !stored.contains_key(name) && !no_value(&c.kind) {
            body.push(format!(
                "// `{name}` ({}) is new: fill it in, or delete the line to start from its \
                 zero value\n    {name} := _",
                describe(c)
            ));
        }
    }
    if body.is_empty() {
        return None;
    }

    let mut edits = Vec::new();
    let mut header = format!("migrate from {n}");
    if !old_fields.is_empty() {
        let ty = fresh_name(
            text,
            &|n| types.contains_key(n),
            &format!("{}V{n}", agent.name.name),
        );
        edits.push((
            Span::new(agent.span.end, agent.span.end),
            format!("\n\ntype {ty} = {{\n  {}\n}}", old_fields.join(",\n  ")),
        ));
        header.push_str(&format!(" (old: {ty})"));
    }
    let at = agent
        .store_fields
        .iter()
        .map(|f| f.span.end)
        .chain(agent.invariants.iter().map(|i| i.span.end))
        .chain(agent.transitions.iter().map(|t| t.span.end))
        .chain(agent.migrations.iter().map(|m| m.span.end))
        .max()
        // Every store field removed: the step still goes ahead of the handlers.
        .unwrap_or_else(|| agent.key_type.span().end);
    edits.push((
        Span::new(at, at),
        format!("\n\n  {header} {{\n    {}\n  }}", body.join("\n    ")),
    ));
    // Source order, as edits are applied.
    edits.sort_by_key(|(span, _)| span.start);
    Some(Plan { version: n, edits })
}

/// The quick-fix for `plan`, its edits applied to `text` versioned `version`.
pub fn action(plan: &Plan, text: &str, uri: &Url, version: Option<i32>) -> CodeActionOrCommand {
    let edits = plan
        .edits
        .iter()
        .map(|(span, new_text)| {
            OneOf::Left(TextEdit {
                range: crate::position::span_to_range(text, *span),
                new_text: new_text.clone(),
            })
        })
        .collect();
    CodeActionOrCommand::CodeAction(CodeAction {
        title: format!("Add migration from version {}", plan.version),
        kind: Some(CodeActionKind::QUICKFIX),
        edit: Some(WorkspaceEdit {
            changes: None,
            document_changes: Some(DocumentChanges::Edits(vec![TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version,
                },
                edits,
            }])),
            change_annotations: None,
        }),
        ..Default::default()
    })
}

/// The actions for the `non_additive_state_change` diagnostics `requested`
/// touches. `lock` is the project's lock content (`None`: nothing to read).
#[allow(clippy::too_many_arguments)]
pub fn actions(
    text: &str,
    diagnostics: &[bynk_ide::Diagnostic],
    requested: Span,
    uri: &Url,
    version: Option<i32>,
    lock: Option<&SchemaRegistry>,
    unit: &str,
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
) -> Vec<CodeActionOrCommand> {
    let Some(lock) = lock else {
        return Vec::new();
    };
    diagnostics
        .iter()
        .filter(|d| {
            d.error.category == CATEGORY
                && d.error.span.start <= requested.end
                && requested.start <= d.error.span.end
        })
        .filter_map(|d| {
            plan(text, d.error.span, unit, lock, types, |agent| {
                bynk_check::schema_registry::agent_snapshot(agent, types)
            })
        })
        .map(|p| action(&p, text, uri, version))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn renders_plain_types_only() {
        assert_eq!(render("String").as_deref(), Some("String"));
        assert_eq!(
            render("Map[String, List[Int]]").as_deref(),
            Some("Map[String, List[Int]]")
        );
        assert_eq!(render("{a: Int}"), None);
        assert_eq!(render("Option[|Leaf|Node(x: Int)]"), None);
    }

    fn lock(fields: &[(&str, &str)]) -> String {
        let kinded: Vec<(&str, &str, &str)> =
            fields.iter().map(|(n, t)| (*n, "Cell", *t)).collect();
        lock_kinds(&kinded)
    }

    fn lock_kinds(fields: &[(&str, &str, &str)]) -> String {
        let mut s = String::from(
            "version = 2\n\n[events]\n\n[agents.\"shop.Cart\"]\nversion = 1\nfloor = 1\n\n\
             [[agents.\"shop.Cart\".shapes]]\nversion = 1\nadditive = false\n",
        );
        for (name, kind, ty) in fields {
            s.push_str(&format!(
                "\n[[agents.\"shop.Cart\".shapes.fields]]\nname = \"{name}\"\nkind = \"{kind}\"\n\
                 type = \"{ty}\"\nrefinement = \"{ty}\"\n"
            ));
        }
        s
    }

    fn source(stores: &str) -> String {
        format!(
            "context shop\n\nagent Cart {{\n  key id: String\n\n{stores}\n\n  \
             on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
        )
    }

    struct Round {
        categories: Vec<&'static str>,
        schema_errors: Vec<String>,
        plan: Option<Plan>,
    }

    /// One analysis round over `src` against `lock_text`: the diagnostics'
    /// categories, every agent-schema error, and the action's plan.
    fn round(tag: &str, src: &str, lock_text: &str) -> Round {
        let dir: PathBuf =
            std::env::temp_dir().join(format!("bynk_migration_step_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/shop")).unwrap();
        std::fs::write(dir.join("bynk.toml"), "[project]\nname = \"shop\"\n").unwrap();
        std::fs::write(dir.join("src/shop/cart.bynk"), src).unwrap();
        let canonical = dir.canonicalize().unwrap();
        let roots = bynk_ide::AnalysisRoots::Project(canonical.clone());
        let overlay = std::collections::HashMap::from([(
            canonical.join("src/shop/cart.bynk"),
            src.to_string(),
        )]);
        let result = bynk_ide::diagnose_project_with(
            &roots,
            &overlay,
            &bynk_ide::SchemaLock::On {
                existing: Some(lock_text.to_string()),
            },
        );
        let diags: Vec<&bynk_ide::Diagnostic> = result
            .files
            .iter()
            .flat_map(|f| f.diagnostics.iter())
            .chain(result.unattributed.iter())
            .collect();
        let categories = diags.iter().map(|d| d.error.category).collect();
        let schema_errors = diags
            .iter()
            .filter(|d| d.error.category.starts_with("bynk.agent."))
            .map(|d| format!("{}: {}", d.error.category, d.error.message))
            .collect();
        let registry = bynk_check::schema_registry::parse_lock(Some(lock_text), &dir).unwrap();
        let file = &result.files[0];
        let plan = file
            .diagnostics
            .iter()
            .find(|d| d.error.category == CATEGORY)
            .and_then(|d| {
                let info = result.boundary_info.get("shop")?;
                plan(
                    &file.text,
                    d.error.span,
                    "shop",
                    &registry,
                    &info.types,
                    |a| bynk_check::schema_registry::agent_snapshot(a, &info.types),
                )
            });
        let _ = std::fs::remove_dir_all(&dir);
        Round {
            categories,
            schema_errors,
            plan,
        }
    }

    fn apply(text: &str, plan: &Plan) -> String {
        crate::fix_all::apply(text, &plan.edits)
    }

    /// The action's output against `stored`, with `fills` applied in place of
    /// its holes, must leave the project with no agent-schema error.
    fn assert_fills_to_clean(
        tag: &str,
        stored: &[(&str, &str)],
        stores: &str,
        fills: &[(&str, &str)],
    ) -> String {
        assert_fills_lock(tag, &lock(stored), stores, fills)
    }

    fn assert_fills_lock(
        tag: &str,
        lock_text: &str,
        stores: &str,
        fills: &[(&str, &str)],
    ) -> String {
        let (lock_text, src) = (lock_text.to_string(), source(stores));
        let before = round(tag, &src, &lock_text);
        assert!(
            before.categories.contains(&CATEGORY),
            "{tag}: expected the diagnostic: {:?}",
            before.categories
        );
        let written = apply(&src, &before.plan.expect("an action is offered"));
        assert!(
            written.contains(":= _") || written.contains("// drop"),
            "{tag}: holes are left:\n{written}"
        );
        let mut filled = written.clone();
        for (from, to) in fills {
            assert!(filled.contains(from), "{tag}: no `{from}` in:\n{written}");
            filled = filled.replace(from, to);
        }
        let after = round(&format!("{tag}_filled"), &filled, &lock_text);
        assert!(
            after.schema_errors.is_empty() && after.categories.is_empty(),
            "{tag}: the filled step must check and reconcile: {:?}\n{filled}",
            after.categories
        );
        written
    }

    #[test]
    fn a_renamed_field_is_read_through_old() {
        let written = assert_fills_to_clean(
            "rename",
            &[("owner", "String")],
            "  store ownerName: Cell[String]",
            &[("ownerName := _", "ownerName := old.owner")],
        );
        assert!(
            written.contains("type CartV1 = {\n  owner: String\n}"),
            "{written}"
        );
        assert!(
            written.contains("migrate from 1 (old: CartV1)"),
            "{written}"
        );
    }

    #[test]
    fn a_retyped_field_gets_a_hole() {
        let written = assert_fills_to_clean(
            "retype",
            &[("count", "Int")],
            "  store count: Cell[String]",
            &[("count := _", "count := old.count.toString()")],
        );
        assert!(written.contains("changed from Cell[Int]"), "{written}");
    }

    #[test]
    fn a_removed_field_is_dropped_on_purpose() {
        let written = assert_fills_to_clean(
            "removed",
            &[("owner", "String"), ("total", "Int")],
            "  store owner: Cell[String]",
            &[("// drop total", "drop total")],
        );
        // Unchanged `owner` is carried by the language: not in the step.
        assert!(!written.contains("owner :="), "{written}");
    }

    #[test]
    fn nothing_is_offered_when_a_step_exists_or_the_lock_has_no_class() {
        let lock_text = lock(&[("owner", "String")]);
        let src = source(
            "  store ownerName: Cell[String]\n  migrate from 1 (old: CartV1) {\n    ownerName := old.owner\n  }",
        );
        assert!(round("exists", &src, &lock_text).plan.is_none());
        let empty = "version = 2\n\n[events]\n";
        assert!(
            round("nolock", &source("  store a: Cell[String]"), empty)
                .plan
                .is_none()
        );
    }

    #[test]
    fn a_removed_map_is_read_with_its_recorded_kind() {
        let lock_text = lock_kinds(&[("owner", "Cell", "String"), ("items", "Map", "String, Int")]);
        let written = assert_fills_lock(
            "map",
            &lock_text,
            "  store owner: Cell[String]",
            &[("// drop items", "drop items")],
        );
        assert!(written.contains("items: Map[String, Int]"), "{written}");
    }

    #[test]
    fn a_changed_set_is_dropped_and_a_new_field_gets_a_hole() {
        let lock_text = lock_kinds(&[("tags", "Set", "String"), ("total", "Cell", "Int")]);
        let written = assert_fills_lock(
            "set_new",
            &lock_text,
            "  store tags: Cell[String]\n  store note: Cell[String]",
            &[
                ("note := _", "note := \"n/a\""),
                ("// drop total", "drop total"),
            ],
        );
        assert!(written.contains("\n    drop tags"), "{written}");
    }

    #[test]
    fn a_stored_record_is_left_as_a_placeholder_type() {
        let lock_text = lock_kinds(&[
            ("owner", "Cell", "String"),
            ("profile", "Cell", "{name: String}"),
        ]);
        let r = round("record", &source("  store owner: Cell[String]"), &lock_text);
        let written = apply(&source("  store owner: Cell[String]"), &r.plan.unwrap());
        assert!(
            written.contains("profile: _ /* declare as version stored it"),
            "{written}"
        );
    }

    #[test]
    fn a_name_the_context_declares_elsewhere_is_not_reused() {
        assert_eq!(fresh_name("", &|n| n == "CartV1", "CartV1"), "CartV12");
    }
}
