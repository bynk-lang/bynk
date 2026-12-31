use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::checker::CapabilityInfo;
use crate::index::{IndexBuilder, ProjectIndex, RefEdge, RefSink, SiteRef, SymbolKind};
use crate::project_model::UnitInfo;
use crate::resolver::{self, MethodTable as ResolverMethodTable};
use bynk_project::{ParsedFile, UnitKind};
use bynk_syntax::ast::SourceUnit;
use bynk_syntax::ast::{
    ActorDecl, AgentDecl, AssetDecl, BaseType, Block, CapRef, CapabilityDecl, CommonsItem,
    ConstDecl, ConsumesDecl, EmbedDecl, EventDecl, ExportKind, Expr, ExprId, ExprKind, FnDecl,
    FnName, HandlerKind, Ident, Param, ProviderDecl, ServiceDecl, ServiceProtocol, Trivia,
    TypeBody, TypeDecl, TypeRef, UsesDecl, Visibility,
};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::Span;

/// #4045: per unit, a name a `uses` clause renames or qualifies, to the commons it
/// comes from and the name that commons declares it as.
fn use_renames_of(
    unit_tables: &HashMap<String, UnitTable>,
) -> HashMap<String, HashMap<String, (String, String)>> {
    unit_tables
        .iter()
        .map(|(unit, t)| {
            let renames = t
                .use_views
                .iter()
                .flat_map(|(target, view)| {
                    view.use_origin
                        .iter()
                        .map(move |(key, orig)| (key.clone(), (target.clone(), orig.clone())))
                })
                .collect::<HashMap<_, _>>();
            (unit.clone(), renames)
        })
        .filter(|(_, r)| !r.is_empty())
        .collect()
}

/// #2887: only the aliases `phase_resolve_consumes` accepted, per unit, as
/// alias -> (consumed unit, declared name).
fn type_aliases_of(
    unit_type_aliases: &HashMap<String, HashMap<String, ConsumedTypeAlias>>,
) -> HashMap<String, HashMap<String, (String, String)>> {
    unit_type_aliases
        .iter()
        .map(|(unit, aliases)| {
            let aliases = aliases
                .iter()
                .map(|(alias, a)| (alias.clone(), (a.target.clone(), a.original.clone())))
                .collect();
            (unit.clone(), aliases)
        })
        .collect()
}

/// Record what each template file may fill. A file two declarations name (from different units)
/// offers both their names.
fn merge_template_scopes(
    index: &mut ProjectIndex,
    scopes: Vec<(std::path::PathBuf, crate::index::TemplateScope)>,
) {
    for (path, scope) in scopes {
        let merged = index.template_scopes.entry(path).or_default();
        for field in scope.fields {
            if !merged.fields.iter().any(|f| f.name == field.name) {
                merged.fields.push(field);
            }
        }
        for asset in scope.assets {
            if !merged.assets.contains(&asset) {
                merged.assets.push(asset);
            }
        }
    }
}

/// v0.25 (ADR 0053): walk every parsed file's top-level declarations into
/// the def table (synthetic first-party units and test files excluded —
/// neither declares user-editable symbols), then qualify and attach the
/// recorded edges. Methods register as owners only (attribution), not as
/// symbols — they are deferred along with fields and op names.
pub fn assemble_index(
    parsed: &[ParsedFile],
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_type_aliases: &HashMap<String, HashMap<String, ConsumedTypeAlias>>,
    unit_tables: &HashMap<String, UnitTable>,
    refs: RefSink,
) -> ProjectIndex {
    let mut builder = IndexBuilder::default();
    builder.set_use_renames(use_renames_of(unit_tables));
    let mut uses = unit_uses.clone();
    uses.extend(refs.extra_uses);
    builder.set_uses(uses);
    builder.set_consumes(unit_consumes.clone());
    builder.set_type_aliases(type_aliases_of(unit_type_aliases));
    for pf in parsed {
        // #2834: a suite's helper `fn`s are definitions in the suite's own
        // namespace (`test_suites::suite_helper_namespace`); its cases are
        // not declarations.
        if let SourceUnit::Suite(suite) = pf.unit() {
            let path = pf.identity_path();
            let ns = crate::test_suites::suite_helper_namespace(&suite.target.joined(), &path);
            // #2841: a fixture is a constant of the suite, like an embed.
            for f in &suite.fixtures {
                builder.add_leaf_def(
                    &ns,
                    SymbolKind::Embed,
                    &f.name.name,
                    SiteRef {
                        path: path.clone(),
                        span: f.name.span,
                    },
                    symbol_modifiers(&ns, None),
                );
            }
            // #3066: a suite's own types and constants are definitions of the
            // suite's namespace too.
            for t in &suite.types {
                builder.add_def(
                    &ns,
                    SymbolKind::Type,
                    &t.name.name,
                    SiteRef {
                        path: path.clone(),
                        span: t.name.span,
                    },
                    symbol_modifiers(&ns, Some(t)),
                );
            }
            for c in &suite.consts {
                builder.add_leaf_def(
                    &ns,
                    SymbolKind::Const,
                    &c.name.name,
                    SiteRef {
                        path: path.clone(),
                        span: c.name.span,
                    },
                    symbol_modifiers(&ns, None),
                );
            }
            for f in &suite.fns {
                if let FnName::Free(id) = &f.name {
                    builder.add_def(
                        &ns,
                        SymbolKind::Fn,
                        &id.name,
                        SiteRef {
                            path: path.clone(),
                            span: id.span,
                        },
                        symbol_modifiers(&ns, None),
                    );
                }
            }
        }
        if matches!(pf.kind(), UnitKind::Test | UnitKind::Integration) {
            continue;
        }
        let unit = pf.unit().name().joined();
        // v0.28 (ADR 0057): synthetic first-party units stay out of
        // `symbols` (their defs point at files not on disk — the v0.25
        // rule), but their declarations register for the second
        // qualification pass so references to them colour as tokens.
        if pf.is_synthetic() {
            for item in pf.items() {
                add_first_party_member_sites(&mut builder, &unit, &pf.identity_path(), item);
                let (kind, name, span, modifiers) = match item {
                    CommonsItem::Type(t) => (
                        SymbolKind::Type,
                        &t.name.name,
                        Some(t.name.span),
                        symbol_modifiers(&unit, Some(t)),
                    ),
                    // Events track, slice 0 (spine #936): an `event` indexes
                    // as an ordinary `Type` symbol — it *is* one, a record,
                    // registered via `EventDecl::as_type_decl`. A dedicated
                    // `SymbolKind::Event` (its own hover/completion icon) is
                    // a follow-on, not a slice-0 blocker.
                    CommonsItem::Event(e) => (
                        SymbolKind::Type,
                        &e.name.name,
                        Some(e.name.span),
                        symbol_modifiers(&unit, None),
                    ),
                    CommonsItem::Fn(f) => match &f.name {
                        FnName::Free(id) => (
                            SymbolKind::Fn,
                            &id.name,
                            Some(id.span),
                            symbol_modifiers(&unit, None),
                        ),
                        FnName::Method { .. } => continue,
                    },
                    CommonsItem::Capability(c) => (
                        SymbolKind::Capability,
                        &c.name.name,
                        Some(c.name.span),
                        symbol_modifiers(&unit, None),
                    ),
                    CommonsItem::Service(s) => (
                        SymbolKind::Service,
                        &s.name.name,
                        Some(s.name.span),
                        symbol_modifiers(&unit, None),
                    ),
                    CommonsItem::Agent(a) => (
                        SymbolKind::Agent,
                        &a.name.name,
                        Some(a.name.span),
                        symbol_modifiers(&unit, None),
                    ),
                    CommonsItem::Provider(p) => (
                        SymbolKind::Provider,
                        &p.provider_name.name,
                        Some(p.provider_name.span),
                        symbol_modifiers(&unit, None),
                    ),
                    CommonsItem::Actor(a) => (
                        SymbolKind::Actor,
                        &a.name.name,
                        Some(a.name.span),
                        symbol_modifiers(&unit, None),
                    ),
                    CommonsItem::Messages(m) => (
                        SymbolKind::Messages,
                        &m.tag,
                        None,
                        symbol_modifiers(&unit, None),
                    ),
                    // #1883: an asset indexes under its own kind, keyed by
                    // name in the declaring unit.
                    CommonsItem::Asset(a) => (
                        SymbolKind::Asset,
                        &a.name.name,
                        Some(a.name.span),
                        symbol_modifiers(&unit, None),
                    ),
                    // #2387: an embed indexes under its own kind, keyed by
                    // name in the declaring unit.
                    CommonsItem::Embed(e) => (
                        SymbolKind::Embed,
                        &e.name.name,
                        Some(e.name.span),
                        symbol_modifiers(&unit, None),
                    ),
                    // #2617: a constant indexes under its own kind, keyed by
                    // name in the declaring unit.
                    CommonsItem::Const(c) => (
                        SymbolKind::Const,
                        &c.name.name,
                        Some(c.name.span),
                        symbol_modifiers(&unit, None),
                    ),
                };
                builder.add_first_party_def(&unit, kind, name, modifiers);
                if let Some(span) = span {
                    let site = SiteRef {
                        path: pf.identity_path(),
                        span,
                    };
                    builder.add_first_party_site(&unit, kind, name, site);
                }
            }
            continue;
        }
        let site = |id: &Ident| SiteRef {
            path: pf.identity_path(),
            span: id.span,
        };
        for item in pf.items() {
            match item {
                CommonsItem::Type(t) => {
                    builder.add_def(
                        &unit,
                        SymbolKind::Type,
                        &t.name.name,
                        site(&t.name),
                        symbol_modifiers(&unit, Some(t)),
                    );
                    // v0.129 (#259): record a refined/opaque type's builtin base
                    // for the refinement-family codelens. A plain alias
                    // (`type Age = Int`) counts — it parses as `Refined { …, base }`
                    // with no `where`, still declared over the base.
                    if let TypeBody::Refined {
                        base, base_span, ..
                    }
                    | TypeBody::Opaque {
                        base, base_span, ..
                    } = &t.body
                    {
                        let opaque = matches!(t.body, TypeBody::Opaque { .. });
                        let base_site = SiteRef {
                            path: pf.identity_path(),
                            span: *base_span,
                        };
                        builder.add_refinement(&unit, &t.name.name, *base, opaque, base_site);
                    }
                    // v0.36 (ADR 0069, slice 2): record fields are first-class
                    // symbols keyed by the compound `"Type.field"` name.
                    if let TypeBody::Record(r) = &t.body {
                        for field in &r.fields {
                            builder.add_def(
                                &unit,
                                SymbolKind::Field,
                                &format!("{}.{}", t.name.name, field.name.name),
                                site(&field.name),
                                symbol_modifiers(&unit, None),
                            );
                        }
                    }
                }
                // Events track, slice 0 (spine #936): an `event` indexes
                // exactly like a `Type` whose body is a record — same
                // `SymbolKind::Type`/`SymbolKind::Field` reuse as the
                // synthetic-unit arm above, so hover/go-to-def/rename work
                // on an event and its fields without a new symbol kind.
                CommonsItem::Event(e) => {
                    builder.add_def(
                        &unit,
                        SymbolKind::Type,
                        &e.name.name,
                        site(&e.name),
                        symbol_modifiers(&unit, None),
                    );
                    for field in &e.body.fields {
                        builder.add_def(
                            &unit,
                            SymbolKind::Field,
                            &format!("{}.{}", e.name.name, field.name.name),
                            site(&field.name),
                            symbol_modifiers(&unit, None),
                        );
                    }
                }
                CommonsItem::Fn(f) => match &f.name {
                    FnName::Free(id) => {
                        builder.add_def(
                            &unit,
                            SymbolKind::Fn,
                            &id.name,
                            site(id),
                            symbol_modifiers(&unit, None),
                        );
                    }
                    FnName::Method { .. } => {
                        // v0.36 (ADR 0069): a method is a first-class symbol
                        // keyed by the compound `"Type.method"` name, and (as
                        // before) an attribution owner for call-hierarchy.
                        builder.add_owner(&unit, &f.name.display(), &pf.identity_path());
                        builder.add_def(
                            &unit,
                            SymbolKind::Method,
                            &f.name.display(),
                            site(f.name.ident()),
                            symbol_modifiers(&unit, None),
                        );
                    }
                },
                CommonsItem::Capability(c) => {
                    builder.add_def(
                        &unit,
                        SymbolKind::Capability,
                        &c.name.name,
                        site(&c.name),
                        symbol_modifiers(&unit, None),
                    );
                    // v0.36 (ADR 0069, slice 2): capability operations are
                    // first-class symbols keyed by the compound `"Cap.op"` name.
                    for op in &c.ops {
                        builder.add_def(
                            &unit,
                            SymbolKind::CapabilityOp,
                            &format!("{}.{}", c.name.name, op.name.name),
                            site(&op.name),
                            symbol_modifiers(&unit, None),
                        );
                    }
                }
                CommonsItem::Service(s) => add_service_defs(&mut builder, &unit, pf, s),
                CommonsItem::Agent(a) => add_agent_defs(&mut builder, &unit, pf, a),
                CommonsItem::Provider(p) => {
                    builder.add_def(
                        &unit,
                        SymbolKind::Provider,
                        &p.provider_name.name,
                        site(&p.provider_name),
                        symbol_modifiers(&unit, None),
                    );
                }
                CommonsItem::Actor(a) => {
                    builder.add_def(
                        &unit,
                        SymbolKind::Actor,
                        &a.name.name,
                        site(&a.name),
                        symbol_modifiers(&unit, None),
                    );
                }
                CommonsItem::Messages(m) => {
                    // The tag is a string literal, not an `Ident`, so build the
                    // `SiteRef` from its span directly rather than via `site`.
                    builder.add_def(
                        &unit,
                        SymbolKind::Messages,
                        &m.tag,
                        SiteRef {
                            path: pf.identity_path(),
                            span: m.tag_span,
                        },
                        symbol_modifiers(&unit, None),
                    );
                }
                // #1883: an asset's declaration site, for hover, go-to-
                // definition, references, rename and semantic tokens. A bare
                // use in a unit that `uses` this one resolves here through the
                // qualification pass, as a function's does. A leaf def: an
                // asset encloses no call site, so it registers no owner (one
                // would clash with a same-named service's — review of #1924).
                CommonsItem::Asset(a) => {
                    builder.add_leaf_def(
                        &unit,
                        SymbolKind::Asset,
                        &a.name.name,
                        site(&a.name),
                        symbol_modifiers(&unit, None),
                    );
                }
                // #2387: an embed's declaration site, for hover, go-to-
                // definition, references, rename and semantic tokens — a leaf
                // def, like an asset, so it takes over no owner entry.
                CommonsItem::Embed(e) => {
                    builder.add_leaf_def(
                        &unit,
                        SymbolKind::Embed,
                        &e.name.name,
                        site(&e.name),
                        symbol_modifiers(&unit, None),
                    );
                }
                // #2617: a constant's declaration site — a def that owns the
                // references in its initialiser (another constant, a type).
                CommonsItem::Const(c) => {
                    builder.add_leaf_def(
                        &unit,
                        SymbolKind::Const,
                        &c.name.name,
                        site(&c.name),
                        symbol_modifiers(&unit, None),
                    );
                }
            }
        }
    }
    let unit_edges = index_units(&mut builder, parsed);
    let mut edges = refs.edges;
    edges.extend(unit_edges);
    let mut index = builder.build(edges);
    merge_template_scopes(&mut index, refs.template_scopes);
    index.hole_notes = refs.hole_notes;
    index
}

/// #4183 (decision A): index every unit as a [`SymbolKind::Unit`] symbol.
///
/// A unit's definition is the name in its header; a unit split across files has
/// one header per file, the first of which (in project order) is the definition
/// and the rest references, so find-references and rename reach every header. The
/// other references are a `consumes` or `uses` target, a suite's target and each
/// context an `IsContext(…)` names. Every site spans the whole dotted name.
///
/// This is a syntactic pass over the parsed units: a name resolves to a unit
/// only if some file declares it, and an edge to any other name is dropped when
/// the index is built, as an unresolved edge is for every kind. Synthetic
/// first-party units (`bynk.*`) are not on disk, so they are neither defined nor
/// referenced here.
fn index_units(builder: &mut IndexBuilder, parsed: &[ParsedFile]) -> Vec<RefEdge> {
    let mut defined: HashSet<String> = HashSet::new();
    let mut edges: Vec<RefEdge> = Vec::new();
    let edge = |pf: &ParsedFile, name: &str, span: Span| RefEdge {
        span,
        kind: SymbolKind::Unit,
        name: name.to_string(),
        unit: Some(name.to_string()),
        file: pf.identity_path(),
        namespace: None,
        owner: None,
        provides: false,
    };
    for pf in parsed {
        if pf.is_synthetic() {
            continue;
        }
        // A suite is not a unit: its own name is its target, a reference. An
        // adapter is a unit of another kind (the issue's decision A covers
        // contexts and commons): it is neither defined nor referenced here, so a
        // `consumes` of one resolves as it did before, lexically. Its own `uses`
        // and `consumes` clauses are references all the same.
        let is_suite = matches!(pf.unit(), SourceUnit::Suite(_));
        let is_adapter = matches!(pf.unit(), SourceUnit::Adapter(_));
        let name = pf.unit().name();
        let joined = name.joined();
        if is_adapter {
            // No header symbol.
        } else if is_suite {
            edges.push(edge(pf, &joined, name.span));
        } else if defined.insert(joined.clone()) {
            builder.add_leaf_def(
                &joined,
                SymbolKind::Unit,
                &joined,
                SiteRef {
                    path: pf.identity_path(),
                    span: name.span,
                },
                symbol_modifiers(&joined, None),
            );
        } else {
            edges.push(edge(pf, &joined, name.span));
        }
        let (uses, consumes): (&[UsesDecl], &[ConsumesDecl]) = match pf.unit() {
            SourceUnit::Commons(c) => (&c.uses, &[]),
            SourceUnit::Context(c) => (&c.uses, &c.consumes),
            SourceUnit::Adapter(a) => (&a.uses, &a.consumes),
            SourceUnit::Suite(s) => (&s.uses, &[]),
        };
        for u in uses {
            edges.push(edge(pf, &u.target.joined(), u.target.span));
        }
        for c in consumes {
            edges.push(edge(pf, &c.target.joined(), c.target.span));
        }
        for item in pf.items() {
            let CommonsItem::Actor(actor) = item else {
                continue;
            };
            let Some(refinement) = &actor.refinement else {
                continue;
            };
            let mut names = Vec::new();
            crate::caller_admission::mentioned_names(&refinement.predicate, &mut names);
            for (context, span) in names {
                edges.push(edge(pf, &context, span));
            }
        }
    }
    edges
}

/// An agent's definitions: the class, its named handlers (`"Agent.handler"`, #304) and (#4980) its
/// `store` fields (`"Agent.field"`, `SymbolKind::Field` as an event's fields are), so hover,
/// go-to-definition, references and rename see them.
fn add_agent_defs(builder: &mut IndexBuilder, unit: &str, pf: &ParsedFile, a: &AgentDecl) {
    let site = |id: &Ident| SiteRef {
        path: pf.identity_path(),
        span: id.span,
    };
    builder.add_def(
        unit,
        SymbolKind::Agent,
        &a.name.name,
        site(&a.name),
        symbol_modifiers(unit, None),
    );
    // #304: an agent handler is a first-class symbol keyed by the compound `"Agent.handler"` name,
    // mirroring the v0.36 (ADR 0069) method/field/op convention. Service handlers have no
    // per-handler name (`method_name` is always `None`), so this is naturally agent-only.
    for h in &a.handlers {
        if let Some(name) = &h.method_name {
            builder.add_def(
                unit,
                SymbolKind::Handler,
                &format!("{}.{}", a.name.name, name.name),
                site(name),
                symbol_modifiers(unit, None),
            );
        }
    }
    for f in &a.store_fields {
        builder.add_def(
            unit,
            SymbolKind::Field,
            &format!("{}.{}", a.name.name, f.name.name),
            site(&f.name),
            symbol_modifiers(unit, None),
        );
    }
}

/// A service's definition, and (#3582) its callable handlers — `on call` and each `on http` route —
/// as call-only `Handler` symbols keyed `"service.call"` / `"service.POST /path"`,
/// so a cross-context call has a handler to be an edge to. The definition site is
/// the handler's `on` keyword; no other handler
/// kind can be called or is named by method and path.
fn add_service_defs(
    builder: &mut IndexBuilder,
    unit: &str,
    pf: &ParsedFile,
    service: &ServiceDecl,
) {
    let (path, source) = (pf.identity_path(), pf.source());
    builder.add_def(
        unit,
        SymbolKind::Service,
        &service.name.name,
        SiteRef {
            path: path.clone(),
            span: service.name.span,
        },
        symbol_modifiers(unit, None),
    );
    for h in &service.handlers {
        let label = match &h.kind {
            HandlerKind::Call => "call".to_string(),
            HandlerKind::Http { method, path, .. } => format!("{} {path}", method.as_str()),
            _ => continue,
        };
        let start = on_keyword_start(source, h);
        let span = Span {
            start,
            end: start + 2,
            ..h.span
        };
        builder.add_call_only_def(
            unit,
            &format!("{}.{label}", service.name.name),
            SiteRef {
                path: path.clone(),
                span,
            },
        );
    }
}

/// Byte offset of a handler's `on` keyword. `Handler.span` starts at the first
/// annotation when there is one, so skip past the annotations (and any
/// whitespace or `//` comments after them) in the source.
fn on_keyword_start(source: &str, h: &bynk_syntax::ast::Handler) -> usize {
    let Some(last) = h.annotations.last() else {
        return h.span.start;
    };
    let mut at = last.span.end;
    while let Some(rest) = source.get(at..) {
        let trimmed = rest.trim_start();
        at += rest.len() - trimmed.len();
        if trimmed.starts_with("//") {
            at += trimmed.find('\n').map_or(trimmed.len(), |n| n + 1);
        } else {
            break;
        }
    }
    if source.get(at..).is_some_and(|r| r.starts_with("on")) {
        at
    } else {
        h.span.start
    }
}

/// v0.28 (ADR 0057): a symbol's semantic-token modifiers from its
/// declaration. `refined` only when a refinement is present — `type X = Int`
/// is `Refined { refinement: None }`, a plain alias, and carries neither;
/// `opaque` is orthogonal (an `opaque … where` type carries both).
/// `platform_native` when the declaring unit is a platform adapter.
fn symbol_modifiers(unit: &str, type_decl: Option<&TypeDecl>) -> crate::index::SymbolModifiers {
    let (refined, opaque) = match type_decl.map(|t| &t.body) {
        Some(
            TypeBody::Refined { refinement, .. } | TypeBody::RefinedCollection { refinement, .. },
        ) => (refinement.is_some(), false),
        Some(TypeBody::Opaque { refinement, .. }) => (refinement.is_some(), true),
        _ => (false, false),
    };
    crate::index::SymbolModifiers {
        refined,
        opaque,
        platform_native: crate::firstparty::platform_of(unit).is_some(),
    }
}

/// Combined symbol tables for a single logical commons or context.
#[derive(Clone, Default)]
pub struct UnitTable {
    /// #2719: the build's needs-context set, stamped on once every unit is
    /// checked (empty before). Emission reads it to decide which handlers' `deps`
    /// carry the execution context; a table is the one value every such gate
    /// already holds.
    pub exec_plan: Arc<crate::exec_plan::ExecPlan>,
    /// #5157: each agent class's recorded schema history (`bynk.schema.lock`), by class name,
    /// stamped on once the lock is reconciled. `None` when the build read no lock (an editor session, a
    /// command that does not consult it): a typed `seed` is then not checked against a history. A typed
    /// `seed` is checked against the snapshot of the version it names.
    pub agent_locks: Option<Arc<HashMap<String, bynk_project::schema_registry::AgentEntry>>>,
    pub kind: Option<UnitKind>,
    /// #4348: a `commons … for tests`, which only suites reach.
    pub test_only: bool,
    pub types: HashMap<String, Arc<TypeDecl>>,
    pub fns: HashMap<String, Arc<FnDecl>>,
    pub methods: HashMap<String, ResolverMethodTable>,
    /// Per-context capabilities (v0.5). Empty for commons.
    pub capabilities: HashMap<String, CapabilityDecl>,
    /// Per-context providers (v0.5). One provider per capability in v0.5.
    /// Key: capability name. Value: provider declaration.
    pub providers: HashMap<String, ProviderDecl>,
    /// Per-context services (v0.5). Empty for commons.
    pub services: HashMap<String, ServiceDecl>,
    /// Per-context agents (v0.5). Empty for commons.
    pub agents: HashMap<String, Arc<AgentDecl>>,
    /// State-migrations S3 (#2248): the context's `removed agent`
    /// declarations, across its files.
    pub removed_agents: Vec<bynk_syntax::ast::RemovedAgentDecl>,
    /// v0.45: actors — boundary contracts consumed by handler `by` clauses.
    pub actors: HashMap<String, ActorDecl>,
    /// v0.15: capability names this context offers to consumers via
    /// `exports capability { … }`. Empty for commons.
    pub exported_capabilities: std::collections::HashSet<String>,
    /// Events track, slice 0 (spine #936): `event` declarations. Each also
    /// registers into `types` (via `EventDecl::as_type_decl`) so ordinary
    /// type-reference/exports/consumes/construction machinery treats it like
    /// any other record type; this table is the separate "is `name`
    /// specifically an event" answer — owner-only emission and the
    /// `from Events(E)`/`Events.emit[E]` "must name a declared event, not
    /// just any type" checks key off it. Empty for commons/adapters
    /// (`bynk.event.outside_context` rejects it there).
    pub events: HashMap<String, EventDecl>,
    /// #1883, slice 1a: `asset` declarations, by name — values of the
    /// built-in type `Asset`, local to this unit. A context or commons only
    /// (`bynk.asset.outside_context_or_commons`); a unit's visible assets
    /// add those of the commons it `uses` (`assets::compose_unit_assets`).
    pub assets: HashMap<String, AssetDecl>,
    /// #2387, slice 1: `embed` declarations, by name — `String` constants
    /// holding a project file's text, local to this unit. A context or commons
    /// only (`bynk.embed.outside_context_or_commons`); a unit's visible embeds
    /// add those of the commons it `uses` (`embeds::compose_unit_embeds`).
    pub embeds: HashMap<String, EmbedDecl>,
    /// #2617: `const` declarations, by name — values of their annotated type,
    /// local to this unit. A context or commons only
    /// (`bynk.resolve.const_outside_context_or_commons`); a unit's visible
    /// constants add those of the commons it `uses`
    /// (`consts::compose_unit_consts`).
    pub consts: HashMap<String, ConstDecl>,
    /// #291: the capabilities this unit flattens in with `consumes U { Cap }`,
    /// each mapped to the unit providing it — `phase_resolve_consumes`'s
    /// per-unit answer, recorded by [`record_flattened_caps`] so a test body's
    /// privileged view sees the target's platform seams.
    pub flattened_caps: HashMap<String, String>,
    /// #2887: the exported types this unit renames with `consumes U { T as
    /// Alias }`, keyed by the alias. Recorded by [`record_flattened_caps`].
    pub consumed_type_aliases: HashMap<String, ConsumedTypeAlias>,
    /// #3536: the types of the first-party units this unit consumes with a
    /// braced list (`consumes bynk { Logger }`) that the list does not name.
    /// A selective `consumes` brings in only what it lists, so these are not
    /// candidates for a name clash or a bare-variant lookup, and a declaration
    /// of this unit's own wins over them. Recorded by
    /// [`record_unselected_consumed_types`].
    pub unselected_consumed_types: std::collections::BTreeSet<String>,
    /// #3536: every type of those units the braces do not list, including the
    /// ones a listed capability's signatures reach (which stay in scope as
    /// values, so [`UnitTable::unselected_consumed_types`] leaves them out).
    /// What `bynk.consumes.type_not_selected` is reported against.
    pub unlisted_consumed_types: std::collections::BTreeSet<String>,
    /// #4618: the first-party units this unit consumes, in any form (`consumes bynk { Cookie }`,
    /// `consumes bynk.crypto`). The types its service signatures name from them are part of its
    /// contract. Recorded by [`record_unselected_consumed_types`].
    pub first_party_consumes: std::collections::BTreeSet<String>,
    /// #5621: those of them consumed whole (`consumes bynk.cloudflare`, with no braces). Their
    /// types are in scope with no clause that names them, so the experimental gate checks each
    /// one where it is written.
    pub first_party_whole: std::collections::BTreeSet<String>,
    /// S4a (#1966): the derived capabilities (`capability Sessions = Kv`)
    /// this context declares, by name, once resolved to their base by
    /// [`crate::project_model::phase_resolve_derived`]. Each is also in
    /// [`UnitTable::capabilities`], with its base's operations, so `given`,
    /// calls and test views treat it as an ordinary capability.
    pub derived: HashMap<String, DerivedInstance>,
    /// #4045: for each commons this unit `uses` through a braced list, an alias,
    /// a qualified name or a name another used commons also declares, the table
    /// as this unit sees it: public names only, selected and renamed as the
    /// clauses say, and each type's references renamed to match
    /// ([`crate::uses_view`]). A commons not listed is seen as its own table.
    /// Filled by [`crate::uses_view::attach_use_views`].
    pub use_views: std::collections::BTreeMap<String, UnitTable>,
    /// #4045: a bare name two used commons both bring in, with the qualified
    /// spelling of each, for `bynk.uses.ambiguous_name` where it is referenced.
    pub ambiguous_uses:
        std::collections::BTreeMap<String, Vec<crate::uses_view::AmbiguousProvider>>,
    /// #4045: on a [`UnitTable::use_views`] entry, each name the view files
    /// under a spelling other than the declared one, by its declared name, for
    /// the emitter's import.
    pub use_origin: HashMap<String, String>,
    /// #911: the codes of this unit's `@reference` message bundle: what a literal
    /// `message("code")` in this unit (or one of its suites) may name. `None` for a unit that
    /// declares no bundle, or no reference block (`bynk.messages.missing_reference` is its own
    /// error), where `render` is `bynk.locale`'s code-echo and there is nothing to check against.
    /// Built by `build_unit_table` from the unit's own files.
    pub message_codes: Option<Arc<std::collections::BTreeSet<String>>>,
    /// #911: each qualified spelling of a used unit's message-bundle `render` this unit writes
    /// (`Messages.render`), with that unit: what `bynk.messages.cross_unit_render` is reported
    /// against. Filled by [`crate::uses_view::attach_use_views`].
    pub bundle_render_spellings: std::collections::BTreeMap<String, String>,
}

/// One type's methods: its name, then its instance and static methods in key order.
pub(crate) type SortedMethods<'a> = (
    &'a String,
    Vec<(&'a String, &'a Arc<FnDecl>)>,
    Vec<(&'a String, &'a Arc<FnDecl>)>,
);

/// A method table with its maps in key order, so its `Debug` is the same for two
/// equal tables however their `HashMap`s happen to iterate (#3243 S2.3b: the
/// language server hashes the rendering).
pub(crate) fn sorted_methods(
    methods: &HashMap<String, ResolverMethodTable>,
) -> Vec<SortedMethods<'_>> {
    fn sorted(m: &HashMap<String, Arc<FnDecl>>) -> Vec<(&String, &Arc<FnDecl>)> {
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        v
    }
    let mut out: Vec<_> = methods
        .iter()
        .map(|(k, t)| (k, sorted(&t.instance), sorted(&t.statics)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(b.0));
    out
}

impl UnitTable {
    /// #5698: whether `name` is one of this unit's agents, or one of its functions that names one in
    /// its `given`. What calls either hands it the agent's `deps`.
    pub fn reaches_agent(&self, name: &str) -> bool {
        self.agents.contains_key(name)
            || self.fns.get(name).is_some_and(|f| {
                f.given
                    .iter()
                    .any(|g| g.prefix().is_none() && self.agents.contains_key(g.key()))
            })
    }

    /// The agents and functions [`UnitTable::reaches_agent`] holds for.
    pub fn agent_callers(&self) -> HashSet<String> {
        self.agents
            .keys()
            .chain(self.fns.keys())
            .filter(|n| self.reaches_agent(n))
            .cloned()
            .collect()
    }

    /// #4045: the table of used commons `target` as this unit sees it: its
    /// [`UnitTable::use_views`] entry when the clauses select, rename or qualify
    /// its names, else `plain` (the commons' own table, whose `private`
    /// declarations the caller still leaves out).
    pub fn seen_through<'a>(&'a self, target: &str, plain: &'a UnitTable) -> &'a UnitTable {
        self.use_views.get(target).unwrap_or(plain)
    }

    /// #3536: [`UnitTable::unselected_consumed_types`] as a set.
    pub fn unselected_names(&self) -> std::collections::HashSet<String> {
        self.unselected_consumed_types.iter().cloned().collect()
    }

    /// #4270: [`UnitTable::unselected_names`] less the names a selected type of a
    /// user unit took (`imported_from` says whose each name now is): a consumed
    /// `Refusal` is in scope, whatever `bynk` exports under that name.
    pub fn unselected_names_in(
        &self,
        imported_from: &std::collections::HashMap<String, String>,
    ) -> std::collections::HashSet<String> {
        self.unselected_consumed_types
            .iter()
            .filter(|n| {
                imported_from
                    .get(*n)
                    .is_none_or(|owner| is_first_party_name(owner))
            })
            .cloned()
            .collect()
    }

    /// The parts of this table that are **not** a function of the unit's own
    /// files (#3243 S2.3b): everything `phase_symbol_tables` builds from a unit's
    /// own sources is covered by hashing those sources, so a file-check digest
    /// takes only these, which `record_flattened_caps` and
    /// `phase_resolve_derived` fill in from other units.
    ///
    /// Exhaustive on purpose: a new field must be classified here, as own-source
    /// (named `_`) or cross-unit (returned).
    pub(crate) fn cross_unit_facts(&self) -> impl std::fmt::Debug + '_ {
        fn sorted<K: Ord, V>(m: &HashMap<K, V>) -> Vec<(&K, &V)> {
            let mut v: Vec<_> = m.iter().collect();
            v.sort_by(|a, b| a.0.cmp(b.0));
            v
        }
        let UnitTable {
            // Stamped after every unit is checked.
            exec_plan: _,
            // Stamped after the lock is reconciled.
            agent_locks: _,
            kind,
            // Set by `build_unit_table` from the unit's own files.
            test_only: _,
            // Built by `phase_symbol_tables` from the unit's own files.
            types: _,
            fns: _,
            methods: _,
            capabilities: _,
            providers: _,
            services: _,
            agents: _,
            removed_agents: _,
            actors: _,
            exported_capabilities: _,
            events: _,
            assets: _,
            embeds: _,
            consts: _,
            // Filled in from other units.
            flattened_caps,
            consumed_type_aliases,
            unselected_consumed_types,
            unlisted_consumed_types,
            first_party_consumes,
            first_party_whole,
            derived,
            use_views,
            ambiguous_uses,
            use_origin: _,
            // Built by `build_unit_table` from the unit's own files.
            message_codes: _,
            bundle_render_spellings,
        } = self;
        (
            *kind,
            sorted(flattened_caps),
            sorted(consumed_type_aliases),
            unselected_consumed_types,
            unlisted_consumed_types,
            first_party_consumes,
            first_party_whole,
            sorted(derived),
            // A view is a function of the used commons' public surface and of
            // this unit's clauses: its names are what a change to either shows.
            use_views
                .iter()
                .map(|(t, v)| (t, v.types.keys().collect::<std::collections::BTreeSet<_>>()))
                .collect::<Vec<_>>(),
            ambiguous_uses
                .iter()
                .map(|(k, ps)| (k, ps.iter().map(|p| &p.form).collect::<Vec<_>>()))
                .collect::<Vec<_>>(),
            bundle_render_spellings,
        )
    }

    /// #2618: does this unit declare anything `private`?
    pub fn has_private(&self) -> bool {
        self.types.values().any(|d| d.private.is_some())
            || self.fns.values().any(|d| d.private.is_some())
            || self.assets.values().any(|d| d.private.is_some())
            || self.embeds.values().any(|d| d.private.is_some())
            || self.consts.values().any(|d| d.private.is_some())
            || self.methods.values().any(|mt| {
                mt.instance
                    .values()
                    .chain(mt.statics.values())
                    .any(|d| d.private.is_some())
            })
    }

    /// #911: whether this unit declares `messages` blocks, so its table carries the synthetic
    /// `render` over them (`build_unit_table`). That `render` is private to the unit.
    pub fn has_bundle_render(&self) -> bool {
        self.fns
            .get("render")
            .is_some_and(|f| is_synthetic_render(f))
    }

    /// #2618: the table as a unit that `uses` this one sees it — without its
    /// `private` declarations. A private type's methods go with it, public or
    /// not: an importer can neither name the type nor reach a value of it.
    ///
    /// Borrowed when the unit declares nothing private (every unit before
    /// #2618), so an import costs no copy. The unit itself, and its suites,
    /// read the full table instead.
    pub fn importable(&self) -> std::borrow::Cow<'_, UnitTable> {
        if !self.has_private() && !self.has_bundle_render() {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut t = self.clone();
        // #911: a bundle's `render` reads that unit's own message bundles, which no other
        // unit reaches into. An importer's `render` is `bynk.locale`'s.
        if t.has_bundle_render() {
            t.fns.remove("render");
        }
        let private_types: std::collections::HashSet<String> = t
            .types
            .iter()
            .filter(|(_, d)| d.private.is_some())
            .map(|(n, _)| n.clone())
            .collect();
        t.types.retain(|n, _| !private_types.contains(n));
        t.fns.retain(|_, d| d.private.is_none());
        t.assets.retain(|_, d| d.private.is_none());
        t.embeds.retain(|_, d| d.private.is_none());
        t.consts.retain(|_, d| d.private.is_none());
        t.methods.retain(|n, _| !private_types.contains(n));
        for mt in t.methods.values_mut() {
            mt.instance.retain(|_, d| d.private.is_none());
            mt.statics.retain(|_, d| d.private.is_none());
        }
        std::borrow::Cow::Owned(t)
    }

    /// #2618: the declarations this unit makes `private`, each keyed by the
    /// subject an unknown-name diagnostic names it by (`f`, `T`, or a method
    /// as `T.m`), with its kind. A reference from an importing unit that
    /// meets one is `bynk.visibility.private_item`
    /// ([`crate::resolver::rewrite_private_references`]).
    pub fn private_subjects(&self) -> Vec<(String, &'static str)> {
        let mut out: Vec<(String, &'static str)> = Vec::new();
        for (n, d) in &self.types {
            if d.private.is_some() {
                out.push((n.clone(), "type"));
            }
        }
        for (n, d) in &self.fns {
            if d.private.is_some() {
                out.push((n.clone(), "function"));
            }
        }
        for (n, d) in &self.assets {
            if d.private.is_some() {
                out.push((n.clone(), "asset"));
            }
        }
        for (n, d) in &self.embeds {
            if d.private.is_some() {
                out.push((n.clone(), "embed"));
            }
        }
        for (n, d) in &self.consts {
            if d.private.is_some() {
                out.push((n.clone(), "constant"));
            }
        }
        // #911: the bundle's own `render`, which no importer reaches (it names its own diagnostic,
        // `bynk.messages.cross_unit_render`, in `rewrite_private_references`).
        if self.has_bundle_render() {
            out.push(("render".to_string(), MESSAGE_RENDERER));
        }
        for (ty, mt) in &self.methods {
            let type_private = self.types.get(ty).is_some_and(|d| d.private.is_some());
            for (m, d) in mt.instance.iter().chain(mt.statics.iter()) {
                if d.private.is_some() || type_private {
                    out.push((format!("{ty}.{m}"), "method"));
                }
            }
        }
        out
    }
}

/// #911: the [`PrivateImport`](crate::resolver::PrivateImport) kind of a unit's own bundle
/// `render`, which is not a `private` declaration but is private to its unit all the same.
pub const MESSAGE_RENDERER: &str = "message renderer";

/// S4a (#1966): a resolved derived capability: a distinct instance of a
/// platform capability, provided by that platform's own provider bound to this
/// instance's Worker binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedInstance {
    /// The unit providing the base capability (`bynk.cloudflare`).
    pub base_unit: String,
    /// The base capability (`Kv`).
    pub base_cap: String,
    /// The instance's Worker binding name (`KV_SESSIONS`).
    pub binding: String,
    /// Its creation options, each with its literal value, as written
    /// (`[("worker", Str("legacy-billing"))]`, interop I5 #1972; `[("limit",
    /// Int(100)), ("period", Seconds(60))]`, P3 #2342).
    pub options: Vec<(String, OptionValue)>,
    /// The `capability … = …` declaration.
    pub span: bynk_syntax::span::Span,
}

/// Whether `unit.capability` is `bynk.cloudflare.EdgeCache` (L7, #2414),
/// whose instances turn Workers Cache on and have no `env` binding.
pub fn is_edge_cache_base(unit: &str, capability: &str) -> bool {
    unit == crate::firstparty::CLOUDFLARE_UNIT && capability == "EdgeCache"
}

/// Whether `unit.capability` is `bynk.cloudflare.Tcp` (#3518), whose instances reach their
/// destination with `connect()` and so have no `env` binding.
pub fn is_tcp_base(unit: &str, capability: &str) -> bool {
    unit == crate::firstparty::CLOUDFLARE_UNIT && capability == "Tcp"
}

/// The value of one instance option (standard-library P3, #2342).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionValue {
    /// A string literal (`@worker("legacy-billing")`).
    Str(String),
    /// A positive `Int` literal (`@limit(100)`).
    Int(i64),
    /// A `Duration` literal, in whole seconds (`@period(60.seconds)`).
    Seconds(i64),
    /// A list of string literals (`@allowedSenders(["orders@shop.example"])`,
    /// #3302), in source order.
    List(Vec<String>),
    /// The name of a type (`@instances(by: TenantId)`, #4112).
    Type(String),
    /// A `Bool` literal (`@forwardedFor(false)`, #3752).
    Bool(bool),
}

impl DerivedInstance {
    /// The value of string option `name`, if the instance carries it.
    pub fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(o, _)| o == name)
            .and_then(|(_, v)| match v {
                OptionValue::Str(s) => Some(s.as_str()),
                _ => None,
            })
    }

    /// The value of list option `name` (a list of string literals), or empty
    /// when the instance does not carry it.
    pub fn list(&self, name: &str) -> &[String] {
        self.options
            .iter()
            .find(|(o, _)| o == name)
            .and_then(|(_, v)| match v {
                OptionValue::List(items) => Some(items.as_slice()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The value of numeric option `name` (an `Int`, or a `Duration` in
    /// seconds), if the instance carries it.
    /// #3752: a `Bool` option's value (`@forwardedFor(false)`), or `None` when not given.
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.options
            .iter()
            .find(|(o, _)| o == name)
            .and_then(|(_, v)| match v {
                OptionValue::Bool(b) => Some(*b),
                _ => None,
            })
    }

    pub fn number(&self, name: &str) -> Option<i64> {
        self.options
            .iter()
            .find(|(o, _)| o == name)
            .and_then(|(_, v)| match v {
                OptionValue::Int(n) | OptionValue::Seconds(n) => Some(*n),
                OptionValue::Str(_)
                | OptionValue::List(_)
                | OptionValue::Type(_)
                | OptionValue::Bool(_) => None,
            })
    }

    /// Whether this is a `RateLimit` instance (P3, #2342).
    pub fn is_ratelimit(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "RateLimit"
    }

    /// Whether this is an `EdgeCache` instance (L7, #2414).
    pub fn is_edge_cache(&self) -> bool {
        is_edge_cache_base(&self.base_unit, &self.base_cap)
    }

    /// A `RateLimit` instance's `(limit, period in seconds)`, or `None` for
    /// any other kind.
    pub fn rate_limit(&self) -> Option<(i64, i64)> {
        if !self.is_ratelimit() {
            return None;
        }
        Some((
            self.number(crate::firstparty::RATELIMIT_LIMIT_OPTION)?,
            self.number(crate::firstparty::RATELIMIT_PERIOD_OPTION)?,
        ))
    }

    /// The jurisdiction an `R2` instance's bucket (P5, #2323) or a `D1`
    /// instance's database (#3820) is pinned to, or `None` for an unpinned one
    /// or any other kind.
    pub fn jurisdiction(&self) -> Option<&str> {
        (self.is_r2() || self.is_d1())
            .then(|| self.option(crate::firstparty::JURISDICTION_OPTION))
            .flatten()
    }

    /// Whether this is a `D1` instance.
    pub fn is_d1(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "D1"
    }

    /// Whether this is an `R2` instance.
    pub fn is_r2(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "R2"
    }

    /// The Worker a `Service` instance reaches (interop I5, #1972), or `None`
    /// for any other kind.
    pub fn worker(&self) -> Option<&str> {
        (self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "Service")
            .then(|| self.option(crate::firstparty::SERVICE_WORKER_OPTION))
            .flatten()
    }

    /// The Secrets Store a `StoredSecret` instance reads from (#3301), by the
    /// name the account gives it; `None` for any other kind.
    pub fn store(&self) -> Option<&str> {
        self.is_stored_secret()
            .then(|| self.option(crate::firstparty::STORED_SECRET_STORE_OPTION))
            .flatten()
    }

    /// The secret a `StoredSecret` instance reads, by its name in its store;
    /// `None` for any other kind.
    pub fn stored_secret(&self) -> Option<&str> {
        self.is_stored_secret()
            .then(|| self.option(crate::firstparty::STORED_SECRET_SECRET_OPTION))
            .flatten()
    }

    /// The one recipient an `Email` instance pins every message to (`@to`,
    /// #3302); `None` for an unpinned one or any other kind.
    pub fn email_to(&self) -> Option<&str> {
        self.is_email()
            .then(|| self.option(crate::firstparty::EMAIL_TO_OPTION))
            .flatten()
    }

    /// The recipients an `Email` instance may send to (`@allowedRecipients`);
    /// empty for an unrestricted one or any other kind.
    pub fn email_allowed_recipients(&self) -> &[String] {
        self.list(crate::firstparty::EMAIL_ALLOWED_RECIPIENTS_OPTION)
    }

    /// The senders an `Email` instance may send as (`@allowedSenders`); empty
    /// for an unrestricted one or any other kind.
    pub fn email_allowed_senders(&self) -> &[String] {
        self.list(crate::firstparty::EMAIL_ALLOWED_SENDERS_OPTION)
    }

    /// Whether this is a `Postgres` instance (Hyperdrive H1, #3318).
    pub fn is_postgres(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "Postgres"
    }

    /// Whether this is a `MySql` instance (Hyperdrive H5, #3322).
    pub fn is_mysql(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "MySql"
    }

    /// The TLS mode a `MySql` instance's `@tls("…")` names, or `None` when it
    /// carries none (the default, `required`) or is another kind.
    pub fn tls(&self) -> Option<&str> {
        self.is_mysql()
            .then(|| self.option(crate::firstparty::MYSQL_TLS_OPTION))
            .flatten()
    }

    /// Whether this is a `Vectorize` instance (#3479).
    pub fn is_vectorize(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "Vectorize"
    }

    /// A `Vectorize` instance's `@dimensions`; `None` for any other kind.
    pub fn vectorize_dimensions(&self) -> Option<i64> {
        self.is_vectorize()
            .then(|| self.number(crate::firstparty::VECTORIZE_DIMENSIONS_OPTION))
            .flatten()
    }

    /// A `Vectorize` instance's `@metric`; `None` for any other kind.
    pub fn vectorize_metric(&self) -> Option<&str> {
        self.is_vectorize()
            .then(|| self.option(crate::firstparty::VECTORIZE_METRIC_OPTION))
            .flatten()
    }

    /// A `Vectorize` instance's `@indexed` entries as written (`name:type`);
    /// empty when it has none or is another kind.
    pub fn vectorize_indexed(&self) -> &[String] {
        self.list(crate::firstparty::VECTORIZE_INDEXED_OPTION)
    }

    /// Whether this is a `Container` instance (#3477).
    pub fn is_container(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "Container"
    }

    /// A `Container` instance's `@build` directory as written; `None` for any
    /// other kind.
    pub fn container_build(&self) -> Option<&str> {
        self.is_container()
            .then(|| self.option(crate::firstparty::CONTAINER_BUILD_OPTION))
            .flatten()
    }

    /// A `Container` instance's `@port`; `None` for any other kind.
    pub fn container_port(&self) -> Option<i64> {
        self.is_container()
            .then(|| self.number(crate::firstparty::CONTAINER_PORT_OPTION))
            .flatten()
    }

    /// A `Container` instance's `@sleepAfter` in seconds, when it has one.
    pub fn container_sleep_after(&self) -> Option<i64> {
        self.is_container()
            .then(|| self.number(crate::firstparty::CONTAINER_SLEEP_AFTER_OPTION))
            .flatten()
    }

    /// A `Container` instance's `@instanceType`, when it has one.
    pub fn container_instance_type(&self) -> Option<&str> {
        self.is_container()
            .then(|| self.option(crate::firstparty::CONTAINER_INSTANCE_TYPE_OPTION))
            .flatten()
    }

    /// A `Container` instance's `@forward` names; empty when it has none or is
    /// another kind.
    pub fn container_forward(&self) -> &[String] {
        self.list(crate::firstparty::CONTAINER_FORWARD_OPTION)
    }

    /// Whether this is an `Email` instance (#3302).
    pub fn is_email(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "Email"
    }

    /// The AI Search instance an `AiSearch` declaration names (#3480), as
    /// written; `None` for any other kind.
    pub fn ai_search_instance(&self) -> Option<&str> {
        (self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "AiSearch")
            .then(|| self.option(crate::firstparty::AI_SEARCH_INSTANCE_OPTION))
            .flatten()
    }

    /// The client certificate an `MtlsCertificate` declaration names (#3513 A), as
    /// written; `None` for any other kind.
    pub fn mtls_certificate(&self) -> Option<&str> {
        (self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "MtlsCertificate")
            .then(|| self.option(crate::firstparty::MTLS_CERTIFICATE_OPTION))
            .flatten()
    }

    /// Whether this is a `StoredSecret` instance (#3301).
    pub fn is_stored_secret(&self) -> bool {
        self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "StoredSecret"
    }

    /// The queue a `Queue` instance sends to (standard-library P2, #2578), as
    /// written, before `bynk deploy` environment-qualifies it; `None` for any
    /// other kind.
    pub fn queue(&self) -> Option<&str> {
        (self.base_unit == crate::firstparty::CLOUDFLARE_UNIT && self.base_cap == "Queue")
            .then(|| self.option(crate::firstparty::QUEUE_NAME_OPTION))
            .flatten()
    }
}

/// #2887: one `T as Alias` in a `consumes U { … }` list: the type `original`
/// that `target` exports, in scope in the consuming unit only under the alias.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsumedTypeAlias {
    pub target: String,
    pub original: String,
}

/// #291: record each unit's flattened capabilities (`consumes U { Cap }`, from
/// `phase_resolve_consumes`) on its table.
pub fn record_flattened_caps(
    unit_tables: &mut HashMap<String, UnitTable>,
    unit_flattened: &HashMap<String, HashMap<String, String>>,
    unit_type_aliases: &HashMap<String, HashMap<String, ConsumedTypeAlias>>,
) {
    for (name, flattened) in unit_flattened {
        if let Some(t) = unit_tables.get_mut(name) {
            t.flattened_caps = flattened.clone();
        }
    }
    for (name, aliases) in unit_type_aliases {
        if let Some(t) = unit_tables.get_mut(name) {
            t.consumed_type_aliases = aliases.clone();
        }
    }
}

/// #3536: record, on each unit's table, the types of its first-party consumed
/// units that its braces leave out. A bare `consumes bynk` (or one stated bare
/// in any of the unit's files) is the whole-module form and leaves nothing out;
/// a braced list brings in only the names it lists, so every other type of that
/// unit is *unselected*. Types stay resolvable, so that `bynk.consumes.type_not_selected` can
/// report them with a fix rather than as an unknown name, but are neither clash nor ambiguity
/// candidates, and the unit's own declarations win over them.
pub type ConsumeSelections = HashMap<String, Vec<(String, Option<Vec<String>>)>>;

pub fn record_unselected_consumed_types(
    unit_tables: &mut HashMap<String, UnitTable>,
    consumes: &ConsumeSelections,
) {
    type Sets = std::collections::BTreeSet<String>;
    let mut out: HashMap<String, (Sets, Sets)> = HashMap::new();
    let mut consumed: HashMap<String, (Sets, Sets)> = HashMap::new();
    for (unit, clauses) in consumes {
        // target -> Some(listed names) | None for the whole-module form.
        let mut selection: HashMap<&str, Option<std::collections::HashSet<&str>>> = HashMap::new();
        for (target, names) in clauses {
            if !is_first_party_name(target) {
                continue;
            }
            match (names, selection.get_mut(target.as_str())) {
                (None, _) => {
                    selection.insert(target, None);
                }
                (Some(_), Some(None)) => {}
                (Some(names), Some(Some(listed))) => {
                    listed.extend(names.iter().map(String::as_str))
                }
                (Some(names), None) => {
                    selection.insert(target, Some(names.iter().map(String::as_str).collect()));
                }
            }
        }
        for (target, listed) in &selection {
            let (any, whole) = consumed.entry(unit.clone()).or_default();
            any.insert((*target).to_string());
            if listed.is_none() {
                whole.insert((*target).to_string());
            }
        }
        for (target, listed) in selection {
            let (Some(listed), Some(table)) = (listed, unit_tables.get(target)) else {
                continue;
            };
            let unlisted: Vec<&String> = table
                .types
                .keys()
                .filter(|t| !listed.contains(t.as_str()))
                .collect();
            // A listed capability's signatures use types that must keep meaning
            // the standard library's, so a declaration of the unit's own
            // cannot silently take their name.
            let reached = signature_types(table, &listed);
            let entry = out.entry(unit.clone()).or_default();
            entry.0.extend(unlisted.iter().map(|t| (*t).clone()));
            entry.1.extend(
                unlisted
                    .into_iter()
                    .filter(|t| !reached.contains(*t))
                    .cloned(),
            );
        }
    }
    for (unit, (first_party, whole)) in consumed {
        if let Some(t) = unit_tables.get_mut(&unit) {
            t.first_party_consumes = first_party;
            t.first_party_whole = whole;
        }
    }
    for (unit, (unlisted, unselected)) in out {
        if let Some(t) = unit_tables.get_mut(&unit) {
            t.unlisted_consumed_types = unlisted;
            t.unselected_consumed_types = unselected;
        }
    }
}

/// The types of `table` that the signatures of the capabilities `listed`
/// names mention, and that those types' own fields and payloads reach.
fn signature_types(
    table: &UnitTable,
    listed: &std::collections::HashSet<&str>,
) -> std::collections::HashSet<String> {
    fn names(r: &TypeRef, out: &mut Vec<String>) {
        match r {
            TypeRef::Named(id) => out.push(id.name.clone()),
            TypeRef::App { name, args, .. } => {
                out.push(name.name.clone());
                args.iter().for_each(|a| names(a, out));
            }
            TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
                names(a, out);
                names(b, out);
            }
            TypeRef::Option(t, _)
            | TypeRef::Effect(t, _)
            | TypeRef::List(t, _)
            | TypeRef::Set(t, _)
            | TypeRef::Query(t, _)
            | TypeRef::Stream(t, _)
            | TypeRef::Connection(t, _)
            | TypeRef::History(t, _) => names(t, out),
            TypeRef::HttpResult(t, e, _) => {
                names(t, out);
                if let Some(e) = e {
                    names(e, out);
                }
            }
            TypeRef::Fn(params, ret, _) => {
                params.iter().for_each(|p| names(p, out));
                names(ret, out);
            }
            _ => {}
        }
    }
    let mut todo: Vec<String> = Vec::new();
    for cap in table
        .capabilities
        .values()
        .filter(|c| listed.contains(c.name.name.as_str()))
    {
        for op in &cap.ops {
            op.params.iter().for_each(|p| names(&p.type_ref, &mut todo));
            names(&op.return_type, &mut todo);
        }
    }
    let mut seen = std::collections::HashSet::new();
    while let Some(n) = todo.pop() {
        if !seen.insert(n.clone()) {
            continue;
        }
        match table.types.get(&n).map(|t| &t.body) {
            Some(TypeBody::Record(r)) => {
                r.fields.iter().for_each(|f| names(&f.type_ref, &mut todo))
            }
            Some(TypeBody::Sum(s)) => s
                .variants
                .iter()
                .flat_map(|v| &v.payload)
                .for_each(|p| names(&p.type_ref, &mut todo)),
            _ => {}
        }
    }
    seen
}

/// #5349 (ADR 0057, amended): the definition sites of a first-party item's members: its
/// methods, a record's fields, a capability's operations. They go into the side table only, so a
/// reference to one can open its source; none of them is a symbol rename, references or
/// workspace-symbol can reach.
fn add_first_party_member_sites(
    builder: &mut IndexBuilder,
    unit: &str,
    path: &std::path::Path,
    item: &CommonsItem,
) {
    let mut site = |kind: SymbolKind, name: String, id: &Ident| {
        let at = SiteRef {
            path: path.to_path_buf(),
            span: id.span,
        };
        builder.add_first_party_site(unit, kind, &name, at);
    };
    match item {
        CommonsItem::Fn(f) if matches!(f.name, FnName::Method { .. }) => {
            site(SymbolKind::Method, f.name.display(), f.name.ident());
        }
        CommonsItem::Type(t) => {
            if let TypeBody::Record(r) = &t.body {
                for field in &r.fields {
                    let name = format!("{}.{}", t.name.name, field.name.name);
                    site(SymbolKind::Field, name, &field.name);
                }
            }
        }
        CommonsItem::Event(e) => {
            for field in &e.body.fields {
                let name = format!("{}.{}", e.name.name, field.name.name);
                site(SymbolKind::Field, name, &field.name);
            }
        }
        CommonsItem::Capability(c) => {
            for op in &c.ops {
                let name = format!("{}.{}", c.name.name, op.name.name);
                site(SymbolKind::CapabilityOp, name, &op.name);
            }
        }
        _ => {}
    }
}

/// Whether a unit name is under the reserved `bynk` root: the toolchain's own.
pub(crate) fn is_first_party_name(unit: &str) -> bool {
    unit == "bynk" || unit.starts_with("bynk.")
}

/// #3927: every static `of` declared on a refined or opaque type outside the toolchain's own
/// units. `T.of` is the type's checked constructor, and a codec decodes a `T` through it, so a
/// declared `of` would replace the refinement check with whatever the function does. Only a
/// first-party type, such as `bynk.html`'s `Href`, may declare its own. `type_of` finds a type
/// declared anywhere in the unit.
pub(crate) fn own_of_refusals<'a>(
    unit: &str,
    items: impl IntoIterator<Item = &'a CommonsItem>,
    type_of: &dyn Fn(&str) -> Option<&'a TypeDecl>,
) -> Vec<CompileError> {
    if is_first_party_name(unit) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for item in items {
        let CommonsItem::Fn(f) = item else { continue };
        let FnName::Method {
            type_name,
            method_name,
        } = &f.name
        else {
            continue;
        };
        let refined = type_of(&type_name.name).is_some_and(|d| {
            matches!(
                d.body,
                TypeBody::Refined { .. }
                    | TypeBody::RefinedCollection { .. }
                    | TypeBody::Opaque { .. }
            )
        });
        if f.has_self || method_name.name != "of" || !refined {
            continue;
        }
        let ty = &type_name.name;
        out.push(
            CompileError::new(
                "bynk.types.refined_own_of",
                method_name.span,
                format!("`{ty}.of` is `{ty}`'s checked constructor, so it cannot be declared"),
            )
            .with_note(format!(
                "`{ty}.of(value)` checks the type's refinement, and a codec decodes a `{ty}` through it; name this function otherwise, such as `{ty}.parse`"
            )),
        );
    }
    out
}

/// #696: each table-construction diagnostic is attributed to the project-relative
/// `identity_path` of the file whose item produced it. Every error-producing loop
/// below iterates `for &i in indices`, so it shadows a local `errors` vec and
/// drains it into `out`, tagged with `parsed[i].identity_path()`, at the end of each
/// file's pass — leaving the many inner `errors.push(…)` sites untouched.
pub fn build_unit_table(
    _name: &str,
    kind: UnitKind,
    indices: &[usize],
    parsed: &[ParsedFile],
    out: &mut Vec<(PathBuf, CompileError)>,
) -> UnitTable {
    let test_only = indices
        .iter()
        .any(|&i| matches!(parsed[i].unit(), SourceUnit::Commons(c) if c.test_only));
    let mut table = UnitTable {
        kind: Some(kind),
        test_only,
        ..UnitTable::default()
    };
    for &i in indices {
        let mut errors: Vec<CompileError> = Vec::new();
        table
            .removed_agents
            .extend(parsed[i].removed_agents().iter().cloned());
        for item in parsed[i].items() {
            // Events track, slice 0 (spine #936): an `event` registers into
            // `types` exactly like a `type` (via `EventDecl::as_type_decl`,
            // so name-conflict detection against ordinary types is a single
            // check regardless of declaration order within the file) and
            // additionally into `events`, the separate "is this specifically
            // an event" table.
            if let CommonsItem::Event(e) = item
                && kind != UnitKind::Context
            {
                errors.push(CompileError::new(
                    "bynk.event.outside_context",
                    e.span,
                    "`event` declarations are only allowed inside a context",
                ));
                continue;
            }
            let as_type: Option<(&Ident, TypeDecl, bool)> = match item {
                CommonsItem::Type(t) => Some((&t.name, t.clone(), false)),
                CommonsItem::Event(e) => Some((&e.name, e.as_type_decl(), true)),
                _ => None,
            };
            if let Some((name, decl, is_event)) = as_type {
                if let Some(prev) = table.types.get(&name.name) {
                    errors.push(crate::prelude_record::duplicate_error(name, prev));
                } else if crate::prelude_record::is_reserved(&decl) {
                    // #4192: `MapEntry[A, B]` is the prelude record, already declared.
                    errors.push(crate::prelude_record::reserved_error(name));
                } else {
                    table.methods.entry(name.name.clone()).or_default();
                    if is_event {
                        let CommonsItem::Event(e) = item else {
                            unreachable!("is_event only set for CommonsItem::Event")
                        };
                        table.events.insert(name.name.clone(), e.clone());
                    }
                    table.types.insert(name.name.clone(), Arc::new(decl));
                }
            }
        }
        out.extend(errors.into_iter().map(|e| (parsed[i].identity_path(), e)));
    }
    // v0.15: collect the names a context exports as capabilities.
    // v0.17: adapters export capabilities too.
    for &i in indices {
        {
            for clause in parsed[i].exports() {
                if matches!(clause.kind, ExportKind::Capability) {
                    for n in clause.names.iter().map(|e| &e.name) {
                        table.exported_capabilities.insert(n.name.clone());
                    }
                }
            }
        }
    }
    // v0.5: collect capabilities, providers, services, agents.
    for &i in indices {
        let mut errors: Vec<CompileError> = Vec::new();
        for item in parsed[i].items() {
            match item {
                CommonsItem::Capability(c) => {
                    if kind != UnitKind::Context && kind != UnitKind::Adapter {
                        errors.push(CompileError::new(
                            "bynk.capability.outside_context",
                            c.span,
                            "`capability` declarations are only allowed inside a context or adapter",
                        ));
                        continue;
                    }
                    if let Some(prev) = table.capabilities.get(&c.name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_capability",
                                c.name.span,
                                format!("capability `{}` is already declared", c.name.name),
                            )
                            .with_label(prev.name.span, "previously declared here"),
                        );
                    } else {
                        table.capabilities.insert(c.name.name.clone(), c.clone());
                    }
                }
                CommonsItem::Provider(p) => {
                    match kind {
                        UnitKind::Context => {
                            // v0.17: a bodiless (external) provider is only legal
                            // inside an adapter.
                            if p.external {
                                errors.push(CompileError::new(
                                    "bynk.context.external_provider",
                                    p.span,
                                    "an external (bodiless) provider is only allowed inside an `adapter` — a context provider must have a Bynk body",
                                ));
                                continue;
                            }
                        }
                        UnitKind::Adapter => {
                            // v0.17: an adapter provider must be external — its
                            // implementation comes from the binding.
                            if !p.external {
                                errors.push(CompileError::new(
                                    "bynk.adapter.provider_has_body",
                                    p.span,
                                    "a provider inside an `adapter` must be external (no body) — its implementation is supplied by the binding",
                                ));
                                continue;
                            }
                        }
                        // The parser rejects `provides` anywhere else
                        // (`bynk.provider.outside_context`) before a symbol
                        // table is built (#1662).
                        _ => continue,
                    }
                    if let Some(prev) = table.providers.get(&p.capability.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_provider",
                                p.span,
                                format!(
                                    "capability `{}` already has a provider in this context",
                                    p.capability.name
                                ),
                            )
                            .with_label(prev.span, "previously provided here"),
                        );
                    } else {
                        table.providers.insert(p.capability.name.clone(), p.clone());
                    }
                }
                CommonsItem::Service(s) => {
                    if kind == UnitKind::Adapter {
                        errors.push(CompileError::new(
                            "bynk.adapter.disallowed_item",
                            s.span,
                            "an `adapter` may not declare a `service` — adapters contain only capabilities, boundary types, external providers, and helpers",
                        ));
                        continue;
                    }
                    // An adapter's is rejected just above
                    // (`bynk.adapter.disallowed_item`), and the parser rejects
                    // a `service` in a commons (`bynk.service.outside_context`)
                    // before a symbol table is built, so only a context reaches
                    // here (#1662).
                    if kind != UnitKind::Context {
                        continue;
                    }
                    if let Some(prev) = table.services.get(&s.name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_service",
                                s.name.span,
                                format!("service `{}` is already declared", s.name.name),
                            )
                            .with_label(prev.name.span, "previously declared here"),
                        );
                    } else {
                        table.services.insert(s.name.name.clone(), s.clone());
                    }
                }
                CommonsItem::Agent(a) => {
                    if kind == UnitKind::Adapter {
                        errors.push(CompileError::new(
                            "bynk.adapter.disallowed_item",
                            a.span,
                            "an `adapter` may not declare an `agent` — adapters contain only capabilities, boundary types, external providers, and helpers",
                        ));
                        continue;
                    }
                    // An adapter's is rejected just above
                    // (`bynk.adapter.disallowed_item`), and the parser rejects
                    // an `agent` in a commons (`bynk.agent.outside_context`)
                    // before a symbol table is built, so only a context reaches
                    // here (#1662).
                    if kind != UnitKind::Context {
                        continue;
                    }
                    if let Some(prev) = table.agents.get(&a.name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_agent",
                                a.name.span,
                                format!("agent `{}` is already declared", a.name.name),
                            )
                            .with_label(prev.name.span, "previously declared here"),
                        );
                    } else {
                        table
                            .agents
                            .insert(a.name.name.clone(), Arc::new(a.clone()));
                    }
                }
                CommonsItem::Actor(a) => {
                    if kind == UnitKind::Adapter {
                        errors.push(CompileError::new(
                            "bynk.adapter.disallowed_item",
                            a.span,
                            "an `adapter` may not declare an `actor` — adapters contain only capabilities, boundary types, external providers, and helpers",
                        ));
                        continue;
                    }
                    if let Some(prev) = table.actors.get(&a.name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_actor",
                                a.name.span,
                                format!("actor `{}` is already declared", a.name.name),
                            )
                            .with_label(prev.name.span, "previously declared here"),
                        );
                    } else {
                        table.actors.insert(a.name.name.clone(), a.clone());
                    }
                }
                _ => {}
            }
        }
        out.extend(errors.into_iter().map(|e| (parsed[i].identity_path(), e)));
    }
    for &i in indices {
        let mut errors: Vec<CompileError> = Vec::new();
        for item in parsed[i].items() {
            let CommonsItem::Fn(f) = item else { continue };
            match &f.name {
                FnName::Free(id) => {
                    if let Some(prev) = table.fns.get(&id.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_fn",
                                id.span,
                                format!("function `{}` is already declared", id.name),
                            )
                            .with_label(prev.name.ident().span, "previously declared here"),
                        );
                    } else if let Some(prev) = table.types.get(&id.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.name_conflict",
                                id.span,
                                format!(
                                    "function `{}` conflicts with a type of the same name",
                                    id.name
                                ),
                            )
                            .with_label(prev.name.span, "type declared here"),
                        );
                    } else {
                        table.fns.insert(id.name.clone(), Arc::new(f.clone()));
                    }
                }
                FnName::Method {
                    type_name,
                    method_name,
                } => {
                    if !table.types.contains_key(&type_name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.method_unknown_type",
                                type_name.span,
                                format!(
                                    "method `{}.{}` attached to an unknown type `{}`",
                                    type_name.name, method_name.name, type_name.name
                                ),
                            )
                            .with_note(
                                "methods can only be declared on types defined in the same commons or context (across all of its files)",
                            ),
                        );
                        continue;
                    }
                    let mt = table.methods.entry(type_name.name.clone()).or_default();
                    let bucket = if f.has_self {
                        &mut mt.instance
                    } else {
                        &mut mt.statics
                    };
                    if let Some(prev) = bucket.get(&method_name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_method",
                                method_name.span,
                                format!(
                                    "method `{}.{}` is already declared",
                                    type_name.name, method_name.name
                                ),
                            )
                            .with_label(prev.name.ident().span, "previously declared here"),
                        );
                    } else {
                        bucket.insert(method_name.name.clone(), Arc::new(f.clone()));
                    }
                }
            }
        }
        out.extend(errors.into_iter().map(|e| (parsed[i].identity_path(), e)));
    }
    // #1883, slice 1a: `asset` declarations. After the function pass, so an
    // asset that shares a function's or type's name is reported whichever
    // was declared first: an asset is a value, in the same namespace as a
    // free function, and a type name in expression position is an error.
    for &i in indices {
        let mut errors: Vec<CompileError> = Vec::new();
        for item in parsed[i].items() {
            let CommonsItem::Asset(a) = item else {
                continue;
            };
            if !matches!(kind, UnitKind::Context | UnitKind::Commons) {
                errors.push(
                    CompileError::new(
                        "bynk.asset.outside_context_or_commons",
                        a.span,
                        "`asset` declarations are only allowed inside a context or a commons",
                    )
                    .with_note(
                        "an asset ships with the Worker of each context that declares it or `uses` a commons that does",
                    ),
                );
                continue;
            }
            errors.extend(crate::assets::at_path_error(a));
            if let Some(err) = crate::assets::path_errors(a) {
                errors.push(err);
                // Still registered below: the declaration is otherwise
                // well-formed, so its uses should not also report
                // `unknown_name`.
            }
            let key = &a.name.name;
            match crate::assets::name_error(
                a,
                table.assets.get(key).map(|p| &p.name),
                table.fns.get(key).map(|f| f.name.ident()),
                table.types.get(key).map(|t| &t.name),
            ) {
                Some(err) => errors.push(err),
                None => {
                    table.assets.insert(key.clone(), a.clone());
                }
            }
        }
        out.extend(errors.into_iter().map(|e| (parsed[i].identity_path(), e)));
    }
    // #2387, slice 1: `embed` declarations, after the asset pass so an embed
    // that shares an asset's, function's or type's name is reported on the
    // embed whichever was declared first: an embed is a value, in the same
    // namespace as a free function.
    for &i in indices {
        let mut errors: Vec<CompileError> = Vec::new();
        for item in parsed[i].items() {
            let CommonsItem::Embed(e) = item else {
                continue;
            };
            if !matches!(kind, UnitKind::Context | UnitKind::Commons) {
                errors.push(crate::embeds::placement_error(e));
                continue;
            }
            if let Some(err) = crate::embeds::path_errors(e) {
                errors.push(err);
                // Still registered below, as for an asset: the declaration is
                // otherwise well-formed, so its uses should not also report
                // `unknown_name`.
            }
            let key = &e.name.name;
            match crate::embeds::name_error(
                e,
                table.embeds.get(key).map(|p| &p.name),
                table.assets.get(key).map(|a| &a.name),
                table.fns.get(key).map(|f| f.name.ident()),
                table.types.get(key).map(|t| &t.name),
            ) {
                Some(err) => errors.push(err),
                None => {
                    table.embeds.insert(key.clone(), e.clone());
                }
            }
        }
        out.extend(errors.into_iter().map(|e| (parsed[i].identity_path(), e)));
    }
    // #2617: `const` declarations, after the embed pass, by the same rule: a
    // constant is a value, in the same namespace as a free function.
    for &i in indices {
        let mut errors: Vec<CompileError> = Vec::new();
        for item in parsed[i].items() {
            let CommonsItem::Const(c) = item else {
                continue;
            };
            if !matches!(kind, UnitKind::Context | UnitKind::Commons) {
                errors.push(crate::consts::placement_error(c));
                continue;
            }
            let key = &c.name.name;
            match crate::consts::name_error(
                c,
                table.consts.get(key).map(|p| &p.name),
                table.embeds.get(key).map(|p| &p.name),
                table.assets.get(key).map(|a| &a.name),
                table.fns.get(key).map(|f| f.name.ident()),
                table.types.get(key).map(|t| &t.name),
            )
            .or_else(|| crate::consts::builtin_name_error(c))
            {
                Some(err) => errors.push(err),
                None => {
                    table.consts.insert(key.clone(), c.clone());
                }
            }
        }
        out.extend(errors.into_iter().map(|e| (parsed[i].identity_path(), e)));
    }
    // #1925: a service, agent or provider shares one namespace with the
    // unit's functions, assets, types and events (and with each other) — they
    // are all one scope of the emitted TypeScript module, so a shared name
    // would be declared twice. After every other pass, so each table is
    // complete whatever the file and declaration order; reported at the
    // service, agent or provider, the later kinds in this order. An external
    // (bodiless) provider emits no declaration, so it takes no name.
    let mut providers_seen: HashMap<&str, Span> = HashMap::new();
    for &i in indices {
        let mut errors: Vec<CompileError> = Vec::new();
        for item in parsed[i].items() {
            // Only the declaration registered: a duplicate has already
            // reported `duplicate_service` / `duplicate_agent` /
            // `duplicate_provider`.
            let (what, name) = match item {
                CommonsItem::Service(s)
                    if table.services.get(&s.name.name).map(|p| p.name.span)
                        == Some(s.name.span) =>
                {
                    (ValueKind::Service, &s.name)
                }
                CommonsItem::Agent(a)
                    if table.agents.get(&a.name.name).map(|p| p.name.span) == Some(a.name.span) =>
                {
                    (ValueKind::Agent, &a.name)
                }
                CommonsItem::Provider(p)
                    if !p.external
                        && table.providers.get(&p.capability.name).map(|q| q.span)
                            == Some(p.span) =>
                {
                    (ValueKind::Provider, &p.provider_name)
                }
                _ => continue,
            };
            // Provider against provider only. A provider meets a service or
            // agent through their tables whichever comes first, so the pair
            // is reported once, at the provider.
            let earlier_provider = (what == ValueKind::Provider)
                .then(|| providers_seen.get(name.name.as_str()).copied())
                .flatten();
            if let Some(err) = value_namespace_error(&table, what, name, earlier_provider) {
                errors.push(err);
            }
            if what == ValueKind::Provider {
                providers_seen.entry(&name.name).or_insert(name.span);
            }
        }
        out.extend(errors.into_iter().map(|e| (parsed[i].identity_path(), e)));
    }
    // message-bundles slice 1 (#859): a commons declaring at least one
    // `messages` block also gets a synthetic `render(tag: LocaleTag, msg:
    // Message) -> String` in its own local function table — not just emitted
    // TS. Without this, a Bynk-source `render(...)` call has no local
    // declaration to resolve to and silently falls through to `bynk.locale`'s
    // *imported* `render` (same signature, wrong — bundle-free — behaviour):
    // resolution would "type-check" while quietly calling the wrong function.
    // Registering it here, in the same local `table.fns` a real `CommonsItem::Fn`
    // would populate, makes ordinary lexical precedence (local beats
    // `uses`-imported, `compose_unit_symbols`) and call-site type-checking
    // (`fns.get(name)`, never touching `.body`) work with no changes anywhere
    // else. The body is a placeholder — nothing ever type-checks it, since
    // body-checking walks `commons.items` (real AST items) directly, and this
    // entry is never added there.
    if kind == UnitKind::Commons
        && let Some(m) = indices.iter().find_map(|&i| {
            parsed[i].items().iter().find_map(|item| match item {
                CommonsItem::Messages(m) => Some(m),
                _ => None,
            })
        })
    {
        if let Some(prev) = table.fns.get("render") {
            out.push((
                parsed[indices[0]].identity_path(),
                CompileError::new(
                    "bynk.resolve.duplicate_fn",
                    m.span,
                    "function `render` is already declared",
                )
                .with_label(prev.name.ident().span, "previously declared here")
                .with_note(
                    "a `messages` block in this commons implicitly declares its own \
                     `render(tag, msg) -> String` — name it something else",
                ),
            ));
        } else {
            let render = Arc::new(synthetic_render_fn());
            table.fns.insert("render".to_string(), render);
        }
        table.message_codes = reference_message_codes(indices, parsed);
    }
    table
}

/// #1925: what `name` is in `table`'s own value namespace — its kind, as a
/// diagnostic names it, and its declaration's name span — or `None` when the
/// unit declares no value of that name. The predicate both compositions use
/// to let a local declaration of any kind shadow a `uses`-imported function or
/// asset (`project_model::compose_unit_symbols`,
/// `assets::compose_unit_assets`), as the emitted module does.
pub fn local_value_kind(table: &UnitTable, name: &str) -> Option<(&'static str, Span)> {
    if let Some(f) = table.fns.get(name) {
        Some(("function", f.name.ident().span))
    } else if let Some(a) = table.assets.get(name) {
        Some(("asset", a.name.span))
    } else if let Some(e) = table.embeds.get(name) {
        Some(("embed", e.name.span))
    } else if let Some(c) = table.consts.get(name) {
        Some(("constant", c.name.span))
    } else if let Some(e) = table.events.get(name) {
        Some(("event", e.name.span))
    } else if let Some(t) = table.types.get(name) {
        Some(("type", t.name.span))
    } else if let Some(s) = table.services.get(name) {
        Some(("service", s.name.span))
    } else if let Some(a) = table.agents.get(name) {
        Some(("agent", a.name.span))
    } else {
        table
            .providers
            .values()
            .find(|p| !p.external && p.provider_name.name == name)
            .map(|p| ("provider", p.provider_name.span))
    }
}

/// #1925: the kinds [`value_namespace_error`] checks, in the order the
/// conflict pass meets them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    Service,
    Agent,
    Provider,
}

/// #1925: `bynk.resolve.name_conflict` for a service, agent or provider
/// (`what`) whose `name` the unit also gives a function, an asset, a type or
/// event, or a kind `what` follows in the pass: an agent conflicts with a
/// service, a provider with a service, an agent or `earlier_provider`. `None`
/// when the name is free.
fn value_namespace_error(
    table: &UnitTable,
    what: ValueKind,
    name: &Ident,
    earlier_provider: Option<Span>,
) -> Option<CompileError> {
    let key = &name.name;
    let services = || table.services.get(key).map(|s| s.name.span);
    let agents = || table.agents.get(key).map(|a| a.name.span);
    let (other, prev) = if let Some(f) = table.fns.get(key) {
        ("function", f.name.ident().span)
    } else if let Some(a) = table.assets.get(key) {
        ("asset", a.name.span)
    } else if let Some(e) = table.embeds.get(key) {
        ("embed", e.name.span)
    } else if let Some(c) = table.consts.get(key) {
        ("constant", c.name.span)
    } else if let Some(e) = table.events.get(key) {
        ("event", e.name.span)
    } else if let Some(t) = table.types.get(key) {
        ("type", t.name.span)
    } else if let Some(span) = (what != ValueKind::Service).then(services).flatten() {
        ("service", span)
    } else if let Some(span) = (what == ValueKind::Provider).then(agents).flatten() {
        ("agent", span)
    } else {
        ("provider", earlier_provider?)
    };
    let what = match what {
        ValueKind::Service => "service",
        ValueKind::Agent => "agent",
        ValueKind::Provider => "provider",
    };
    let other_article = if matches!(other, "asset" | "embed" | "event" | "agent") {
        "an"
    } else {
        "a"
    };
    Some(
        CompileError::new(
            "bynk.resolve.name_conflict",
            name.span,
            format!("{what} `{key}` conflicts with {other_article} {other} of the same name"),
        )
        .with_label(prev, format!("{other} declared here"))
        .with_note(
            "a unit's services, agents, providers, functions, assets, embeds, constants, types and events share one namespace",
        ),
    )
}

/// The synthetic `FnDecl` [`build_unit_table`] registers for a messages-bearing
/// commons. Its body is never checked (see the call site's comment) — it
/// exists only so `Param`/`TypeRef`/`FnDecl` construction has somewhere to put
/// a syntactically valid placeholder.
fn synthetic_render_fn() -> FnDecl {
    let span = Span::default();
    FnDecl {
        type_params: Vec::new(),
        name: FnName::Free(Ident {
            name: "render".to_string(),
            span,
        }),
        params: vec![
            Param {
                name: Ident {
                    name: "tag".to_string(),
                    span,
                },
                type_ref: TypeRef::Named(Ident {
                    name: "LocaleTag".to_string(),
                    span,
                }),
                span,
            },
            Param {
                name: Ident {
                    name: "msg".to_string(),
                    span,
                },
                type_ref: TypeRef::Named(Ident {
                    name: "Message".to_string(),
                    span,
                }),
                span,
            },
        ],
        return_type: TypeRef::Base(BaseType::String, span),
        given: Vec::new(),
        where_bounds: Vec::new(),
        requires: Vec::new(),
        ensures: Vec::new(),
        body: Block {
            statements: Vec::new(),
            tail: Box::new(Expr {
                id: ExprId::SYNTHETIC,
                kind: ExprKind::StrLit(String::new(), None),
                span,
            }),
            span,
            tail_leading_comments: Vec::new(),
            implicit_tail: false,
        },
        has_self: false,
        documentation: None,
        span,
        trivia: Trivia::default(),
        private: None,
    }
}

/// #911: what the checker needs to know about message bundles for one unit's bodies.
#[derive(Clone, Default)]
pub struct MessageScope {
    /// The codes of the unit's own `@reference` block ([`UnitTable::message_codes`]): what a
    /// literal `message("code")` is checked against. `None` where there is no bundle.
    pub codes: Option<Arc<std::collections::BTreeSet<String>>>,
    /// Where `bynk.locale`'s `message` is declared, which identifies a call to it however the unit
    /// spells the import (`Locale.message`, `message as msg`).
    pub locale_message: Option<Span>,
    /// Likewise `bynk.locale`'s `render`.
    pub locale_render: Option<Span>,
    /// The units this unit `uses` that declare a message bundle, whose `render` it does not get.
    pub bundle_units: Vec<String>,
}

/// #911: the [`MessageScope`] of unit `name`, which `uses` the units `uses`, given each unit's table.
pub fn message_scope<'a>(
    name: &str,
    uses: &[String],
    table_of: impl Fn(&str) -> Option<&'a UnitTable>,
) -> MessageScope {
    let locale = table_of("bynk.locale");
    MessageScope {
        codes: table_of(name).and_then(|t| t.message_codes.clone()),
        locale_message: locale.and_then(|t| t.fns.get("message")).map(|f| f.span),
        locale_render: locale.and_then(|t| t.fns.get("render")).map(|f| f.span),
        bundle_units: uses
            .iter()
            .filter(|u| table_of(u).is_some_and(UnitTable::has_bundle_render))
            .cloned()
            .collect(),
    }
}

/// #911: the codes of a unit's `@reference` message block, across its files: what a literal
/// `message("code")` in the unit (or one of its suites) may name. `None` when the unit declares no
/// reference block (`bynk.messages.missing_reference` is its own error).
fn reference_message_codes(
    indices: &[usize],
    parsed: &[ParsedFile],
) -> Option<Arc<std::collections::BTreeSet<String>>> {
    let blocks: Vec<&bynk_syntax::ast::MessagesDecl> = indices
        .iter()
        .flat_map(|&i| parsed[i].items().iter())
        .filter_map(|item| match item {
            CommonsItem::Messages(b)
                if b.annotations.iter().any(|a| a.name.name == "reference") =>
            {
                Some(b)
            }
            _ => None,
        })
        .collect();
    (!blocks.is_empty()).then(|| {
        Arc::new(
            blocks
                .iter()
                .flat_map(|b| b.entries.iter().map(|e| e.code.clone()))
                .collect(),
        )
    })
}

/// #1824: whether `f` is the synthetic `render` [`build_unit_table`] registers
/// for a messages-bearing commons. It stands in for `bynk.locale`'s `render`,
/// and its `LocaleTag`/`Message` mean `bynk.locale`'s, whatever the commons
/// itself declares under those names: the emitted bundle names the stdlib
/// types (#1697).
pub fn is_synthetic_render(f: &FnDecl) -> bool {
    matches!(&f.name, FnName::Free(n) if n.name == "render")
        && f.span == Span::default()
        && f.body.tail.id == ExprId::SYNTHETIC
}

/// For each name declared in the unit (type, fn, method, agent), record which
/// source file declared it. Used by the emitter to render relative imports.
#[derive(Clone)]
pub struct FileDeclIndex {
    pub types: HashMap<String, PathBuf>,
    pub fns: HashMap<String, PathBuf>,
    pub methods: HashMap<String, HashMap<String, PathBuf>>,
    /// #1820: an agent's declaring file. A sibling file that constructs it
    /// calls its factory, `__make<Agent>`, which that file exports.
    pub agents: HashMap<String, PathBuf>,
    /// #1820: a capability's declaring file. A sibling file names the
    /// capability's interface in a handler's `deps` and a provider's
    /// `implements`, so it imports the type from there.
    pub capabilities: HashMap<String, PathBuf>,
}

/// **Tree-relative, deliberately.** This is an *emit* structure, not an index:
/// `record_name_ref` compares these paths against `ctx.source_path`
/// (`emitter.rs`), which is the file's `include`-root-relative path. Keying it
/// by `identity_path` (ADR 0198) makes `path != &ctx.source_path` always true
/// for a split project, so a name declared in the *same* file is emitted as a
/// sibling import of itself — the module then cannot load, and a workers
/// runtime test hangs rather than fails. See ADR 0201 (E).
pub fn build_file_decl_index(indices: &[usize], parsed: &[ParsedFile]) -> FileDeclIndex {
    let mut idx = FileDeclIndex {
        types: HashMap::new(),
        fns: HashMap::new(),
        methods: HashMap::new(),
        agents: HashMap::new(),
        capabilities: HashMap::new(),
    };
    for &i in indices {
        let path = parsed[i].source_path();
        for item in parsed[i].items() {
            match item {
                CommonsItem::Type(t) => {
                    idx.types
                        .entry(t.name.name.clone())
                        .or_insert_with(|| path.clone());
                }
                // Events track, slice 0 (spine #936): an `event` name shares
                // the `types` file index — it registers into the same
                // `types` symbol table as an ordinary `type` everywhere else
                // in this module.
                CommonsItem::Event(e) => {
                    idx.types
                        .entry(e.name.name.clone())
                        .or_insert_with(|| path.clone());
                }
                CommonsItem::Fn(f) => match &f.name {
                    FnName::Free(id) => {
                        idx.fns
                            .entry(id.name.clone())
                            .or_insert_with(|| path.clone());
                    }
                    FnName::Method {
                        type_name,
                        method_name,
                    } => {
                        idx.methods
                            .entry(type_name.name.clone())
                            .or_default()
                            .entry(method_name.name.clone())
                            .or_insert_with(|| path.clone());
                    }
                },
                CommonsItem::Agent(a) => {
                    idx.agents
                        .entry(a.name.name.clone())
                        .or_insert_with(|| path.clone());
                }
                CommonsItem::Capability(c) => {
                    idx.capabilities
                        .entry(c.name.name.clone())
                        .or_insert_with(|| path.clone());
                }
                CommonsItem::Provider(_)
                | CommonsItem::Service(_)
                | CommonsItem::Actor(_)
                // `messages` bundles aren't cross-file-imported by name in
                // slice 1 (no multi-file bundle merge yet).
                | CommonsItem::Messages(_) => {}
                // #1883, slice 1b: an asset is an exported constant of its
                // file, in the function namespace, so a sibling file or a
                // `uses`-ing unit imports it the way it imports a function.
                CommonsItem::Asset(a) => {
                    idx.fns
                        .entry(a.name.name.clone())
                        .or_insert_with(|| path.clone());
                }
                // #2387, slice 2: an embed is an exported constant of its
                // file, in the function namespace, imported like an asset.
                CommonsItem::Embed(e) => {
                    idx.fns
                        .entry(e.name.name.clone())
                        .or_insert_with(|| path.clone());
                }
                // #2617: a constant is an exported function of its file, in the
                // function namespace, imported like an embed.
                CommonsItem::Const(c) => {
                    idx.fns
                        .entry(c.name.name.clone())
                        .or_insert_with(|| path.clone());
                }
            }
        }
    }
    idx
}

/// #696: returns the `parsed` index of the owning file alongside the `uses`
/// clause span, so the caller can attribute the diagnostic to that file.
pub fn uses_span_of(
    parsed: &[ParsedFile],
    indices: &[usize],
    target: &str,
) -> Option<(usize, Span)> {
    for &i in indices {
        for u in parsed[i].uses() {
            if u.target.joined() == target {
                return Some((i, u.span));
            }
        }
    }
    None
}

/// #4618: the types `table`'s service signatures name, directly or through its own types, that it
/// takes from a first-party unit it consumes (`consumes bynk { CloseInfo, Cookie }`), with what
/// they reach, added to `types`. A caller reads a signature in `types`, and those units' names
/// are in neither the unit's own types nor its `uses` commons', so without them a service
/// returning `CloseInfo` read as returning nothing, and one returning a record with a `Cookie`
/// field held `Cookie` unresolved.
///
/// Only the first-party units the table records as consumed are read
/// ([`UnitTable::first_party_consumes`], in name order; a `system` harness holds only its
/// participants for its target's entry of the `consumes` map, #2832), so a name two of them declare
/// is taken from the one the unit consumed. A type renamed with `consumes U { T as A }` is filed
/// under its alias. A name an adapter type reaches that the unit binds to another declaration (its
/// own `SameSite` beside `Cookie`'s) is filed under a qualified key, `bynk__SameSite`, and the
/// reference renamed, as for a consumed context's types (#2087). Both sides of a call hash the
/// contract from this one table. Each type added is recorded in `owners` under its adapter.
fn add_adapter_signature_types(
    table: &UnitTable,
    unit_tables: &HashMap<String, UnitTable>,
    types: &mut HashMap<String, Arc<TypeDecl>>,
    owners: &mut HashMap<String, String>,
) {
    let adapters: Vec<(&String, &UnitTable)> = table
        .first_party_consumes
        .iter()
        .filter_map(|u| Some((u, unit_tables.get(u)?)))
        .collect();
    if adapters.is_empty() {
        return;
    }
    let no_vars = std::collections::HashSet::new();
    let mut queue: Vec<String> = Vec::new();
    let mut names: Vec<_> = table.services.iter().collect();
    names.sort_by_key(|(n, _)| n.as_str());
    for (sname, sdecl) in names {
        let Some(svc) = resolver::cross_context_service_for(sname, sdecl) else {
            continue;
        };
        for (_, tr) in &svc.params {
            crate::project_model::type_ref_names(tr, &no_vars, &mut queue);
        }
        crate::project_model::type_ref_names(&svc.return_type, &no_vars, &mut queue);
    }
    let mut imported: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    while let Some(name) = queue.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(decl) = types.get(&name) {
            // The unit's own type, or one already filed: what it names is read in its namespace.
            if !imported.contains(&name) {
                queue.extend(crate::project_model::type_decl_ref_names(decl));
            }
            continue;
        }
        let from = match table.consumed_type_aliases.get(&name) {
            Some(a) => adapters
                .iter()
                .find(|(u, _)| **u == a.target)
                .map(|(u, t)| (*u, *t, a.original.clone())),
            None => adapters
                .iter()
                .find(|(_, t)| t.types.contains_key(&name))
                .map(|(u, t)| (*u, *t, name.clone())),
        };
        if let Some((unit, adapter, original)) = from {
            import_adapter_type(
                (unit, adapter),
                &original,
                &name,
                table,
                types,
                &mut imported,
            );
            for key in &imported {
                owners.entry(key.clone()).or_insert_with(|| unit.clone());
            }
        }
    }
}

/// [`add_adapter_signature_types`]: file `adapter`'s type `original` in `types` under `key`, and
/// each type its declaration names, resolved in the adapter's namespace.
fn import_adapter_type(
    adapter: (&String, &UnitTable),
    original: &str,
    key: &str,
    consumer: &UnitTable,
    types: &mut HashMap<String, Arc<TypeDecl>>,
    imported: &mut std::collections::HashSet<String>,
) {
    let (unit, adapter) = adapter;
    let Some(decl) = adapter.types.get(original) else {
        return;
    };
    if types.contains_key(key) {
        return;
    }
    // Filed before what it names is read, so a type that names itself ends the walk.
    types.insert(key.to_string(), decl.clone());
    imported.insert(key.to_string());
    // The consumer's renames of this adapter's types, which a reference to one reads as its alias.
    let renames: HashMap<String, String> = consumer
        .consumed_type_aliases
        .iter()
        .filter(|(_, a)| a.target == *unit)
        .map(|(alias, a)| (a.original.clone(), alias.clone()))
        .collect();
    let mut subst: HashMap<String, String> = HashMap::new();
    for r in crate::project_model::type_decl_ref_names(decl) {
        let Some(target) = adapter.types.get(&r) else {
            continue;
        };
        let wanted = renames.get(&r).cloned().unwrap_or_else(|| r.clone());
        let bound_elsewhere = types
            .get(&wanted)
            .is_some_and(|b| !(Arc::ptr_eq(b, target) || b.span == target.span));
        let filed = if bound_elsewhere {
            format!("{}__{r}", unit.replace('.', "_"))
        } else {
            wanted
        };
        if filed != r {
            subst.insert(r.clone(), filed.clone());
        }
        import_adapter_type((unit, adapter), &r, &filed, consumer, types, imported);
    }
    if key != original || !subst.is_empty() {
        let mut renamed = rename_decl_refs(decl, &subst);
        renamed.name.name = key.to_string();
        types.insert(key.to_string(), Arc::new(renamed));
    }
}

/// Take the types an adapter declares out of `owners`, a consumed context's view of who declares
/// each type of `types`. A context's type is named through that context, which the caller must
/// consume; an adapter's is named through the adapter's own module, by the name declared there
/// (found by its span, which a copy filed under an alias or a qualified key keeps).
fn split_adapter_types(
    owners: &mut HashMap<String, String>,
    types: &HashMap<String, Arc<TypeDecl>>,
    unit_tables: &HashMap<String, UnitTable>,
) -> HashMap<String, resolver::AdapterType> {
    let mut out = HashMap::new();
    owners.retain(|key, owner| {
        let Some(table) = unit_tables
            .get(owner)
            .filter(|t| t.kind == Some(UnitKind::Adapter))
        else {
            return true;
        };
        let declared = types.get(key).and_then(|decl| {
            table
                .types
                .iter()
                .find(|(_, d)| d.span == decl.span)
                .map(|(n, _)| n.clone())
        });
        debug_assert!(
            declared.is_some(),
            "`{owner}` declares no type with the span of `{key}`"
        );
        if let Some(declared) = declared {
            let adapter = owner.clone();
            out.insert(key.clone(), resolver::AdapterType { adapter, declared });
        }
        false
    });
    out
}

/// Build the [`resolver::CrossContextInfo`] for a given consuming context.
/// Used by both the resolver/checker (per-file processing) and the emitter
/// (composition root + boundary casts).
pub fn build_cross_context_info(
    name: &str,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_tables: &HashMap<String, UnitTable>,
) -> resolver::CrossContextInfo {
    let consumed_contexts: Vec<String> = unit_consumes.get(name).cloned().unwrap_or_default();
    let aliases: HashMap<String, String> =
        unit_consumes_aliases.get(name).cloned().unwrap_or_default();
    let mut consumed_services: HashMap<String, HashMap<String, resolver::CrossContextService>> =
        HashMap::new();
    let mut consumed_types: HashMap<String, HashMap<String, Arc<TypeDecl>>> = HashMap::new();
    let mut consumed_capabilities: HashMap<
        String,
        HashMap<String, resolver::CrossContextCapability>,
    > = HashMap::new();
    // Events track, slice 0 (spine #936): each consumed context's own event
    // names, so a subscriber's `from Events(E)` can be checked against a
    // foreign owner too — mirrors `discover_event_subscribers` below, which
    // already resolves ownership this same way for wiring.
    let mut consumed_event_names: HashMap<String, std::collections::HashSet<String>> =
        HashMap::new();
    let mut consumed_type_owners: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut consumed_adapter_types: HashMap<String, HashMap<String, resolver::AdapterType>> =
        HashMap::new();
    let mut consumed_type_aliases: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut callee_type_aliases: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut callee_alias_keys_out: HashMap<String, HashMap<String, String>> = HashMap::new();
    for t in &consumed_contexts {
        if let Some(own) = unit_tables
            .get(t)
            .map(|table| &table.consumed_type_aliases)
            .filter(|own| !own.is_empty())
        {
            callee_type_aliases.insert(
                t.clone(),
                own.iter()
                    .map(|(alias, a)| (alias.clone(), a.original.clone()))
                    .collect(),
            );
        }
        let (mut other_types_combined, mut owners) =
            contract_types_for(t, unit_tables, unit_uses, unit_consumes);
        // #2901: the key `t`'s view holds the declaration behind each type `t`
        // renamed from a context of its own, where a caller names it (see below).
        let callee_keys = callee_alias_keys(t, unit_tables, &other_types_combined);
        // #2887: the exports of `t` this unit renames (`consumes t { T as U }`):
        // the view files them under the alias, and every signature it lifts
        // below names them by it, so a call's `T` is the type `U` here and not
        // a same-named local one.
        let renames: HashMap<String, String> = unit_tables
            .get(name)
            .map(|table| {
                table
                    .consumed_type_aliases
                    .iter()
                    .filter(|(_, a)| a.target == *t)
                    .map(|(alias, a)| (a.original.clone(), alias.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if !renames.is_empty() {
            other_types_combined = other_types_combined
                .into_iter()
                .map(|(key, decl)| {
                    let key = renames.get(&key).cloned().unwrap_or(key);
                    let decl = rename_consumed_decl(&decl, &key, &renames);
                    (key, decl)
                })
                .collect();
        }
        if !renames.is_empty() {
            consumed_type_aliases.insert(
                t.clone(),
                renames
                    .iter()
                    .map(|(o, a)| (a.clone(), o.clone()))
                    .collect(),
            );
        }
        // #2901: a caller of `t` reads a type `t` renamed (`consumes lib { Code
        // as LibCode }`) as the declaration, not as `t`'s alias. The signatures
        // lifted below are rewritten to `key`: the declared name, or the
        // qualified key `t`'s view files it under when `t` has a type of that
        // name of its own (#2087), never the bare name then, which would be
        // `t`'s. The alias stays a key of the view, which the contract hash
        // reads (it is `t`'s own spelling).
        for (alias, (key, decl)) in &callee_keys {
            if let Some(owner) = owners.get(alias).cloned() {
                owners.entry(key.clone()).or_insert(owner);
            }
            other_types_combined
                .entry(key.clone())
                .or_insert_with(|| decl.clone());
        }
        let key_of: HashMap<String, String> = callee_keys
            .iter()
            .map(|(alias, (key, _))| (alias.clone(), key.clone()))
            .collect();
        if !key_of.is_empty() {
            callee_alias_keys_out.insert(
                t.clone(),
                key_of
                    .iter()
                    .map(|(alias, key)| (key.clone(), alias.clone()))
                    .collect(),
            );
        }
        let adapter_types = split_adapter_types(&mut owners, &other_types_combined, unit_tables);
        if !adapter_types.is_empty() {
            consumed_adapter_types.insert(t.clone(), adapter_types);
        }
        consumed_types.insert(t.clone(), other_types_combined);
        if !owners.is_empty() {
            consumed_type_owners.insert(t.clone(), owners);
        }
        let Some(other_table) = unit_tables.get(t) else {
            continue;
        };
        consumed_event_names.insert(t.clone(), other_table.events.keys().cloned().collect());
        let mut svcs: HashMap<String, resolver::CrossContextService> = HashMap::new();
        for (sname, sdecl) in &other_table.services {
            if let Some(mut svc) = resolver::cross_context_service_for(sname, sdecl) {
                for (_, tr) in svc.params.iter_mut() {
                    rename_type_ref(tr, &renames);
                }
                rename_type_ref(&mut svc.return_type, &renames);
                for (_, tr) in svc.params.iter_mut() {
                    rename_type_ref(tr, &key_of);
                }
                rename_type_ref(&mut svc.return_type, &key_of);
                svc.foreign_callers = sdecl
                    .handlers
                    .iter()
                    .find_map(|h| crate::actors::call_admission_for(h, &other_table.actors))
                    .map(|a| a.foreign.into_iter().map(|f| f.actor).collect())
                    .unwrap_or_default();
                svcs.insert(sname.clone(), svc);
            }
        }
        consumed_services.insert(t.clone(), svcs);

        // v0.15: gather the consumed context's exported capabilities, each
        // paired with the provider that implements it.
        let mut caps: HashMap<String, resolver::CrossContextCapability> = HashMap::new();
        for cap_name in &other_table.exported_capabilities {
            let Some(decl) = other_table.capabilities.get(cap_name) else {
                continue;
            };
            let Some(provider) = other_table.providers.get(cap_name) else {
                continue;
            };
            let ops = decl
                .ops
                .iter()
                .map(|op| resolver::CrossContextCapabilityOp {
                    name: op.name.name.clone(),
                    type_params: op.type_params.iter().map(|p| p.name.name.clone()).collect(),
                    params: op
                        .params
                        .iter()
                        .map(|p| {
                            let mut tr = p.type_ref.clone();
                            rename_type_ref(&mut tr, &renames);
                            rename_type_ref(&mut tr, &key_of);
                            (p.name.name.clone(), tr)
                        })
                        .collect(),
                    return_type: {
                        let mut tr = op.return_type.clone();
                        rename_type_ref(&mut tr, &renames);
                        rename_type_ref(&mut tr, &key_of);
                        tr
                    },
                    codable_params: crate::checker::codable::codable_op_params(op),
                    key_params: crate::checker::codable::key_op_params(op),
                    reply_policy: crate::checker::codable::op_reply_policy(op),
                })
                .collect();
            caps.insert(
                cap_name.clone(),
                resolver::CrossContextCapability {
                    name: cap_name.clone(),
                    ops,
                    provider_name: provider.provider_name.name.clone(),
                    provider_given: provider
                        .given
                        .iter()
                        .filter(|c| !c.is_cross_context())
                        .map(|c| c.key().to_string())
                        .collect(),
                    span: decl.span,
                },
            );
        }
        consumed_capabilities.insert(t.clone(), caps);
    }
    resolver::CrossContextInfo {
        self_context: Some(name.to_string()),
        consumed_contexts,
        aliases,
        consumed_services,
        consumed_types,
        // Set by the emitter (#1932).
        consumed_type_renames: HashMap::new(),
        consumed_capabilities,
        // Set by the caller from the unit's `consumes U { … }` clauses.
        flattened_caps: unit_tables
            .get(name)
            .map(|t| t.flattened_caps.clone())
            .unwrap_or_default(),
        consumed_event_names,
        consumed_type_owners,
        consumed_adapter_types,
        consumed_type_aliases,
        callee_type_aliases,
        callee_alias_keys: callee_alias_keys_out,
        cookie_records: unit_tables
            .get(name)
            .map(crate::context_checks::cookie_records_of)
            .unwrap_or_default(),
        signed_cookie_names: unit_tables
            .get(name)
            .map(|t| {
                t.actors
                    .values()
                    .filter_map(|a| crate::actors::signed_cookie_seam_of(a, None))
                    .map(|seam| seam.cookie)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// #2901: for each type `t` renames from a context of its own, the key a
/// caller of `t` names the declaration by, and the declaration filed under it.
/// `view` is [`contract_types_for`] of `t`, which holds the declaration under
/// the alias.
///
/// The key is the declared name when `view` holds that declaration under it.
/// When `t` has a different type of that name (a `uses` commons type), the
/// bare name is `t`'s own and is not used: the key is the declaration's own
/// context and name, as the view files a clashing borrowed type (#2087).
/// #5757: an adapter's type also takes the declared name when `view` holds
/// nothing under it.
fn callee_alias_keys(
    t: &str,
    unit_tables: &HashMap<String, UnitTable>,
    view: &HashMap<String, Arc<TypeDecl>>,
) -> HashMap<String, (String, Arc<TypeDecl>)> {
    let Some(table) = unit_tables.get(t) else {
        return HashMap::new();
    };
    // The names `t`'s adapters declare for the types it renames, where `t` has no other of the name.
    let declared_names: HashMap<String, String> = table
        .consumed_type_aliases
        .iter()
        .filter(|(_, a)| !view.contains_key(&a.original))
        .map(|(alias, a)| (alias.clone(), a.original.clone()))
        .collect();
    let mut out = HashMap::new();
    for (alias, a) in &table.consumed_type_aliases {
        let Some(decl) = view.get(alias) else {
            continue;
        };
        let same = |d: &Arc<TypeDecl>| Arc::ptr_eq(d, decl) || d.span == decl.span;
        // #5757: an adapter's type (`bynk`'s `Cookie`) is one type to every context, so where `t`
        // has nothing else under its declared name, a caller reads it by that name, as it would
        // had `t` not renamed it. The types it names are read by theirs.
        let adapters = |target: &str| {
            unit_tables
                .get(target)
                .is_some_and(|u| u.kind == Some(UnitKind::Adapter))
        };
        let only_one = || {
            let mut aliases = table.consumed_type_aliases.values();
            !aliases.any(|b| b.original == a.original && b.target != a.target)
        };
        let (key, decl) = if view.get(&a.original).is_some_and(same) {
            (a.original.clone(), decl.clone())
        } else if adapters(&a.target) && !view.contains_key(&a.original) && only_one() {
            let mut declared = rename_decl_refs(decl, &declared_names);
            declared.name.name = a.original.clone();
            (a.original.clone(), Arc::new(declared))
        } else {
            let key = format!("{}__{}", a.target.replace('.', "_"), a.original);
            let mut renamed = (**decl).clone();
            renamed.name.name = key.clone();
            (key, Arc::new(renamed))
        };
        out.insert(alias.clone(), (key, decl));
    }
    out
}

/// Events track, slice 0 (spine #936): project-wide "who subscribes to what"
/// — for every `service ... from Events(E) { on event ... }` anywhere in the
/// project, resolve `E` to its *owning* context (the one whose `events` table
/// actually declares it — bare-name resolution, since `TypeRef` has no dotted
/// form) and group subscribers under `(owning_context, event_type_name)`. No
/// prior art to reuse: cross-context wiring elsewhere is driven by an
/// explicit author-written `consumes` clause, resolved eagerly in
/// `phase_resolve_consumes`; this is the first wiring driven by an *implicit*
/// relationship (a bare event-type name shared between a publisher's `event`
/// declaration and a subscriber's `from Events(E)` header) — the same
/// ownership resolution [`build_cross_context_info`]'s own `consumed_event_names`
/// performs above, for the same reason (#936, events track slice 0).
pub fn discover_event_subscribers(
    unit_tables: &HashMap<String, UnitTable>,
    unit_consumes: &HashMap<String, Vec<String>>,
) -> BTreeMap<(String, String), Vec<(String, String)>> {
    let mut out: BTreeMap<(String, String), Vec<(String, String)>> = BTreeMap::new();
    for (ctx_name, table) in unit_tables {
        for (svc_name, svc) in &table.services {
            let ServiceProtocol::Events { event_type, .. } = &svc.protocol else {
                continue;
            };
            let TypeRef::Named(id) = event_type else {
                continue;
            };
            let name = &id.name;
            let owner = if table.events.contains_key(name) {
                Some(ctx_name.clone())
            } else {
                unit_consumes.get(ctx_name).and_then(|consumed| {
                    consumed
                        .iter()
                        .find(|c| {
                            unit_tables
                                .get(c.as_str())
                                .is_some_and(|t| t.events.contains_key(name))
                        })
                        .cloned()
                })
            };
            if let Some(owner) = owner {
                out.entry((owner, name.clone()))
                    .or_default()
                    .push((ctx_name.clone(), svc_name.clone()));
            }
        }
    }
    // `unit_tables`/`table.services` are `HashMap`s, so the pushes above race
    // across builds — a multi-subscriber event's dispatch order (and so the
    // emitted `__eventsDispatch` closure's `await sub1; await sub2;`
    // sequence) would otherwise vary build to build with no source change.
    for subs in out.values_mut() {
        subs.sort();
    }
    out
}

/// P6.x (#1137): one context's own cron expressions (`on cron "expr"`) and
/// queue names (`from queue("name")`), sorted and deduped — the two `wrangler.toml`
/// binding lists a context's own compose entry needs. `v0.44`: one queue binding
/// per service, on the `from queue(...)` header.
/// #3877: a queue consumer's `delivery { }` settings, as `[[queues.consumers]]`
/// carries them. A key the author left out is `None` and is not written, so
/// Cloudflare's default stands (`max_batch_size` stays 10 when unset).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueDelivery {
    /// The consumer's queue, as written (not environment-qualified).
    pub queue: String,
    pub retries: Option<i64>,
    pub retry_delay_secs: Option<i64>,
    /// The dead-letter queue, as written; `None` for `deadLetter: None` too.
    pub dead_letter: Option<String>,
    pub batch_size: Option<i64>,
    pub batch_wait_secs: Option<i64>,
    pub concurrency: Option<i64>,
}

/// #3877: the `delivery { }` settings of every queue consumer in `table`, sorted
/// by queue name (the services are a `HashMap`, so unsorted input would make
/// `wrangler.toml` differ between runs). A consumer with no section, or an
/// empty one, has no entry.
pub fn queue_deliveries(table: &UnitTable) -> Vec<QueueDelivery> {
    let mut out: Vec<QueueDelivery> = table
        .services
        .values()
        .filter_map(|service| {
            let ServiceProtocol::Queue { name } = &service.protocol else {
                return None;
            };
            let policy = service.delivery.as_ref()?;
            let delivery = QueueDelivery {
                queue: name.clone(),
                retries: policy.retries(),
                retry_delay_secs: policy.retry_delay_secs(),
                dead_letter: match policy.dead_letter() {
                    Some(bynk_syntax::ast::DeadLetter::Queue(q)) => Some(q.to_string()),
                    Some(bynk_syntax::ast::DeadLetter::Deleted) | None => None,
                },
                batch_size: policy.batch_size(),
                batch_wait_secs: policy.batch_wait_secs(),
                concurrency: policy.concurrency(),
            };
            let blank = QueueDelivery {
                queue: name.clone(),
                ..QueueDelivery::default()
            };
            (delivery != blank).then_some(delivery)
        })
        .collect();
    out.sort_by(|a, b| a.queue.cmp(&b.queue));
    out
}

/// #3872: the variant names of the sum type `name` declared in `table`, in
/// declaration order; empty when `name` is not a sum declared here (a record, a
/// base type, or a type of another unit). A cron run's failure record may name
/// the variant of a sum error and nothing of any other error.
pub fn sum_variant_names(table: &UnitTable, name: &str) -> Vec<String> {
    match table.types.get(name).map(|t| &t.body) {
        Some(bynk_syntax::ast::TypeBody::Sum(sum)) => {
            sum.variants.iter().map(|v| v.name.name.clone()).collect()
        }
        _ => Vec::new(),
    }
}

pub fn cron_and_queue_triggers(table: &UnitTable) -> (Vec<String>, Vec<String>) {
    let mut crons: Vec<String> = Vec::new();
    let mut queues: Vec<String> = Vec::new();
    for service in table.services.values() {
        for handler in &service.handlers {
            if let HandlerKind::Cron { expr } = &handler.kind {
                crons.push(expr.clone());
            }
        }
        if let ServiceProtocol::Queue { name } = &service.protocol {
            queues.push(name.clone());
        }
    }
    crons.sort();
    crons.dedup();
    queues.sort();
    queues.dedup();
    (crons, queues)
}

/// v0.15: validate one `given` capability reference. A bare reference must name
/// a capability declared in this context; a cross-context reference (`given
/// B.Cap`) must name a capability the consumed context exports. Returns the
/// local [`CapabilityInfo`] to add to the in-scope map for bare references;
/// cross-context references return `None` (their calls are type-checked via
/// `consumed_capabilities` at the call site) but are still validated here.
/// v0.25: record a clause-position capability reference (`provides Cap`,
/// bare `given Cap`), qualifying a flattened bare name to its providing
/// unit. The span is the name segment only.
pub fn record_capability_clause_ref(
    name: &Ident,
    cross_context: &resolver::CrossContextInfo,
    refs: &mut RefSink,
) {
    record_capability_clause_ref_inner(name, cross_context, refs, false);
}

/// v0.35 (ADR 0068): the `Cap` of a `provides Cap = Provider` clause — a
/// capability reference *and* an implementation edge (the ambient owner is the
/// provider). Flagged so assembly can tell it apart from the provider's own
/// `given` deps, which are capability refs owned by the same provider.
pub fn record_provides_clause_ref(
    name: &Ident,
    cross_context: &resolver::CrossContextInfo,
    refs: &mut RefSink,
) {
    record_capability_clause_ref_inner(name, cross_context, refs, true);
}

fn record_capability_clause_ref_inner(
    name: &Ident,
    cross_context: &resolver::CrossContextInfo,
    refs: &mut RefSink,
    provides: bool,
) {
    let unit = cross_context.flattened_caps.get(&name.name);
    if provides {
        refs.record_provides(name.span, &name.name, unit.map(String::as_str));
    } else if let Some(unit) = unit {
        refs.record_in_unit(name.span, SymbolKind::Capability, &name.name, unit);
    } else {
        refs.record(name.span, SymbolKind::Capability, &name.name);
    }
}

pub fn resolve_given_cap_ref(
    cap_ref: &CapRef,
    capability_info_map: &HashMap<String, CapabilityInfo>,
    cross_context: &resolver::CrossContextInfo,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
) -> Option<CapabilityInfo> {
    // #3959: a capability parameter belongs to a commons function's `given`.
    if cap_ref.is_parameter() {
        errors.push(crate::cap_params::parameter_outside_commons(cap_ref));
        return None;
    }
    let Some(prefix) = cap_ref.prefix() else {
        // Local capability.
        match capability_info_map.get(cap_ref.key()) {
            Some(info) => {
                record_capability_clause_ref(&cap_ref.name, cross_context, refs);
                // Interop I5 (#1972): a kind every use of which needs an
                // option (a `Service` names its Worker) is reached only
                // through a named instance. Still resolved, so the handler's
                // calls are not refused a second time as undeclared.
                if let Some(unit) = cross_context.flattened_caps.get(cap_ref.key())
                    && let Some(kind) = crate::firstparty::instantiable(unit, cap_ref.key())
                    && !kind.bare
                {
                    let example = crate::project_model::instance_example(kind);
                    errors.push(
                        CompileError::new(
                            "bynk.capability.instance_only",
                            cap_ref.span,
                            format!(
                                "`{unit}.{}` is used only through a named instance",
                                cap_ref.key()
                            ),
                        )
                        .with_note(format!("declare one and use it instead: `{example}`")),
                    );
                }
                return Some(info.clone());
            }
            None => {
                errors.push(CompileError::new(
                    "bynk.given.unknown_capability",
                    cap_ref.span,
                    format!(
                        "capability `{}` is not declared in this context",
                        cap_ref.key()
                    ),
                ));
                return None;
            }
        }
    };
    // Cross-context capability (`given B.Cap` / `given Alias.Cap`).
    let Some(ctx_name) = cross_context.resolve_prefix(&prefix) else {
        errors.push(
            CompileError::new(
                "bynk.resolve.unconsumed_context",
                cap_ref.span,
                format!(
                    "`given {}.{}` refers to a context that this context does not `consumes`",
                    prefix,
                    cap_ref.key()
                ),
            )
            .with_note(
                "add a `consumes` clause for the providing context (optionally with an alias) at the top of this context",
            ),
        );
        return None;
    };
    let exports_it = cross_context
        .consumed_capabilities
        .get(&ctx_name)
        .is_some_and(|m| m.contains_key(cap_ref.key()));
    // #4183: the context's own dotted name written as the prefix is a reference to the unit
    // (an alias is the consuming unit's own spelling, and is not one).
    if let Some(q) = &cap_ref.context
        && q.joined() == ctx_name
    {
        refs.record_in_unit(q.span, SymbolKind::Unit, &ctx_name, &ctx_name);
    }
    if exports_it {
        // v0.25: dotted `given B.Cap` — the name segment, in the consumed
        // unit's namespace.
        refs.record_in_unit(
            cap_ref.name.span,
            SymbolKind::Capability,
            cap_ref.key(),
            &ctx_name,
        );
    }
    if !exports_it {
        errors.push(
            CompileError::new(
                "bynk.given.cross_context_unknown_capability",
                cap_ref.span,
                format!(
                    "context `{}` does not export a capability named `{}`",
                    ctx_name,
                    cap_ref.key()
                ),
            )
            .with_note(
                "the providing context must list the capability in an `exports capability { … }` clause",
            ),
        );
    }
    None
}

/// Build the combined type table for `unit`: its own types merged with the
/// types of every commons it `uses`. Used by cross-context resolution so we
/// can resolve a consumed context's service signatures against that context's
/// own view of types (v0.6 §4.5).
/// v0.177 (#643): the callee's own type namespace — its local declarations plus
/// the commons types it `uses`.
///
/// Shared deliberately. The **caller** reaches this table through
/// `consumed_types[callee]` and the **callee** builds it for itself; both must
/// canonicalise the callee's contract from the *same* table or their hashes
/// diverge and every call 409s. Routing both through one function makes that
/// agreement structural rather than a thing to keep in step by hand.
/// #2073: the type table a context's service signatures resolve in, as a
/// caller and the context itself both see it: [`combined_types_for`] (its own
/// types and its `uses` commons'), plus the types of the contexts it consumes,
/// which a signature may name (`on call(o: Order)` in `shop.ledger`, `Order`
/// from `shop.order`). Its own types win a name clash. The second map names
/// the declaring context of each type that came from a consumed context.
///
/// A borrowed type's body resolves in its declaring context's view, not this
/// one's: `shop.order`'s `Order { region: Region }` names `shop.order`'s
/// `Region` even when `shop.ledger` declares a `Region` of its own. Where the
/// two would differ, the reference is renamed to a key qualified by the
/// declaring context (`shop_order__Region`) under which that context's
/// declaration is added, so canonicalising (the contract hash) and walking
/// the table both see the right shape. A name two consumed contexts both
/// declare is added bare for neither; a signature cannot name it bare
/// anyway (an exported clash is `bynk.consumes.name_conflict`), and a body
/// that reaches it does so through its own context's qualified key.
///
/// #4618: the types a service signature names from a first-party unit the
/// context consumes (`consumes bynk { CloseInfo, Cookie }`), directly or through
/// one of its own types, are added too, as those units are not contexts and a
/// signature naming one otherwise did not resolve (`add_adapter_signature_types`).
///
/// Both sides of a cross-context call build the contract hash from this one
/// table, so they agree by construction.
pub fn contract_types_for(
    unit: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
) -> (HashMap<String, Arc<TypeDecl>>, HashMap<String, String>) {
    let mut walk = ContractWalk::default();
    let (table, owners, _) =
        contract_types_inner(unit, unit_tables, unit_uses, unit_consumes, &mut walk);
    (table, owners)
}

/// #2087: the name a user reads for a type `contract_types_for` may have
/// filed under a qualified key. A key is the declaring context's namespace,
/// `__`, and the declaration's own name (`shop_order__Code`); the declaration
/// carries the key as its name too, so every path that prints a type name to a
/// user goes through this, and reads `Code`. Any other name is returned as is:
/// a key's prefix is a lowercase namespace and its last segment a capitalised
/// type name, which a declared type name never is.
pub fn display_type_name(name: &str) -> &str {
    match name.rsplit_once("__") {
        Some((prefix, last))
            if prefix.starts_with(|c: char| c.is_ascii_lowercase())
                && prefix
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                && last.starts_with(|c: char| c.is_ascii_uppercase()) =>
        {
            last
        }
        _ => name,
    }
}

/// #2087: `text` (a contract's normal form, say) with every qualified key in
/// it shown by its declaration's own name ([`display_type_name`]).
pub fn display_type_names_in(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        out.push_str(display_type_name(word));
        word.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// A context's contract table and the declaring context of each borrowed type.
type ContractView = (HashMap<String, Arc<TypeDecl>>, HashMap<String, String>);

/// #2073 review: one `contract_types_for` walk. `visiting` breaks a `consumes`
/// cycle; `memo` holds each context's view once it is computed, so a layered
/// `consumes` DAG costs one walk per context, not one per path. A view that
/// met a cycle depends on where the walk entered it, so it is not memoised.
#[derive(Default)]
struct ContractWalk {
    visiting: std::collections::HashSet<String>,
    memo: HashMap<String, ContractView>,
}

/// The view, its owners, and whether computing it met a `consumes` cycle.
fn contract_types_inner(
    unit: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    walk: &mut ContractWalk,
) -> (
    HashMap<String, Arc<TypeDecl>>,
    HashMap<String, String>,
    bool,
) {
    if let Some((table, owners)) = walk.memo.get(unit) {
        return (table.clone(), owners.clone(), false);
    }
    let mut out = combined_types_for(unit, unit_tables, unit_uses);
    let mut owners: HashMap<String, String> = HashMap::new();
    if !walk.visiting.insert(unit.to_string()) {
        // A `consumes` cycle: stop at the unit's own view.
        return (out, owners, true);
    }
    let mut consumed: Vec<&String> = unit_consumes
        .get(unit)
        .into_iter()
        .flatten()
        .filter(|u| {
            unit_tables
                .get(*u)
                .is_some_and(|t| t.kind == Some(UnitKind::Context))
        })
        .collect();
    consumed.sort();
    consumed.dedup();
    // Each consumed context's own view, in which its types' bodies resolve.
    let mut cyclic = false;
    let views: HashMap<String, ContractView> = consumed
        .iter()
        .map(|u| {
            let (table, owners, met) =
                contract_types_inner(u, unit_tables, unit_uses, unit_consumes, walk);
            cyclic |= met;
            ((*u).clone(), (table, owners))
        })
        .collect();
    // The context that declares `r` as `owner`'s view resolves it: `owner`
    // itself, a context `owner` consumes, or none (a commons type, whose
    // codecs and namespace are the commons').
    let declarer = |owner: &str, r: &str, target: &Arc<TypeDecl>| -> Option<String> {
        if unit_tables
            .get(owner)
            .and_then(|t| t.types.get(r))
            .is_some_and(|d| Arc::ptr_eq(d, target) || d.span == target.span)
        {
            return Some(owner.to_string());
        }
        views.get(owner).and_then(|(_, o)| o.get(r).cloned())
    };
    let mut by_name: std::collections::BTreeMap<&String, Vec<&String>> = Default::default();
    for u in &consumed {
        for n in unit_tables[*u].types.keys() {
            if !out.contains_key(n) {
                by_name.entry(n).or_default().push(u);
            }
        }
    }
    let mut queue: Vec<(String, String)> = Vec::new();
    for (n, us) in by_name {
        if let [u] = us.as_slice() {
            out.insert(n.clone(), unit_tables[*u].types[n].clone());
            owners.insert(n.clone(), (*u).clone());
            queue.push((n.clone(), (*u).clone()));
        }
    }
    // #2890: a service signature of this unit may name an export it renamed
    // (`consumes lib { Code as LibCode }`), and a caller of the unit reads the
    // service's types through this view, so the alias is a key of it as well.
    // The contract states the type by the alias (it is the unit's own spelling).
    if let Some(table) = unit_tables.get(unit) {
        for (alias, a) in &table.consumed_type_aliases {
            let Some((view, view_owners)) = views.get(&a.target) else {
                continue;
            };
            let Some(decl) = view.get(&a.original) else {
                continue;
            };
            let renames: HashMap<String, String> = table
                .consumed_type_aliases
                .iter()
                .filter(|(_, o)| o.target == a.target)
                .map(|(alias, o)| (o.original.clone(), alias.clone()))
                .collect();
            out.insert(alias.clone(), rename_consumed_decl(decl, alias, &renames));
            owners.insert(
                alias.clone(),
                view_owners
                    .get(&a.original)
                    .cloned()
                    .unwrap_or_else(|| a.target.clone()),
            );
            queue.push((alias.clone(), a.target.clone()));
        }
    }
    queue.sort();
    let same = |a: &Arc<TypeDecl>, b: &Arc<TypeDecl>| Arc::ptr_eq(a, b) || a.span == b.span;
    // `via`: the consumed context whose view the key came from, in which its
    // body's references resolve (the declarer, for `owners`, may be a context
    // `via` itself consumes).
    while let Some((key, via)) = queue.pop() {
        let owner = via;
        let Some((view, _)) = views.get(&owner) else {
            continue;
        };
        let decl = out[&key].clone();
        let mut subst: HashMap<String, String> = HashMap::new();
        for r in crate::project_model::type_decl_ref_names(&decl) {
            let Some(target) = view.get(&r) else {
                continue;
            };
            match out.get(&r) {
                Some(here) if same(here, target) => {}
                None => {
                    out.insert(r.clone(), target.clone());
                    if let Some(d) = declarer(&owner, &r, target) {
                        owners.insert(r.clone(), d);
                    }
                    queue.push((r, owner.clone()));
                }
                Some(_) => {
                    let d = declarer(&owner, &r, target);
                    let qualified = format!(
                        "{}__{r}",
                        d.as_deref().unwrap_or(owner.as_str()).replace('.', "_")
                    );
                    if !out.contains_key(&qualified) {
                        // #2087: the declaration takes its key as its name, so a
                        // type resolved through the key (`Ty::Named`'s name is
                        // the declaration's) looks up this declaration, not the
                        // unit's same-named one.
                        let mut renamed = (**target).clone();
                        renamed.name.name = qualified.clone();
                        out.insert(qualified.clone(), Arc::new(renamed));
                        if let Some(d) = d {
                            owners.insert(qualified.clone(), d);
                        }
                        queue.push((qualified.clone(), owner.clone()));
                    }
                    subst.insert(r, qualified);
                }
            }
        }
        if !subst.is_empty() {
            out.insert(key, Arc::new(rename_decl_refs(&decl, &subst)));
        }
    }
    if let Some(table) = unit_tables.get(unit) {
        add_adapter_signature_types(table, unit_tables, &mut out, &mut owners);
    }
    walk.visiting.remove(unit);
    if !cyclic {
        walk.memo
            .insert(unit.to_string(), (out.clone(), owners.clone()));
    }
    (out, owners, cyclic)
}

/// #2887: a consumed export's declaration as the consuming unit sees it: filed
/// under `key` (its alias, or its own name) with the references it makes to its
/// unit's other aliased exports renamed to their aliases.
pub fn rename_consumed_decl(
    decl: &Arc<TypeDecl>,
    key: &str,
    renames: &HashMap<String, String>,
) -> Arc<TypeDecl> {
    if renames.is_empty() {
        return decl.clone();
    }
    let mut out = rename_decl_refs(decl, renames);
    out.name.name = key.to_string();
    Arc::new(out)
}

/// #2073: `decl` with every type it names renamed by `subst` (its own name
/// kept).
fn rename_decl_refs(decl: &TypeDecl, subst: &HashMap<String, String>) -> TypeDecl {
    let mut out = decl.clone();
    match &mut out.body {
        TypeBody::Record(r) => {
            for f in &mut r.fields {
                rename_type_ref(&mut f.type_ref, subst);
            }
        }
        TypeBody::Sum(sum) => {
            for v in &mut sum.variants {
                for f in &mut v.payload {
                    rename_type_ref(&mut f.type_ref, subst);
                }
            }
            // #4397: an `embeds E as V` clause names a type too, and a `?` that
            // converts an `E` error reads it under the spelling the unit uses.
            for e in &mut sum.embeds {
                rename_type_ref(&mut e.source_type, subst);
            }
        }
        TypeBody::RefinedCollection { shape, .. } => rename_type_ref(shape, subst),
        TypeBody::Refined { .. } | TypeBody::Opaque { .. } => {}
    }
    out
}

/// #2073: rename every user type `r` names, in place. Exhaustive over
/// `TypeRef`, like `crate::project_model::type_ref_names`.
pub fn rename_type_ref(r: &mut TypeRef, subst: &HashMap<String, String>) {
    match r {
        TypeRef::Named(id) => {
            if let Some(to) = subst.get(&id.name) {
                id.name = to.clone();
            }
        }
        TypeRef::App { name, args, .. } => {
            if let Some(to) = subst.get(&name.name) {
                name.name = to.clone();
            }
            for a in args {
                rename_type_ref(a, subst);
            }
        }
        TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
            rename_type_ref(a, subst);
            rename_type_ref(b, subst);
        }
        TypeRef::Option(t, _)
        | TypeRef::Effect(t, _)
        | TypeRef::List(t, _)
        | TypeRef::Set(t, _)
        | TypeRef::Query(t, _)
        | TypeRef::Stream(t, _)
        | TypeRef::Connection(t, _)
        | TypeRef::History(t, _) => rename_type_ref(t, subst),
        TypeRef::HttpResult(t, e, _) => {
            rename_type_ref(t, subst);
            if let Some(e) = e {
                rename_type_ref(e, subst);
            }
        }
        TypeRef::Fn(params, ret, _) => {
            for p in params {
                rename_type_ref(p, subst);
            }
            rename_type_ref(ret, subst);
        }
        TypeRef::Base(..)
        | TypeRef::QueueResult(_)
        | TypeRef::Asset(_)
        | TypeRef::RequestHeaders(_)
        | TypeRef::RequestQuery(_)
        | TypeRef::RequestCookies(_)
        | TypeRef::TokenClaims(_)
        | TypeRef::BoundaryRejection(_)
        | TypeRef::ValidationError(_)
        | TypeRef::DecodeError(_)
        | TypeRef::Unit(_) => {}
    }
}

pub fn combined_types_for(
    unit: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
) -> HashMap<String, Arc<TypeDecl>> {
    let mut out: HashMap<String, Arc<TypeDecl>> = HashMap::new();
    if let Some(table) = unit_tables.get(unit) {
        for (n, d) in &table.types {
            out.insert(n.clone(), d.clone());
        }
    }
    if let Some(targets) = unit_uses.get(unit) {
        for t in targets {
            if let Some(used) = unit_tables.get(t) {
                for (n, d) in &used.types {
                    out.entry(n.clone()).or_insert_with(|| d.clone());
                }
            }
        }
    }
    out
}

/// The types a context's Worker entry resolves a request's types against (#3910): its own and
/// those of the commons it `uses` ([`combined_types_for`]), and each type it takes from a context
/// it consumes (`consumed.1`, the names; `consumed.0`, the contexts each unit consumes), which a
/// path parameter of that type is decoded by.
pub fn entry_types_for(
    unit: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    consumed: (
        &HashMap<String, Vec<String>>,
        &std::collections::HashSet<String>,
    ),
) -> HashMap<String, Arc<TypeDecl>> {
    let (unit_consumes, consumed_types) = consumed;
    let mut types = combined_types_for(unit, unit_tables, unit_uses);
    for dep in unit_consumes.get(unit).into_iter().flatten() {
        let Some(table) = unit_tables.get(dep) else {
            continue;
        };
        for (name, decl) in &table.types {
            if consumed_types.contains(name) {
                types.entry(name.clone()).or_insert_with(|| decl.clone());
            }
        }
    }
    types
}

/// P6.18: a `uses`-imported type's own combined visible types (one level,
/// matching [`combined_types_for`]'s identical shape) — the narrow resolution
/// scope a signature-lowering pass needs for that unit's own attached
/// methods. Reimplemented against [`UnitInfo`] rather than calling
/// `combined_types_for` directly: that function takes the flat, project-wide
/// `unit_tables`/`unit_uses` maps a per-unit emission prologue doesn't thread
/// this deep (only the coarser, already-merged `unit_info` reaches there) —
/// rebuilding those two maps from `unit_info` on every call would be needless
/// O(units) cloning for a per-unit prologue already called once per emitted
/// unit.
pub fn combined_types_for_unit_info(
    unit: &str,
    unit_info: &BTreeMap<String, UnitInfo>,
) -> HashMap<String, Arc<TypeDecl>> {
    let mut out: HashMap<String, Arc<TypeDecl>> = HashMap::new();
    let Some(info) = unit_info.get(unit) else {
        return out;
    };
    for (n, d) in &info.table.types {
        out.insert(n.clone(), d.clone());
    }
    for t in &info.uses {
        if let Some(used) = unit_info.get(t) {
            for (n, d) in &used.table.types {
                out.entry(n.clone()).or_insert_with(|| d.clone());
            }
        }
    }
    out
}

/// Locale capability track, slice 2 (#882): the message bundle a context's
/// `Locale.current()` negotiates against, auto-detected from the context's
/// *direct* `uses` (one level, not transitive — see [`combined_types_for`]
/// just above, the precedent for this rule). `None`/`One`/`Many` drive three
/// different behaviours: unchanged fixed-default `Locale`, real negotiation
/// wiring, or (when the context also consumes `Locale`)
/// `bynk.messages.multiple_message_bundles` — see `check_locale_bundle_ambiguity`
/// (`bynk-emit/src/project/validate.rs`) and the per-Worker composition loop
/// (`bynk-emit/src/project.rs`).
// `pub`, not `pub(crate)`: `MessageBundleInfo` appears in `emit_worker_compose`'s
// public signature (`bynk-emit/src/emitter/workers.rs`), which must expose
// types at least as visible as itself (matching `UnitTable`'s own `pub`).
pub enum ContextMessageBundle {
    /// No directly-`uses`d commons declares a `messages` block.
    None,
    /// Exactly one — the negotiable case.
    One(MessageBundleInfo),
    /// Two or more (each commons's own qualified name, for the diagnostic).
    Many(Vec<String>),
}

pub struct MessageBundleInfo {
    /// The commons's qualified unit name (e.g. `"app.msgs"`).
    pub commons: String,
    /// Project-relative path of the file carrying the `@reference` block —
    /// the import target for `__messagesLocales`/`__messagesReferenceLocale`.
    /// (A bundle genuinely split across multiple files, per the track doc's
    /// own §4.1, is not correctly merged by `emit_messages_bundle` today —
    /// each file emits independently, `bynk-emit/src/project.rs`'s per-file
    /// `emit_items` loop — this detection mirrors that same file-scoped
    /// reality rather than a wider, currently-unimplemented merge.)
    pub source_path: PathBuf,
}

/// Walks `ctx`'s own direct `uses` list for commons declaring a `messages`
/// bundle with exactly one `@reference` block (a bundle missing or
/// duplicating its own reference is already diagnosed by
/// `check_messages_bundles` — this function simply doesn't count it as
/// "found", rather than compounding an already-reported error).
pub fn detect_context_message_bundle(
    ctx: &str,
    unit_uses: &HashMap<String, Vec<String>>,
    groups: &BTreeMap<String, Vec<usize>>,
    kinds: &BTreeMap<String, UnitKind>,
    parsed: &[ParsedFile],
) -> ContextMessageBundle {
    let mut found: Vec<MessageBundleInfo> = Vec::new();
    for target in unit_uses.get(ctx).into_iter().flatten() {
        if kinds.get(target) != Some(&UnitKind::Commons) {
            continue;
        }
        let Some(indices) = groups.get(target) else {
            continue;
        };
        for &i in indices {
            let has_reference = parsed[i].items().iter().any(|item| {
                // #2618: a `private` bundle stays in its commons.
                matches!(item, CommonsItem::Messages(m) if m.private.is_none() && m.annotations.iter().any(|a| a.name.name == "reference"))
            });
            if has_reference {
                found.push(MessageBundleInfo {
                    commons: target.clone(),
                    source_path: parsed[i].source_path(),
                });
                break;
            }
        }
    }
    match found.len() {
        0 => ContextMessageBundle::None,
        1 => ContextMessageBundle::One(found.pop().expect("len == 1")),
        _ => ContextMessageBundle::Many(found.into_iter().map(|b| b.commons).collect()),
    }
}

/// #911: a bundle's `render` and codes belong to the unit that declares them.
#[cfg(test)]
mod message_scoping_tests {
    use super::*;
    use bynk_syntax::ast::{
        Annotation, Commons, CommonsForm, MessageEntry, MessagesDecl, QualifiedName, SourceUnit,
    };

    fn ident(name: &str) -> Ident {
        Ident {
            name: name.to_string(),
            span: Span::default(),
        }
    }

    /// A commons declaring one `messages` block per `(tag, is_reference, codes)`.
    fn commons(name: &str, blocks: &[(&str, bool, &[&str])]) -> ParsedFile {
        let items = blocks
            .iter()
            .map(|(tag, is_reference, codes)| {
                CommonsItem::Messages(MessagesDecl {
                    tag: tag.to_string(),
                    tag_span: Span::default(),
                    annotations: if *is_reference {
                        vec![Annotation {
                            name: ident("reference"),
                            args: Vec::new(),
                            span: Span::default(),
                        }]
                    } else {
                        Vec::new()
                    },
                    entries: codes
                        .iter()
                        .map(|c| MessageEntry {
                            code: c.to_string(),
                            code_span: Span::default(),
                            template: String::new(),
                            template_span: Span::default(),
                            span: Span::default(),
                            documentation: None,
                        })
                        .collect(),
                    documentation: None,
                    span: Span::default(),
                    trivia: Trivia::default(),
                    private: None,
                })
            })
            .collect();
        ParsedFile::new(
            PathBuf::from(format!("{}.bynk", name.replace('.', "/"))),
            PathBuf::from(format!("src/{}.bynk", name.replace('.', "/"))),
            None,
            String::new(),
            SourceUnit::Commons(Commons {
                test_only: false,
                name: QualifiedName {
                    parts: name.split('.').map(ident).collect(),
                    span: Span::default(),
                },
                items,
                uses: Vec::new(),
                consumes: Vec::new(),
                documentation: None,
                form: CommonsForm::Brace,
                span: Span::default(),
                trivia: Trivia::default(),
                trailing_comments: Vec::new(),
            }),
            UnitKind::Commons,
            false,
        )
    }

    fn table_of(name: &str, blocks: &[(&str, bool, &[&str])]) -> UnitTable {
        let parsed = vec![commons(name, blocks)];
        let mut out = Vec::new();
        build_unit_table(name, UnitKind::Commons, &[0], &parsed, &mut out)
    }

    #[test]
    fn a_literal_code_is_checked_against_the_reference_block_only() {
        let t = table_of(
            "shop.cart",
            &[("en", true, &["a", "b"]), ("fr", false, &["a", "b", "c"])],
        );
        let codes = t.message_codes.expect("a unit with a reference block");
        assert_eq!(
            codes.iter().map(String::as_str).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn a_bundle_without_a_reference_block_has_nothing_to_check_against() {
        // `bynk.messages.missing_reference` is its own error; no second one per literal.
        let t = table_of("shop.cart", &[("en", false, &["a"])]);
        assert!(t.message_codes.is_none());
    }

    #[test]
    fn a_unit_with_no_bundle_has_no_codes_and_a_render_nobody_hides() {
        let t = table_of("shop.cart", &[]);
        assert!(t.message_codes.is_none());
        assert!(!t.has_bundle_render());
        assert!(matches!(t.importable(), std::borrow::Cow::Borrowed(_)));
        assert!(t.private_subjects().is_empty());
    }

    #[test]
    fn a_bundles_render_is_its_own_units_and_not_importable() {
        let t = table_of("shop.cart", &[("en", true, &["a"])]);
        // The unit, and its suites, read the full table: `render` is theirs.
        assert!(t.has_bundle_render());
        assert!(t.fns.contains_key("render"));
        // An importer does not see it, and a reference to it is named for what it is.
        assert!(!t.importable().fns.contains_key("render"));
        assert!(
            t.private_subjects()
                .contains(&("render".to_string(), MESSAGE_RENDERER))
        );
    }
}

#[cfg(test)]
mod detect_context_message_bundle_tests {
    use super::*;
    use bynk_syntax::ast::{
        Annotation, Commons, CommonsForm, Context, MessagesDecl, QualifiedName, SourceUnit,
        UsesDecl,
    };

    fn ident(name: &str) -> Ident {
        Ident {
            name: name.to_string(),
            span: Span::default(),
        }
    }

    fn qualified(name: &str) -> QualifiedName {
        QualifiedName {
            parts: name.split('.').map(ident).collect(),
            span: Span::default(),
        }
    }

    /// A commons `ParsedFile` declaring one `messages <tag>` block, its
    /// `@reference` annotation present or not. `source_path` is derived from
    /// `name` so each test bundle gets a distinct, recognisable import
    /// target — real content doesn't matter, only that a path exists.
    fn commons_with_messages(name: &str, tag: &str, is_reference: bool) -> ParsedFile {
        let annotations = if is_reference {
            vec![Annotation {
                name: ident("reference"),
                args: Vec::new(),
                span: Span::default(),
            }]
        } else {
            Vec::new()
        };
        let messages = MessagesDecl {
            tag: tag.to_string(),
            tag_span: Span::default(),
            annotations,
            entries: Vec::new(),
            documentation: None,
            span: Span::default(),
            trivia: Trivia::default(),
            private: None,
        };
        ParsedFile::new(
            PathBuf::from(format!("{}.bynk", name.replace('.', "/"))),
            PathBuf::from(format!("src/{}.bynk", name.replace('.', "/"))),
            None,
            String::new(),
            SourceUnit::Commons(Commons {
                test_only: false,
                name: qualified(name),
                items: vec![CommonsItem::Messages(messages)],
                uses: Vec::new(),
                consumes: Vec::new(),
                documentation: None,
                form: CommonsForm::Brace,
                span: Span::default(),
                trivia: Trivia::default(),
                trailing_comments: Vec::new(),
            }),
            UnitKind::Commons,
            false,
        )
    }

    /// A minimal context `ParsedFile` with no items of its own — only its
    /// `uses` list matters for this function.
    fn context_using(name: &str, targets: &[&str]) -> ParsedFile {
        ParsedFile::new(
            PathBuf::from(format!("{}.bynk", name.replace('.', "/"))),
            PathBuf::from(format!("src/{}.bynk", name.replace('.', "/"))),
            None,
            String::new(),
            SourceUnit::Context(Context {
                removed_agents: Vec::new(),
                name: qualified(name),
                uses: targets
                    .iter()
                    .map(|t| UsesDecl {
                        alias: None,
                        selected: None,
                        qualified_refs: Vec::new(),
                        target: qualified(t),
                        span: Span::default(),
                        trivia: Trivia::default(),
                        blank_before: false,
                    })
                    .collect(),
                consumes: Vec::new(),
                exports: Vec::new(),
                items: Vec::new(),
                documentation: None,
                form: CommonsForm::Brace,
                span: Span::default(),
                trivia: Trivia::default(),
                trailing_comments: Vec::new(),
            }),
            UnitKind::Context,
            false,
        )
    }

    /// The four tables `detect_context_message_bundle`'s real callers
    /// already build — bundled here so [`scenario`] doesn't need a
    /// clippy-unfriendly four-tuple return type.
    struct Scenario {
        parsed: Vec<ParsedFile>,
        groups: BTreeMap<String, Vec<usize>>,
        kinds: BTreeMap<String, UnitKind>,
        unit_uses: HashMap<String, Vec<String>>,
    }

    /// Assembles a [`Scenario`] from a context plus its bundle files.
    fn scenario(ctx_name: &str, ctx_uses: &[&str], bundles: Vec<(&str, ParsedFile)>) -> Scenario {
        let mut parsed = vec![context_using(ctx_name, ctx_uses)];
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut kinds: BTreeMap<String, UnitKind> = BTreeMap::new();
        groups.insert(ctx_name.to_string(), vec![0]);
        kinds.insert(ctx_name.to_string(), UnitKind::Context);
        for (name, pf) in bundles {
            let idx = parsed.len();
            parsed.push(pf);
            groups.entry(name.to_string()).or_default().push(idx);
            kinds.insert(name.to_string(), UnitKind::Commons);
        }
        let mut unit_uses: HashMap<String, Vec<String>> = HashMap::new();
        unit_uses.insert(
            ctx_name.to_string(),
            ctx_uses.iter().map(|s| s.to_string()).collect(),
        );
        Scenario {
            parsed,
            groups,
            kinds,
            unit_uses,
        }
    }

    #[test]
    fn zero_bundles_when_uses_reaches_no_messages_commons() {
        let Scenario {
            parsed,
            groups,
            kinds,
            unit_uses,
        } = scenario("app.web", &["app.other"], vec![]);
        assert!(matches!(
            detect_context_message_bundle("app.web", &unit_uses, &groups, &kinds, &parsed),
            ContextMessageBundle::None
        ));
    }

    #[test]
    fn zero_bundles_when_uses_is_empty() {
        let Scenario {
            parsed,
            groups,
            kinds,
            unit_uses,
        } = scenario("app.web", &[], vec![]);
        assert!(matches!(
            detect_context_message_bundle("app.web", &unit_uses, &groups, &kinds, &parsed),
            ContextMessageBundle::None
        ));
    }

    #[test]
    fn one_bundle_is_found_by_its_reference_block() {
        let bundle = commons_with_messages("app.msgs", "en", true);
        let Scenario {
            parsed,
            groups,
            kinds,
            unit_uses,
        } = scenario("app.web", &["app.msgs"], vec![("app.msgs", bundle)]);
        let found = detect_context_message_bundle("app.web", &unit_uses, &groups, &kinds, &parsed);
        let ContextMessageBundle::One(info) = found else {
            panic!("expected exactly one bundle");
        };
        assert_eq!(info.commons, "app.msgs");
        assert_eq!(info.source_path, PathBuf::from("app/msgs.bynk"));
    }

    #[test]
    fn a_bundle_missing_its_reference_block_is_not_counted() {
        // Not a `@reference` block — already diagnosed elsewhere
        // (`bynk.messages.missing_reference`); this function simply doesn't
        // count it, rather than compounding an already-reported error.
        let bundle = commons_with_messages("app.msgs", "en", false);
        let Scenario {
            parsed,
            groups,
            kinds,
            unit_uses,
        } = scenario("app.web", &["app.msgs"], vec![("app.msgs", bundle)]);
        assert!(matches!(
            detect_context_message_bundle("app.web", &unit_uses, &groups, &kinds, &parsed),
            ContextMessageBundle::None
        ));
    }

    #[test]
    fn two_bundles_report_both_commons_names() {
        let a = commons_with_messages("app.msgs_a", "en", true);
        let b = commons_with_messages("app.msgs_b", "en", true);
        let Scenario {
            parsed,
            groups,
            kinds,
            unit_uses,
        } = scenario(
            "app.web",
            &["app.msgs_a", "app.msgs_b"],
            vec![("app.msgs_a", a), ("app.msgs_b", b)],
        );
        let found = detect_context_message_bundle("app.web", &unit_uses, &groups, &kinds, &parsed);
        let ContextMessageBundle::Many(names) = found else {
            panic!("expected two bundles");
        };
        let mut names = names;
        names.sort();
        assert_eq!(
            names,
            vec!["app.msgs_a".to_string(), "app.msgs_b".to_string()]
        );
    }

    #[test]
    fn a_commons_reached_only_transitively_is_not_counted() {
        // `app.web` uses `app.mid`, which itself uses the bundle — `uses` is
        // one level, not transitive (message-bundles' own established rule),
        // so this must still report `None`.
        let bundle = commons_with_messages("app.msgs", "en", true);
        let mut mid = context_using("app.mid", &["app.msgs"]);
        // `app.mid` needs to be a commons for this scenario to be legal, but
        // `context_using` builds a Context — for this narrow test only the
        // `uses` *resolution* (does app.web's own direct list reach the
        // bundle) matters, and app.web's own list never names `app.msgs`
        // directly, so the unit kind of the intermediate is irrelevant.
        mid.set_kind(UnitKind::Commons);
        let Scenario {
            mut parsed,
            mut groups,
            mut kinds,
            unit_uses,
        } = scenario("app.web", &["app.mid"], vec![("app.msgs", bundle)]);
        let mid_idx = parsed.len();
        parsed.push(mid);
        groups.insert("app.mid".to_string(), vec![mid_idx]);
        kinds.insert("app.mid".to_string(), UnitKind::Commons);
        assert!(matches!(
            detect_context_message_bundle("app.web", &unit_uses, &groups, &kinds, &parsed),
            ContextMessageBundle::None
        ));
    }
}

/// #696: returns the `parsed` index of the owning file alongside the `consumes`
/// clause span, so the caller can attribute the diagnostic to that file.
pub fn consumes_span_of(
    parsed: &[ParsedFile],
    indices: &[usize],
    target: &str,
) -> Option<(usize, Span)> {
    for &i in indices {
        for c in parsed[i].consumes() {
            if c.target.joined() == target {
                return Some((i, c.span));
            }
        }
    }
    None
}

/// #696: returns the `parsed` index of the owning file alongside the alias span,
/// so the caller can attribute the diagnostic to that file.
pub fn parsed_alias_span(
    parsed: &[ParsedFile],
    indices: &[usize],
    alias: &str,
) -> Option<(usize, Span)> {
    for &i in indices {
        for c in parsed[i].consumes() {
            if let Some(a) = &c.alias
                && a.name == alias
            {
                return Some((i, a.span));
            }
        }
    }
    None
}

/// A type imported into a context via `consumes`. Carries enough metadata for
/// the checker and emitter to enforce / express visibility.
#[derive(Debug, Clone)]
pub struct ConsumedType {
    pub owning_context: String,
    pub visibility: Visibility,
}

/// #1925: every pair of top-level declarations sharing one name, in one
/// context, against the rule that a unit's services, agents, providers,
/// functions, assets, types and events share one namespace — the scope of the
/// emitted TypeScript module. Capabilities and actors keep their own.
#[cfg(test)]
mod value_namespace_tests {
    use super::*;
    use crate::testkit::analyse;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Kind {
        Fn,
        Type,
        Event,
        Asset,
        Embed,
        Const,
        Service,
        Agent,
        Provider,
        Capability,
        Actor,
    }

    const ALL: [Kind; 11] = [
        Kind::Fn,
        Kind::Type,
        Kind::Event,
        Kind::Asset,
        Kind::Embed,
        Kind::Const,
        Kind::Service,
        Kind::Agent,
        Kind::Provider,
        Kind::Capability,
        Kind::Actor,
    ];

    /// The kind a declaration names, and so the side of the rule it takes.
    /// Exhaustive on purpose: a new declaration kind does not compile here
    /// until it is placed in or out of the value namespace (and in [`ALL`]).
    fn kind_of(item: &CommonsItem) -> Option<Kind> {
        match item {
            CommonsItem::Fn(_) => Some(Kind::Fn),
            CommonsItem::Type(_) => Some(Kind::Type),
            CommonsItem::Event(_) => Some(Kind::Event),
            CommonsItem::Asset(_) => Some(Kind::Asset),
            CommonsItem::Embed(_) => Some(Kind::Embed),
            CommonsItem::Const(_) => Some(Kind::Const),
            CommonsItem::Service(_) => Some(Kind::Service),
            CommonsItem::Agent(_) => Some(Kind::Agent),
            CommonsItem::Provider(_) => Some(Kind::Provider),
            CommonsItem::Capability(_) => Some(Kind::Capability),
            CommonsItem::Actor(_) => Some(Kind::Actor),
            // Keyed by locale tag, in a commons only: it names nothing.
            CommonsItem::Messages(_) => None,
        }
    }

    fn shares_the_value_namespace(k: Kind) -> bool {
        !matches!(k, Kind::Capability | Kind::Actor)
    }

    /// A declaration of `kind` named `n`. A provider brings the capability it
    /// provides, under a name no other snippet uses.
    fn decl(kind: Kind, n: &str) -> String {
        match kind {
            Kind::Fn => format!("fn {n}() -> Int {{\n  1\n}}\n"),
            Kind::Type => format!("type {n} = {{ n: Int }}\n"),
            Kind::Event => format!("event {n} = {{ n: Int }}\n"),
            Kind::Asset => format!("asset {n} = \"assets/x.json\"\n"),
            Kind::Embed => format!("embed {n} = \"embeds/x.txt\"\n"),
            Kind::Const => format!("const {n}: Int = 1\n"),
            Kind::Service => {
                format!(
                    "service {n} {{\n  on call() -> Effect[Int] by Caller {{\n    Effect.pure(1)\n  }}\n}}\n"
                )
            }
            Kind::Agent => format!(
                "agent {n} {{\n  key id: String\n\n  store hits: Cell[Int]\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
            ),
            Kind::Provider => format!(
                "capability ProbeCap {{\n  fn go() -> Effect[Int]\n}}\n\nprovides ProbeCap = {n} {{\n  fn go() -> Effect[Int] {{\n    Effect.pure(1)\n  }}\n}}\n"
            ),
            Kind::Capability => format!("capability {n} {{\n  fn go() -> Effect[Int]\n}}\n"),
            Kind::Actor => {
                format!("actor {n} {{ auth = Bearer(secret = \"S\"), identity = ProbeId }}\n")
            }
        }
    }

    const HEADER: &str = "context app\n\ntype ProbeId = opaque String\n\n";

    #[test]
    fn each_snippet_declares_its_kind() {
        for k in ALL {
            let src = format!("{HEADER}{}", decl(k, "Thing"));
            let tokens = bynk_syntax::lexer::tokenize(&src).expect("lexes");
            let unit = bynk_syntax::parser::parse_unit(&tokens, &src).expect("parses");
            let bynk_syntax::ast::SourceUnit::Context(c) = unit else {
                panic!("a context")
            };
            assert!(
                c.items.iter().any(|i| kind_of(i) == Some(k)),
                "the {k:?} snippet declares no {k:?}"
            );
        }
    }

    #[test]
    fn every_pair_of_kinds_against_the_value_namespace() {
        for (x, &a) in ALL.iter().enumerate() {
            for &b in &ALL[x + 1..] {
                // Both declaration orders, under both casings.
                for (first, second) in [(a, b), (b, a)] {
                    for n in ["thing", "Thing"] {
                        // A constant's name is upper-camel or it is also
                        // `bynk.resolve.const_name_case`; one casing suffices.
                        if n == "thing" && (a == Kind::Const || b == Kind::Const) {
                            continue;
                        }
                        let src = format!("{HEADER}{}\n{}", decl(first, n), decl(second, n));
                        let r = analyse(&[
                            ("app/main.bynk", &src),
                            ("assets/x.json", "{}"),
                            ("embeds/x.txt", "x"),
                        ]);
                        let cats = r.error_categories();
                        if shares_the_value_namespace(a) && shares_the_value_namespace(b) {
                            let want = if matches!((a, b), (Kind::Type, Kind::Event)) {
                                "bynk.resolve.duplicate_type"
                            } else {
                                "bynk.resolve.name_conflict"
                            };
                            assert_eq!(cats, vec![want], "{first:?} then {second:?} `{n}`");
                        } else {
                            assert!(
                                cats.is_empty(),
                                "{first:?} then {second:?} `{n}` should check clean: {cats:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// A context split across files is one namespace: the conflict is found
    /// whichever file declares which, and reported in the service's file.
    #[test]
    fn a_split_context_is_one_namespace() {
        for (svc_file, asset_file) in [("a.bynk", "z.bynk"), ("z.bynk", "a.bynk")] {
            let svc = format!("context app\n\n{}", decl(Kind::Service, "api"));
            let asset = format!("context app\n\n{}", decl(Kind::Asset, "api"));
            let svc_path = format!("app/{svc_file}");
            let asset_path = format!("app/{asset_file}");
            let r = analyse(&[
                (svc_path.as_str(), svc.as_str()),
                (asset_path.as_str(), asset.as_str()),
                ("assets/x.json", "{}"),
            ]);
            assert_eq!(r.error_categories(), vec!["bynk.resolve.name_conflict"]);
            let d = &r.analysis.errors[0];
            assert!(
                d.source_path
                    .as_deref()
                    .is_some_and(|p| p.ends_with(svc_file)),
                "reported in the service's file: {:?}",
                d.source_path
            );
        }
    }

    /// Two bodied providers of different capabilities under one name each
    /// emit a class of that name.
    #[test]
    fn two_providers_under_one_name_conflict() {
        let src = "context app\n\ncapability A {\n  fn go() -> Effect[Int]\n}\n\ncapability B {\n  fn go() -> Effect[Int]\n}\n\nprovides A = Impl {\n  fn go() -> Effect[Int] {\n    Effect.pure(1)\n  }\n}\n\nprovides B = Impl {\n  fn go() -> Effect[Int] {\n    Effect.pure(2)\n  }\n}\n";
        let r = analyse(&[("app/main.bynk", src)]);
        assert_eq!(r.error_categories(), vec!["bynk.resolve.name_conflict"]);
    }
}

/// #2073 review: a borrowed type's body resolves in its declaring context's
/// view, so the contract table hashes the shape the wire carries.
#[cfg(test)]
mod contract_types_tests {
    use crate::testkit::analyse;

    const ORDER: &str = "context shop.order\n\nexports transparent { Order }\n\ntype Region = enum { Domestic, International }\n\ntype Order = { id: String, region: Region }\n";
    const POST: &str = "context shop.post\n\nexports transparent { Parcel }\n\ntype Region = enum { North, South }\n\ntype Parcel = { ref: String, region: Region }\n";
    const LEDGER: &str = "context shop.ledger\n\nconsumes shop.order\nconsumes shop.post\n\ntype Region = enum { Here, There }\n\nservice orderId {\n  on call(o: Order) -> Effect[String] by Caller {\n    o.id\n  }\n}\n\nservice parcelRef {\n  on call(p: Parcel) -> Effect[String] by Caller {\n    p.ref\n  }\n}\n";

    fn normal_form(service: &str) -> String {
        let a = analyse(&[
            ("shop/order.bynk", ORDER),
            ("shop/post.bynk", POST),
            ("shop/ledger.bynk", LEDGER),
        ]);
        a.assert_clean();
        let info = &a.analysis.boundary_info["shop.ledger"];
        let svc = crate::resolver::cross_context_service_for(service, &info.services[service])
            .expect("an `on call` service");
        crate::contract::service_normal_form(&svc, &info.types)
    }

    /// #2087: a qualified key reads as its declaration's own name wherever a
    /// type is shown to a user. `Ty::display` is the renderer behind every
    /// checker diagnostic that names a type.
    #[test]
    fn a_qualified_key_displays_as_its_declarations_name() {
        use super::{display_type_name, display_type_names_in};
        assert_eq!(display_type_name("shop_order__Code"), "Code");
        assert_eq!(display_type_name("shop_ledger__shop_order__Code"), "Code");
        assert_eq!(display_type_name("Code"), "Code");
        assert_eq!(display_type_name("My__Thing"), "My__Thing");
        assert_eq!(display_type_name("shop_order__lower"), "shop_order__lower");
        assert_eq!(
            display_type_names_in("orderId(o: Order{code: shop_order__Code(String)})"),
            "orderId(o: Order{code: Code(String)})"
        );
        let tys = crate::checker::Types::default();
        let key = tys.intern(crate::checker::Ty::Named {
            name: "shop_order__Code".to_string(),
            kind: crate::checker::NamedKind::Opaque(bynk_syntax::ast::BaseType::String),
            args: Vec::new(),
        });
        assert_eq!(tys.display(key), "Code");
        let listed = tys.intern(crate::checker::Ty::List(key));
        assert_eq!(tys.display(listed), "List[Code]");
    }

    #[test]
    fn a_borrowed_record_names_its_own_contexts_field_type() {
        let order = normal_form("orderId");
        assert!(
            order.contains("Domestic") && !order.contains("Here") && !order.contains("North"),
            "{order}"
        );
        let parcel = normal_form("parcelRef");
        assert!(
            parcel.contains("North") && !parcel.contains("Here") && !parcel.contains("Domestic"),
            "{parcel}"
        );
    }
}
