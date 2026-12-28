//! #611 (ADR 0190): hover's resolution ladder, as one pure function.
//!
//! #2520: lives in `bynk-ide` so the language server and `bynk mcp` render the
//! same answer.
//!
//! `Backend::hover` is transport — it resolves the cursor position, gathers the
//! round's tables and the live buffer, and packages the result as an LSP
//! `Hover`. The *order* the rungs are tried in is the behaviour: #611's gap B was
//! a fall-through bug, where a rung that resolved the offset correctly but
//! rendered nothing let a later, name-matching rung answer instead — a
//! confidently wrong hover. That order lives here, once, so a test can **pin** it
//! rather than replicate it (a replica agrees with the original only until
//! someone reorders one of them).
//!
//! Two text sources, deliberately: the index rungs read the round's **analysed
//! snapshot** (the tables' spans index into it), while the lexical rungs read the
//! **live buffer**, which is what makes hover work mid-edit. They diverge while
//! the user types, so the ladder keeps them distinct rather than assuming one.
//!
//! The rungs, in trial order (see [`hover_content`]'s inline numbering):
//! 1. the binding index — a resolved symbol reference, described from its
//!    defining file (a resolved `Service` gets a #855 wire-contract appendix);
//! 2. a `store` field operation;
//! 3. a local/param/`self`;
//! 4. #855: a handler's HEADER (`on`, the method/kind token, the route
//!    literal) — guarded to that byte range so it cannot shadow rung 1;
//!    4b. #2460: a doc-comment `[Name]` link — the cursor inside a doc-link
//!    candidate span previews the link's target, resolved as the link itself
//!    is (#2454: the attached declaration's own parts first), or says it is
//!    ambiguous or unresolved;
//!    guarded to doc-link spans, which hold no index reference, so it cannot
//!    shadow rung 1;
//! 5. #1885: a unit name — the header's, or a `uses`/`consumes`/suite target —
//!    shown with the unit's module doc (lexical, first live-buffer rung);
//! 6. a top-level declaration by name;
//! 7. the `key`/`store` contextual keywords and agent-state references;
//! 8. a handler-position `@cache` annotation;
//! 9. a `Recv.member` name-receiver access;
//! 10. a project-wide name scan;
//! 11. the embedded first-party sources.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bynk_check::checker::Types;
use bynk_check::index::SymbolKind;
use bynk_syntax::span::Span;

use crate::index_queries::{DocLinkResolution, resolve_doc_link_in};

/// The analysed round's tables, positioned at the cursor.
pub struct HoverAnalysis<'a> {
    pub index: &'a bynk_check::index::ProjectIndex,
    /// Project-relative path → the analysed text.
    pub snapshots: &'a HashMap<PathBuf, String>,
    pub locals: &'a bynk_check::locals::FileLocals,
    pub expr_types: &'a bynk_check::expr_types::FileExprTypes,
    /// T3.6b (R4.1): the table `expr_types`' `TyId`s resolve against.
    pub tys: &'a Types,
    /// The cursor's file (project-relative) and its offset **into the snapshot**.
    pub rel: &'a Path,
    pub offset: usize,
    /// #2469: the round's capability paths, for the `given`-entry hover.
    pub capability_paths: &'a bynk_check::capability_paths::FileCapabilityPaths,
    /// #848: the round's project root — resolves a doc-link's `SiteRef` into
    /// a `file://` hover-Markdown target.
    pub project_root: &'a Path,
    /// #848: qualified unit name → its doc-comment intra-doc-link search
    /// order, for rung 1's doc-link rewrite.
    pub doc_scope: &'a HashMap<String, Vec<String>>,
    /// #855: qualified context/adapter unit name → the combined type table
    /// and service/agent tables the wire-contract peek needs.
    pub boundary_info: &'a HashMap<String, crate::ContextBoundaryInfo>,
    /// #855: how many **real** contexts/adapters this project has — computed
    /// once per round by the transport with
    /// `crate::wire_contract::real_context_count`, never re-derived here
    /// as a bare `boundary_info.len()` (see that function's doc: the
    /// synthetic toolchain `bynk` capability unit would otherwise count as a
    /// second "context" and `NoCrossContextReason::SingleContext` would
    /// almost never fire).
    pub context_count: usize,
    /// #4502: the round's recorded Analytics column mappings, by `<unit>.<Instance>`.
    pub analytics:
        &'a std::collections::BTreeMap<String, bynk_project::schema_registry::AnalyticsEntry>,
}

/// Everything the ladder reads.
pub struct HoverInput<'a> {
    /// The analysed round; `None` when the file is outside it — the lexical
    /// rungs still answer from the live buffer.
    pub analysis: Option<HoverAnalysis<'a>>,
    /// The **live** buffer and the cursor's offset into it; `None` when the
    /// document is not open — the index rungs still answer from the snapshot.
    pub doc: Option<(&'a str, usize)>,
    /// The cursor's file as the caller knows it: it is excluded from the
    /// cross-file declaration scan, which looks for the name *elsewhere*.
    /// `None` (a document with no file path) skips that scan.
    pub path: Option<&'a Path>,
    /// Content-ownership track (#1086): a pre-read `(path, content)` map for
    /// the project's `.bynk` files (the caller's overlay-then-disk sweep) —
    /// was a bare path list the resolution rungs below read from disk
    /// themselves. Every rung that reads project files (8's `resolve_label`,
    /// 9's `describe_symbol_cross_file`) takes this map directly now.
    pub files: Option<&'a HashMap<PathBuf, String>>,
}

/// What rung 1 describes an index key as. A unit (#4183) is described from every
/// file that declares it, since its module doc may sit in a sibling of the file
/// its definition is in, and says which file the definition is in; every other
/// kind is the declaration in its defining file.
fn describe_indexed(
    a: &HoverAnalysis<'_>,
    key: &bynk_check::index::SymbolKey,
    def_path: &Path,
    def_text: &str,
) -> Option<String> {
    if key.kind != SymbolKind::Unit {
        // #4393: an actor's description depends on the rest of its unit's files (a shadowing
        // `Sender`), so it sees every other file; the other kinds do not need them.
        let others: Vec<&str> = if key.kind == SymbolKind::Actor {
            a.snapshots
                .iter()
                .filter(|(p, _)| p.as_path() != def_path)
                .map(|(_, t)| t.as_str())
                .collect()
        } else {
            Vec::new()
        };
        return crate::symbols::describe_key_with(key.kind, def_text, &key.name, &others);
    }
    let mut siblings: Vec<(&PathBuf, &String)> = a
        .snapshots
        .iter()
        .filter(|(p, _)| p.as_path() != def_path)
        .collect();
    siblings.sort_by(|x, y| x.0.cmp(y.0));
    let sources = std::iter::once(def_text).chain(siblings.into_iter().map(|(_, t)| t.as_str()));
    let described = crate::symbols::describe_unit(sources, &key.name)?;
    let file = def_path.to_string_lossy().replace('\\', "/");
    // After the fenced `<kind> <name>` line, before the module doc.
    Some(match described.find("\n```\n") {
        Some(at) => {
            let (head, rest) = described.split_at(at + 5);
            format!("{head}\nDeclared in `{file}`.\n{rest}")
        }
        None => format!("{described}\nDeclared in `{file}`.\n"),
    })
}

/// What a resolved key's hover gains after everything `describe_symbol` rendered. This changes only the
/// *tail* of what rung 1 already returns `Some` for, never whether it answers.
///
/// - #855: a `Service` symbol (the declaration's own name, or a cross-context/test-service call site, which
///   both record this kind, see `bynk-check/src/symbols.rs`) gets its wire contract.
/// - #4453: a record `Field` of a type a plain-JSON route writes says which shape it takes there.
fn with_kind_appendix(
    content: String,
    a: &HoverAnalysis<'_>,
    key: &bynk_check::index::SymbolKey,
    def_path: &Path,
    def_text: &str,
) -> String {
    match key.kind {
        SymbolKind::Service => match wire_contract_for_service_key(a, key, def_path, def_text) {
            Some(model) => format!("{content}{}", wire_contract_appendix(&model)),
            None => content,
        },
        SymbolKind::Field => {
            let split = key.name.split_once('.');
            let plain = split.and_then(|(ty, field)| {
                crate::plain_shape::field_section(ty, field, a.boundary_info)
            });
            let column = split.and_then(|(ty, field)| {
                crate::analytics_tooling::column_section(ty, field, a.analytics)
            });
            // #3806, slice 6: an inline length bound on a collection or `Bytes` field.
            let bound = split.and_then(|(ty, field)| {
                crate::length_bound::field_section(ty, field, def_text, a.boundary_info)
            });
            format!(
                "{content}{}{}{}",
                bound.unwrap_or_default(),
                plain.unwrap_or_default(),
                column.unwrap_or_default()
            )
        }
        _ => content,
    }
}

/// Rung 1a: a `given` entry's capability path (#2469), a dataset placeholder
/// (#4451), or (#3959) a binding's parameter name, `given St|ore = Sessions`.
fn fallback_section(a: &HoverAnalysis<'_>, input: &HoverInput<'_>) -> Option<String> {
    capability_path_section(a)
        .or_else(|| dataset_hover(input))
        .or_else(|| binding_param_section(a))
}

/// The appendices of an indexed declaration's hover: its kind's (`with_kind_appendix`)
/// and (#3959) a call's bindings.
fn with_appendices(
    content: String,
    a: &HoverAnalysis<'_>,
    key: &bynk_check::index::SymbolKey,
    path: &std::path::Path,
    text: &str,
) -> String {
    with_call_bindings(with_kind_appendix(content, a, key, path, text), a)
}

/// #3959: the hover for a binding's parameter name, `given St|ore = Sessions`.
fn binding_param_section(a: &HoverAnalysis<'_>) -> Option<String> {
    let text = a.snapshots.get(a.rel)?;
    let (callee, b) = crate::binding_hover::binding_param_at(text, a.offset)?;
    Some(crate::binding_hover::binding_param_hover(&callee, &b))
}

/// #3959: a call's bindings, appended to its function's description.
fn with_call_bindings(content: String, a: &HoverAnalysis<'_>) -> String {
    let bindings = a
        .snapshots
        .get(a.rel)
        .and_then(|text| crate::binding_hover::call_bindings_at(text, a.offset));
    match bindings {
        Some(b) => format!(
            "{content}\n\n{}",
            crate::binding_hover::bindings_section(&b)
        ),
        None => content,
    }
}

/// #4451: a `{dataset}` placeholder in an Analytics SQL literal names its table.
fn dataset_hover(input: &HoverInput<'_>) -> Option<String> {
    let (text, offset) = input.doc?;
    crate::analytics_tooling::dataset_hover_at(text, offset)
}

/// `content` with [`used_name_note`] appended when there is one.
fn with_used_name_note(
    content: String,
    a: &HoverAnalysis<'_>,
    key: &bynk_check::index::SymbolKey,
) -> String {
    match used_name_note(a, key) {
        Some(note) => format!("{content}\n\n{note}"),
        None => content,
    }
}

/// #4045: a name a `uses` clause renames or qualifies (`YStatus`, `Y.Status`) says
/// which declaration it is and where from, since the spelling in the file is not
/// the one the commons declares.
fn used_name_note(a: &HoverAnalysis<'_>, key: &bynk_check::index::SymbolKey) -> Option<String> {
    let (at, site) = a.index.symbol_at(a.rel, a.offset)?;
    let written = a.snapshots.get(a.rel)?.get(site.span.range())?;
    // A member's key is the compound `Type.member` but it is written as its own name, which is not a
    // rename (#4980: a `store` field's use hovered "`f` is `Agent.f`").
    let spelled = if key.kind == bynk_check::index::SymbolKind::Unit {
        key.name.as_str()
    } else {
        crate::index_queries::key_segment(&key.name)
    };
    (at == key && written != key.name && written != spelled)
        .then(|| format!("`{written}` is `{}` of `{}`", key.name, key.unit))
}

/// #4035: the name after `violates` in a refusal claim: the declaration that refuses, with its
/// predicate. Read ahead of the locals rung, which would take it for a name in scope.
fn violates_hover(a: &HoverAnalysis<'_>) -> Option<String> {
    let text = a.snapshots.get(a.rel)?;
    crate::violates::describe_at(text, a.offset, Some(a.snapshots))
}

/// A bare keyword's one-line doc, the string of a `@name("…")` / `@discriminator("…")`
/// annotation (#3975), or a `Decimal` literal pattern (#3973), where the cursor is on no
/// identifier.
fn describe_keyword_or_wire_annotation(text: &str, offset: usize) -> Option<String> {
    crate::symbols::describe_keyword_at(text, offset)
        .map(str::to_string)
        .or_else(|| crate::wire_names::describe_wire_annotation_at(text, offset))
        .or_else(|| crate::decimal_patterns::describe_at(text, offset))
}

/// The hover Markdown for the cursor, or `None` when no rung resolves it.
///
/// The rung order is the contract; see the module doc. Each rung is tried in
/// turn and the first `Some` wins.
pub fn hover_content(input: &HoverInput<'_>) -> Option<String> {
    if let Some(a) = &input.analysis {
        let tys = a.tys;
        // 1. v0.25: binding-index path — a resolved symbol reference, described
        //    from its *defining* file (names are unique per file, so the per-file
        //    lookup is exact). Binding-correct: a duplicate name in another unit
        //    describes the bound declaration, not the first name match.
        //
        //    v0.166 (ADR 0191): every `SymbolKind` now has a renderer arm, so a
        //    resolved key is answered here rather than falling through to a name
        //    match below. The `Some` guard remains — it is what a new kind added
        //    without an arm would fall through, silently, which is how
        //    `Method`/`CapabilityOp` came to render the wrong declaration.
        if let Some((key, def)) = crate::index_queries::definition_at(a.index, a.rel, a.offset)
            && let Some(def_text) = a.snapshots.get(&def.path)
            && let Some(content) = describe_indexed(a, key, &def.path, def_text)
        {
            // #848: rewrite any resolvable intra-doc link in the rendered
            // doc comment into a Markdown link, scoped to `key.unit` (the
            // declaring unit doc-link resolution searches from).
            let ctx = crate::index_queries::DocLinkContext {
                path: &def.path,
                text: def_text,
                attached: def.span.start,
                locals: a.locals.get(&def.path).map_or(&[], |l| l.as_slice()),
            };
            let content = crate::doc_link_urls::linkify_doc_links(
                &content,
                a.index,
                a.doc_scope,
                a.project_root,
                a.snapshots,
                &key.unit,
                Some(&ctx),
            );
            let content = with_appendices(content, a, key, &def.path, def_text);
            return Some(with_capability_path(
                with_used_name_note(content, a, key),
                a,
            ));
        }
        // 1a. #2469: a `given` entry whose capability rung 1 could not describe
        //    still explains why the declaration needs it.
        if let Some(section) = fallback_section(a, input) {
            return Some(section);
        }
        // 2. #611 (gap C): a `store` field's operation (`items.put(…)`), and (#4036) the
        //    terminal of a `Map`/`Log` pipeline. A structural match on the enclosing agent's
        //    declared field, so it outranks the locals rung below, which guesses by name in
        //    scope; a local shadowing the field makes this an ordinary value method.
        if let Some(content) = store_op_hover(a).or_else(|| violates_hover(a)) {
            return Some(content);
        }
        // 2b. #2839: the `?` of an `Option`; #4363: an interpolation hole's delimiters.
        //     Ahead of the locals rung, which would otherwise describe the operand the
        //     `?` abuts.
        if let Some(content) = operator_hover(a, tys) {
            return Some(content);
        }
        // 3. v0.122 (slice 1): a local / parameter → its inferred type, and
        //    `self` → its receiver/agent type. Both read the retained analysis
        //    tables and run before the lexical fallback, which knows only
        //    declarations by name.
        if let Some(text) = a.snapshots.get(a.rel) {
            let local = a
                .locals
                .get(a.rel)
                .and_then(|locals| crate::locals_nav::describe_local_at(locals, text, a.offset))
                .or_else(|| {
                    let entries = a.expr_types.get(a.rel)?;
                    crate::symbols::describe_self_at(text, a.offset, entries, tys)
                });
            if let Some(content) = local {
                // #2854: an HTTP handler's typed `query` also lists the keys it
                // reads off the query string, their types and defaults.
                if let Some(section) = param_section(a, text) {
                    return Some(format!("{content}\n\n{section}"));
                }
                return Some(content);
            }
        }
        // 3a. #2683, #2711: the `within` of `e.within(d)` or the `race` of
        //     `a.race(b)` on an `Effect`; #3894: the `outcome` of a service call.
        if let Some(text) = a.snapshots.get(a.rel)
            && let Some(entries) = a.expr_types.get(a.rel)
            && let Some(content) =
                crate::call_outcome::describe_member_at(text, a.offset, entries, tys)
        {
            return Some(content);
        }
        // 4. #855: the handler HEADER — the `on` keyword, the HTTP method /
        //    handler-kind token, and any route string literal. No earlier rung
        //    (nor any later lexical one) ever answers here today: `GET` lexes
        //    as a bare `Ident` with no index symbol, and no top-level
        //    declaration is named after it. Guarded to the header's own byte
        //    range — from the handler's span start up to (but excluding) its
        //    first param's span start, or its body's span start with no
        //    params — which contains only tokens that are never an index
        //    symbol, so this rung is provably unable to shadow rung 1's
        //    resolution of, say, a param's *type* name (`client: ClientId`),
        //    which always sits past that boundary. See `header_handler_at`.
        if let Some(content) = handler_header_hover(a, tys) {
            return Some(content);
        }
        // 4b. #2460: the cursor inside a doc-comment `[Name]` link previews
        //     its target — `describe_symbol` of the resolved key, exactly as
        //     hovering the name in code would — or reports it unresolved.
        //     Doc-link spans are comment text, which no index reference or
        //     local covers, so this cannot shadow rungs 1-4.
        if let Some(text) = a.snapshots.get(a.rel)
            && let Some(content) = doc_link_hover(a, text)
        {
            return Some(content);
        }
    }

    // The remaining rungs are lexical, over the **live** buffer.
    let (text, offset) = input.doc?;
    let Some((name, span)) = identifier_at(text, offset) else {
        // v0.121 (ADR 0156): the mechanical coverage test requires every
        // lowercase-initial keyword to have *a* hover path. A bare keyword token
        // (`requires`, `suite`, …) never resolves as an identifier above, so it
        // falls here — its one-line `keywords` registry doc, the same text
        // completion shows. Richer per-declaration hover is `describe_symbol`'s
        // job, not this fallback's.
        return describe_keyword_or_wire_annotation(text, offset);
    };
    // 5. #1885: a unit name — the file's own header name, or a `uses` /
    //    `consumes` / suite target path — shows the unit's module doc. Guarded
    //    to those names' byte ranges, which hold only unit-path segments and
    //    never an index symbol, so it cannot shadow rung 1; and it runs before
    //    the bare-name rungs below, which would otherwise answer a segment
    //    (`model` in `uses compat.model`) with any declaration named `model`.
    //    A context's doc may live in a sibling file, so the search covers the
    //    project's other files: the caller's content map, or else the analysed
    //    round's snapshots, in path order so the answer is deterministic.
    let mut others: Vec<(&PathBuf, &str)> = match (input.files, &input.analysis) {
        (Some(files), _) => files.iter().map(|(p, t)| (p, t.as_str())).collect(),
        (None, Some(a)) => a
            .snapshots
            .iter()
            .filter(|(p, _)| p.as_path() != a.rel)
            .map(|(p, t)| (p, t.as_str()))
            .collect(),
        (None, None) => Vec::new(),
    };
    others.sort_by(|a, b| a.0.cmp(b.0));
    // #2223: `money.currency`, where `money` is a dependency alias, is the
    // dependency's `currency`: describe it from that package's files and say
    // where it comes from.
    if let Some(content) = describe_dependency_unit(input, text, span.start, &others) {
        return Some(content);
    }
    let others: Vec<&str> = others.into_iter().map(|(_, t)| t).collect();
    if let Some(content) =
        crate::symbols::describe_unit_at(text, span.start, others.iter().copied())
    {
        return Some(content);
    }
    // 5a. #2137, #3877: the contextual `advance`, and the queue `delivery` section.
    if let Some(content) = crate::symbols::describe_contextual_word_at(text, span.start) {
        return Some(content);
    }
    // 5a. Queue-batch-handler track (#3882): the `on batch` surface: `batch`, `retry`, an
    //    element's fields, a test's `svc.batch` and its outcome's fields.
    if let Some(content) = crate::queue_batch::describe_batch_at(text, span.start, input.files) {
        return Some(content);
    }
    // 5a. #3191: the contextual `by` of an actor clause (an ordinary `by` name
    //    keeps its own hover, which resolved above).
    if let Some(content) = crate::symbols::describe_by_at(text, span.start) {
        return Some(content);
    }
    // 5a. Constrained generics slice 1: the contextual `derives` of a type's
    //    `derives Ord` clause, and a constraint name in a bound or that clause.
    if let Some(content) = crate::symbols::describe_derives_at(text, span.start) {
        return Some(content);
    }
    if let Some(content) = crate::symbols::describe_constraint_at(text, span.start) {
        return Some(content);
    }
    // 5a. #2640: the contextual `par` of a `par { … }` binding block.
    if let Some(content) = crate::symbols::describe_par_at(text, span.start) {
        return Some(content);
    }
    // 5a'. #2618: the contextual `private` modifier before a declaration.
    if let Some(content) = crate::symbols::describe_private_at(text, span.start) {
        return Some(content);
    }
    // 5a'''. #3984: the `tests` of a `commons x.y for tests` header.
    if let Some(content) = crate::symbols::describe_test_only_at(text, span.start) {
        return Some(content);
    }
    // 5a''. #2841, #3927: the contextual `fixture` of a suite fixture, or `template`.
    if let Some(content) = crate::symbols::describe_template_or_fixture_at(text, span.start) {
        return Some(content);
    }
    // 5b. #2136: a `schedule` / `message` address in a `system`-tier case,
    //    which runs through the Worker's own entry point. Neither name is a
    //    declaration, so this shadows nothing.
    if let Some(content) =
        crate::symbols::describe_system_job_address_at(text, span.start, others.iter().copied())
    {
        return Some(content);
    }
    // 5b. #2134: a suite's or case's `env { … }` clause — the `env` word or an
    //    entry's name. Guarded to those byte ranges, which hold no index
    //    symbol, so it cannot shadow rung 1.
    if let Some(content) = crate::symbols::describe_env_at(text, span.start) {
        return Some(content);
    }
    // 5c'. #2138: `run.id` in a case body that hasn't bound its own `run`.
    if let Some(content) = crate::symbols::describe_run_id_at(text, span.start) {
        return Some(content);
    }
    // 5c. #2135: a reserved call-site principal (`by Nobody`/`Forged`/`Stale`/`Expired`)
    //    — no declaration, so nothing below would answer it.
    if let Some(content) = crate::symbols::describe_reserved_principal_at(text, span.start) {
        return Some(content);
    }
    // 6. A top-level declaration in this file (fast path).
    if let Some(content) = crate::symbols::describe_symbol(text, &name) {
        return Some(content);
    }
    // 7. v0.137.0 (ADR 0161) + #611 (gap A): the `key`/`store` contextual
    //    keywords, the agent state fields they declare, and — since #611 — a
    //    *reference* to one from the agent's body. Single-file-local, so it
    //    resolves before any project-wide scan.
    if let Some(content) = crate::symbols::describe_agent_state_at(text, span.start) {
        return Some(content);
    }
    // 8. v0.140 (ADR 0163): a handler-position `@cache` annotation — not a symbol
    //    and no local, so it resolves here beside the agent state.
    if let Some(content) = crate::symbols::describe_handler_annotation_at(text, span.start) {
        return Some(content);
    }
    // 8b. #2686: an `@example` after a type's or field's refinement.
    if let Some(content) = crate::symbols::describe_refinement_example_at(text, span.start) {
        return Some(content);
    }
    // 9. v0.123 (slice 2, DECISION B): a `Recv.member` name-receiver access — a
    //    capability op (`Clock.now`), a refined/opaque `of`/`unsafe`, or a type
    //    static — via the same path signature help uses, over the project and the
    //    embedded surface. Before the cross-file / first-party name scans.
    //    #1888: a `Sum.Variant` callee hovers as the variant, with its doc.
    crate::symbols::qualified_callee_at(text, span)
        .and_then(|callee| {
            describe_variant_anywhere(text, input.files, |src| {
                crate::symbols::describe_variant_key(src, &callee)
            })
            .or_else(|| {
                crate::signature_help::resolve_label(&callee, text, input.files).map(|sig| {
                    // Only the D1 typed-read signature gets the column note, so a
                    // user's own `select` op never does.
                    let typed = crate::signature_help::is_typed_read_label(&callee, &sig);
                    format!(
                        "```bynk\n{sig}\n```{}",
                        if typed {
                            typed_read_columns(&callee, &text[span.end..], text, input.files)
                        } else {
                            String::new()
                        }
                    )
                })
            })
        })
        // 10. A project-wide scan (v1.1), then 11. the embedded first-party
        //    sources (slice 9) — so `uses`/`consumes` names resolve across
        //    file boundaries (§3.4) and stdlib/surface symbols surface too.
        //    Content-ownership track (#1086) slice 1: `describe_symbol_cross_file`
        //    now takes `input.files`'s content map directly — no more deriving
        //    a path list to hand it.
        .or_else(|| {
            input
                .files
                .zip(input.path)
                .and_then(|(content, path)| {
                    crate::symbols::describe_symbol_cross_file(content, path, &name)
                })
                .map(|(_other_path, desc)| desc)
        })
        // #1888: a bare variant name (`Circle(r)` in a pattern, `Dot` as a
        // value) hovers as its variant, after every declaration rung, so a
        // variant never shadows a type of the same name. Only a name exactly
        // one sum declares answers.
        .or_else(|| {
            describe_variant_anywhere(text, input.files, |src| {
                crate::symbols::describe_variant_named(src, &name)
            })
        })
        .or_else(|| crate::symbols::describe_firstparty_symbol(&name))
        // #2620: the ambient `unreachable`/`todo`, last, so a declaration of the
        // same name (which shadows the built-in) is answered by a rung above.
        .or_else(|| describe_ambient_builtin(&name, &text[span.end..]))
        // #2867: the `IsoDate` refinement predicate, in a `where` clause.
        .or_else(|| describe_iso_date_predicate(&name, &text[..span.start]))
}

/// #2839, #4363: the hover of a `?` on an `Option`, or of an interpolation hole's
/// own delimiters. Both read the buffer text and the expression types.
fn operator_hover(a: &HoverAnalysis<'_>, tys: &bynk_check::checker::Types) -> Option<String> {
    let text = a.snapshots.get(a.rel)?;
    // #3982: a suite file may have no retained expression types; a `?` in a case needs none.
    let entries = a.expr_types.get(a.rel).map_or(&[][..], |e| e.as_slice());
    crate::symbols::describe_question_at(text, a.offset, entries, tys)
        .or_else(|| crate::symbols::describe_interpolation_hole_at(text, a.offset, entries, tys))
}

/// A `store` field's operation hover (#611) and, on the terminal of a `Map`/`Log` pipeline
/// (#4036), a note on whether it reads every entry, under the signature when the terminal is
/// called directly on the field.
fn store_op_hover(a: &HoverAnalysis<'_>) -> Option<String> {
    let text = a.snapshots.get(a.rel)?;
    let locals = a.locals.get(a.rel).map_or(&[][..], |l| l.as_slice());
    let op = crate::symbols::describe_store_op_at(text, a.offset, locals);
    match crate::symbols::describe_scan_reads_at(text, a.offset, locals) {
        Some(note) => Some(op.map_or(note.clone(), |op| format!("{op}\n\n{note}"))),
        None => op,
    }
}

fn describe_cron_predicate(name: &str, before: &str) -> Option<String> {
    if name != "Cron" {
        return None;
    }
    let line = before.rsplit('\n').next().unwrap_or(before);
    (line.contains("where") || line.trim_end().ends_with("&&")).then(|| {
        "```bynk\nCron\n```\n\nA `String` refinement predicate: the value is a valid Cloudflare \
         cron schedule. Five fields (`minute hour day-of-month month day-of-week`) separated by \
         exactly one space; minute `0-59`, hour `0-23`, day of month `1-31` (also `L`, `W`), \
         month `1-12` or `JAN`-`DEC`, day of week `1-7` with `1` = Sunday, or `SUN`-`SAT` \
         (also `L`, `#`). `* , - /` work in every field. No seconds, year, `?` or `@daily`. \
         Schedules run in UTC. Checked at compile time for a literal, and at runtime by `.of`, \
         `Json.decode` and the HTTP boundary."
            .to_string()
    })
}

/// #855 rung 4 of [`hover_content`]: the hover of a handler's header, its wire contract.
/// Queue-batch-handler track (#3882): a batch handler's request is not its one parameter, so its
/// header reads as the handler form, not a wire contract.
fn handler_header_hover(a: &HoverAnalysis<'_>, tys: &Types) -> Option<String> {
    let text = a.snapshots.get(a.rel)?;
    let (service_name, handler) = header_handler_at(text, a.offset)?;
    let (unit, _) = crate::symbols::own_declaration_name(text)?;
    let info = a.boundary_info.get(&unit)?;
    if matches!(handler.kind, bynk_syntax::ast::HandlerKind::Batch) {
        return Some(crate::queue_batch::BATCH_HANDLER_DOC.to_string());
    }
    let expr_types = a.expr_types.get(a.rel).map(|v| v.as_slice()).unwrap_or(&[]);
    let model = crate::wire_contract::wire_contract_for_service(
        &unit,
        text,
        &service_name,
        &handler,
        info,
        expr_types,
        tys,
        a.context_count,
    )?;
    Some(with_cron_schedule(text, a.offset, &model))
}

/// #3873: on a cron handler's header, with the cursor inside the schedule's
/// string literal, the schedule's fields are named ahead of the wire contract.
fn with_cron_schedule(
    text: &str,
    offset: usize,
    model: &crate::wire_contract::WireContractModel,
) -> String {
    let contract = wire_contract_standalone(model);
    match describe_cron_schedule_literal(text, offset) {
        Some(fields) => format!("{fields}\n\n---\n\n{contract}"),
        None => contract,
    }
}

/// #3873: hover inside the string literal of `on schedule("…")`: the schedule's
/// five fields, named. `None` off a schedule literal or for an invalid schedule
/// (the checker reports that one).
pub(crate) fn describe_cron_schedule_literal(text: &str, offset: usize) -> Option<String> {
    let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
    let line = &text[line_start..line_end];
    let at = offset - line_start;
    let open = line.find("schedule(\"")? + "schedule(\"".len();
    let close = open + line[open..].find('"')?;
    if at < open - 1 || at > close {
        return None;
    }
    let fields = bynk_syntax::cron::describe_fields(&line[open..close])?;
    let rows: Vec<String> = fields
        .iter()
        .map(|(name, text)| format!("- {name}: `{text}`"))
        .collect();
    Some(format!(
        "```bynk\nschedule(\"{}\")\n```\n\nA cron schedule (UTC):\n\n{}",
        &line[open..close],
        rows.join("\n")
    ))
}

/// #2867: hover for the `IsoDate` predicate name after `where` or `&&`: its rule
/// and the `Instant` pairing the guide documents.
fn describe_iso_date_predicate(name: &str, before: &str) -> Option<String> {
    // #3873: the `Cron` predicate hovers the same way.
    if name == "Cron" {
        return describe_cron_predicate(name, before);
    }
    if name != "IsoDate" {
        return None;
    }
    let line = before.rsplit('\n').next().unwrap_or(before);
    (line.contains("where") || line.trim_end().ends_with("&&")).then(|| {
        "```bynk\nIsoDate\n```\n\nA `String` refinement predicate: the value is a calendar date, \
         exactly `YYYY-MM-DD` (years 0000 to 9999) and a date that exists \
         (`2028-02-29` is valid; `2026-02-29` and `2026-13-01` are not). \
         Checked at compile time for a literal, and at runtime by `.of`, `Json.decode` \
         and the HTTP boundary. `Instant.fromIso(\"\\(day)T00:00:00Z\")` is always \
         `Some` for such a value."
            .to_string()
    })
}

/// #2865: a `select[T]` / `firstAs[T]` call's hover names the statement the
/// compiler writes: `SELECT` then `T`'s fields, quoted, ahead of the literal
/// tail. Empty for any other callee, or when `T` is not a record found in the
/// project or the buffer.
fn typed_read_columns(
    callee: &str,
    after: &str,
    text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> String {
    use bynk_syntax::ast::{CommonsItem, SourceUnit, TypeBody};
    // #4099: `Ai.generateValue[T]` sends `T`'s JSON Schema, which the compiler derives.
    if callee == "Ai.generateValue" {
        return generate_value_schema(after, text, files);
    }
    if !(callee.ends_with(".select") || callee.ends_with(".firstAs")) {
        return String::new();
    }
    let Some(row) = after
        .strip_prefix('[')
        .and_then(|r| r.split(']').next())
        .map(str::trim)
        .filter(|r| !r.is_empty() && r.chars().all(|c| c.is_alphanumeric() || c == '_'))
    else {
        return String::new();
    };
    let mut cols = None;
    crate::completion::for_each_unit(text, files, |unit| {
        let items = match unit {
            SourceUnit::Commons(c) => &c.items,
            SourceUnit::Context(c) => &c.items,
            SourceUnit::Adapter(a) => &a.items,
            _ => return,
        };
        for item in items {
            if let CommonsItem::Type(t) = item
                && t.name.name == row
                && let TypeBody::Record(r) = &t.body
                && cols.is_none()
            {
                cols = Some(
                    r.fields
                        .iter()
                        .map(|f| format!("\"{}\"", f.name.name.replace('"', "\"\"")))
                        .collect::<Vec<_>>()
                        .join(", "),
                );
            }
        }
    });
    cols.map_or_else(String::new, |c| {
        format!("\n\nThe compiler writes `SELECT {c}` ahead of the literal.")
    })
}

/// The ambient built-ins with no declaration of their own, last, so a
/// declaration of the same name (which shadows the built-in) is answered by a
/// rung above: the fault built-ins (#2620) and the `HttpResult` type (#4536).
fn describe_ambient_builtin(name: &str, after: &str) -> Option<String> {
    describe_fault_builtin(name, after).or_else(|| describe_http_result(name))
}

/// #4536: hover for the built-in `HttpResult` type, which says it is
/// extensible ([`bynk_syntax::ast::HTTP_RESULT_EXTENSIBLE`]) in the words the
/// extensible first-party enums use.
fn describe_http_result(name: &str) -> Option<String> {
    (name == "HttpResult").then(|| {
        let mut out = "```bynk\nHttpResult[T]\n```\n\nA handler's HTTP answer: a status from the \
                       RFC 9110 vocabulary, with `T` the success body."
            .to_string();
        if bynk_syntax::ast::HTTP_RESULT_EXTENSIBLE {
            out.push_str(
                "\n\n**Extensible**: it may gain variants in a minor release, so a `match` on it needs a wildcard arm.",
            );
        }
        out
    })
}

/// #4099: the section a hover on `Ai.generateValue[T]` adds: the JSON Schema of `T` the call sends
/// the model, derived as the compiler derives it, or why `T` has none. `after` is the text after
/// the callee, which starts at the type argument. Read from the declarations in the project, so it
/// answers while the buffer does not check; a type argument that is not a bare name says nothing.
fn generate_value_schema(
    after: &str,
    text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> String {
    use bynk_syntax::ast::{Ident, TypeRef};
    let Some(name) = after
        .strip_prefix('[')
        .and_then(|r| r.split(']').next())
        .map(str::trim)
        .filter(|r| !r.is_empty() && r.chars().all(|c| c.is_alphanumeric() || c == '_'))
    else {
        return String::new();
    };
    let mut types: HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>> = HashMap::new();
    // The unit's own declarations first (the compiler reads the calling unit's type table), then
    // the project's for a name it does not declare.
    for scope in [None, files] {
        collect_type_decls(text, scope, &mut types);
    }
    if !types.contains_key(name) {
        return String::new();
    }
    let t = TypeRef::Named(Ident {
        name: name.to_string(),
        span: bynk_syntax::span::Span::default(),
    });
    match bynk_check::ai_schema::request_schema(&t, name, &types) {
        Ok(request) => {
            let pretty = serde_json::from_str::<serde_json::Value>(&request.schema)
                .and_then(|v| serde_json::to_string_pretty(&v))
                .unwrap_or(request.schema);
            let wrapped = if request.wrapped {
                format!(
                    " (`{name}` is not a record, so it is asked for as the one field of an object, `value`, and unwrapped)"
                )
            } else {
                String::new()
            };
            format!(
                "\n\n**Sent to the model** as a JSON Schema (`response_format`){wrapped}; the reply is decoded as `{name}`:\n\n```json\n{pretty}\n```"
            )
        }
        Err(why) => format!(
            "\n\n`{name}` has no JSON Schema, so the call is refused (`bynk.types.ai_value_shape`): `{}`: {}.",
            why.path, why.reason
        ),
    }
}

/// The type declarations of the units `text` (and `files`, when given) parse to, by name; a name
/// already in `types` keeps its first declaration.
fn collect_type_decls(
    text: &str,
    files: Option<&HashMap<PathBuf, String>>,
    types: &mut HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
) {
    use bynk_syntax::ast::{CommonsItem, SourceUnit};
    crate::completion::for_each_unit(text, files, |unit| {
        let items = match unit {
            SourceUnit::Commons(c) => &c.items,
            SourceUnit::Context(c) => &c.items,
            SourceUnit::Adapter(a) => &a.items,
            _ => return,
        };
        for item in items {
            if let CommonsItem::Type(t) = item {
                types
                    .entry(t.name.name.clone())
                    .or_insert_with(|| std::sync::Arc::new(t.clone()));
            }
        }
    });
}

/// #2620: hover for a call to the ambient `unreachable(…)` / `todo(…)`: the
/// signature (its type is `never returns`) and the registry's one-line doc.
fn describe_fault_builtin(name: &str, after: &str) -> Option<String> {
    let info = bynk_syntax::keywords::BUILTIN_FUNCTIONS
        .iter()
        .find(|k| k.word == name)?;
    after.trim_start().starts_with('(').then(|| {
        format!(
            "```bynk\n{name}(message: String) -> never returns\n```\n\n{}",
            info.meaning
        )
    })
}

/// #2469: the shortest path to the capability's use, when the cursor is on a
/// `given` entry the checker recorded one for.
fn capability_path_section(a: &HoverAnalysis<'_>) -> Option<String> {
    crate::capability_path::hover_section(
        &crate::capability_path::PathView {
            graphs: a.capability_paths,
            snapshots: a.snapshots,
            project_root: a.project_root,
            rel: a.rel,
        },
        a.offset,
    )
}

/// Rung 1's content with the capability path appended below the capability's
/// own description.
fn with_capability_path(content: String, a: &HoverAnalysis<'_>) -> String {
    match capability_path_section(a) {
        Some(section) => format!("{content}\n\n---\n\n{section}"),
        None => content,
    }
}

/// #2223: hover for a `uses`/`consumes` target written `<alias>.<unit>`: the
/// dependency unit's kind and module doc, from the dependency's own files,
/// and the package and alias it comes through. `files` are the project's
/// files with their paths (the content map, or the round's snapshots, which
/// are relative to the project root).
fn describe_dependency_unit(
    input: &HoverInput<'_>,
    text: &str,
    offset: usize,
    files: &[(&PathBuf, &str)],
) -> Option<String> {
    let written = crate::symbols::unit_name_at(text, offset)?;
    // The analysed round knows the project root; read its manifest from the
    // live content map, so an unsaved alias edit is honoured as the round
    // honours it.
    let empty = HashMap::new();
    let view = match &input.analysis {
        Some(a) => {
            crate::packages::DependencyView::for_root(a.project_root, input.files.unwrap_or(&empty))
        }
        None => input
            .files
            .and_then(crate::packages::DependencyView::from_files),
    }?;
    let target = view.resolve(&written)?;
    let root = input.analysis.as_ref().map(|a| a.project_root);
    let sources = files.iter().filter(|(p, _)| {
        let path = match root {
            Some(r) if p.is_relative() => r.join(p),
            _ => (*p).clone(),
        };
        view.package_of(&path) == Some(&target.package)
    });
    let mut out = crate::symbols::describe_unit(sources.map(|(_, t)| *t), &target.unit)?;
    out.push('\n');
    out.push_str(&crate::packages::hover_note(&target));
    out.push('\n');
    Some(out)
}

/// #1888: `describe` over the live buffer, then over each other project file
/// (sorted, as the cross-file declaration scan is), first answer winning.
fn describe_variant_anywhere(
    text: &str,
    files: Option<&HashMap<PathBuf, String>>,
    describe: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    describe(text).or_else(|| {
        let files = files?;
        let mut paths: Vec<&PathBuf> = files.keys().collect();
        paths.sort();
        paths
            .into_iter()
            .map(|p| &files[p])
            .filter(|src| src.as_str() != text)
            .find_map(|src| describe(src))
    })
}

/// The identifier-ish token covering `offset` — its text and span.
///
/// Hole-aware (issue #473): interpolation holes are expanded, so a cursor inside
/// `"… \(name) …"` lands on the hole's identifier token rather than the opaque
/// `InterpStr` token. The token-kind filter is wider than `Ident` because the
/// literal kinds carry hover-worthy names too (`Result`, `Option`, `Effect`).
pub fn identifier_at(text: &str, offset: usize) -> Option<(String, Span)> {
    use bynk_syntax::lexer::TokenKind;
    let tokens = bynk_syntax::lexer::tokenize_expanding_holes(text).ok()?;
    tokens
        .iter()
        .find(|t| {
            t.span.start <= offset
                && offset < t.span.end
                && matches!(
                    t.kind,
                    TokenKind::Ident
                        | TokenKind::Int
                        | TokenKind::String
                        | TokenKind::Bool
                        | TokenKind::Float
                        | TokenKind::Decimal
                        | TokenKind::Result
                        | TokenKind::Option
                        | TokenKind::Effect
                )
        })
        .map(|t| (text[t.span.start..t.span.end].to_string(), t.span))
}

// ---------------------------------------------------------------------
// #855: wire-contract rendering — rung 1's appendix and rung 4's standalone
// content share the same body renderer ([`wire_contract_body`]); they differ
// only in what comes before it (an existing `describe_symbol` block, versus
// nothing).
// ---------------------------------------------------------------------

/// Resolve a resolved-`Service`-symbol's wire contract, for rung 1's
/// appendix. A service may declare more than one handler (several HTTP
/// routes on one service, say); this module has no way to tell *which* one
/// the author meant by hovering the service's bare name (a declaration site,
/// or a cross-context/test-service call site — neither carries a handler
/// selector). Rather than guess, this answers only the unambiguous case: a
/// service with **exactly one** handler. That covers every worked example in
/// the issue (a single-route HTTP service, a single-handler `on call`
/// service) and every #855 fixture; a multi-handler service simply gets no
/// appendix, which is rung 1's pre-#855 behaviour unchanged — never a wrong
/// answer, only sometimes an absent one.
fn wire_contract_for_service_key(
    a: &HoverAnalysis<'_>,
    key: &bynk_check::index::SymbolKey,
    def_path: &Path,
    def_text: &str,
) -> Option<crate::wire_contract::WireContractModel> {
    let tys = a.tys;
    let info = a.boundary_info.get(&key.unit)?;
    let svc = info.services.get(&key.name)?;
    let [handler] = svc.handlers.as_slice() else {
        return None;
    };
    let expr_types = a
        .expr_types
        .get(def_path)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    crate::wire_contract::wire_contract_for_service(
        &key.unit,
        def_text,
        &key.name,
        handler,
        info,
        expr_types,
        tys,
        a.context_count,
    )
}

/// Locate the `Handler` (and its owning service's name) whose **header**
/// contains `offset` — the `on` keyword, the handler-kind/HTTP-method token,
/// and any route string literal, but *none* of its params or body. Mirrors
/// `crate::wire_contract::wire_contract_at`'s re-parse-and-find-the-
/// enclosing-handler convention; duplicated (rather than reused) because the
/// guard below needs the raw `Handler`'s param/body spans, which
/// `wire_contract_at`'s return value (a `WireContractModel`, not an AST node)
/// does not carry.
fn header_handler_at(text: &str, offset: usize) -> Option<(String, bynk_syntax::ast::Handler)> {
    use bynk_syntax::ast::{CommonsItem, SourceUnit};
    let tokens = bynk_syntax::lexer::tokenize(text).ok()?;
    let (parsed, _errs) = bynk_syntax::parser::parse_unit_with_recovery(&tokens, text);
    let items: &[CommonsItem] = match parsed.as_ref()? {
        SourceUnit::Context(c) => &c.items,
        SourceUnit::Adapter(a) => &a.items,
        SourceUnit::Commons(_) | SourceUnit::Suite(_) => return None,
    };
    for item in items {
        let CommonsItem::Service(s) = item else {
            continue;
        };
        for h in &s.handlers {
            // The safety property: this range holds only `on`, the
            // kind/method token, and the route literal — never a param name,
            // a type name, or anything else an earlier rung (or a later
            // lexical one) could already resolve. See the module doc and
            // rung 4's own comment.
            let prefix_end = h
                .params
                .first()
                .map(|p| p.span.start)
                .unwrap_or(h.body.span.start);
            if h.span.start <= offset && offset < prefix_end {
                return Some((s.name.name.clone(), h.clone()));
            }
        }
    }
    None
}

/// The appendix a handler parameter's hover carries: the keys of a typed `query` or `cookies`
/// (#2854), or, for a path parameter's declaration, how its segment is decoded and the `400`s
/// that can answer (#3910).
fn param_section(a: &HoverAnalysis<'_>, text: &str) -> Option<String> {
    query_param_section(a, text).or_else(|| crate::symbols::describe_path_param_at(text, a.offset))
}

/// #2854: when the cursor is on the `query` parameter (or a use of it) of an
/// `on http` handler whose type is a record (#3277 `cookies`, #3911 `headers` read the same way), the keys the router reads off the
/// query string: each field's type, and whether it is required, optional, or
/// defaulted (with the default). Empty for the raw `RequestQuery` view and for
/// anything that is not that parameter.
fn query_param_section(a: &HoverAnalysis<'_>, text: &str) -> Option<String> {
    use bynk_syntax::ast::{CommonsItem, SourceUnit, TypeBody, TypeRef};
    let word_start = text[..a.offset]
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
        .map_or(0, |i| i + 1);
    let word_end = a.offset
        + text[a.offset..]
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(text.len() - a.offset);
    // #3277: `cookies` reads the same way, from the `Cookie` header.
    let word = &text[word_start..word_end];
    let heading = match word {
        "query" => {
            "**Query string** — decoded and validated before the handler runs; unknown keys are ignored."
        }
        "cookies" => {
            "**Cookies** — parsed from the `Cookie` header, decoded and validated before the handler runs; unknown cookies are ignored."
        }
        "headers" => {
            "**Request headers** — decoded and validated before the handler runs; names match without case, a `List` field splits a comma-separated value, unknown headers are ignored."
        }
        _ => return None,
    };
    let (unit, _) = crate::symbols::own_declaration_name(text)?;
    let info = a.boundary_info.get(&unit)?;
    let tokens = bynk_syntax::lexer::tokenize(text).ok()?;
    let (parsed, _errs) = bynk_syntax::parser::parse_unit_with_recovery(&tokens, text);
    let items: &[CommonsItem] = match parsed.as_ref()? {
        SourceUnit::Context(c) => &c.items,
        SourceUnit::Adapter(a) => &a.items,
        SourceUnit::Commons(_) | SourceUnit::Suite(_) => return None,
    };
    let handler = items.iter().find_map(|item| {
        let CommonsItem::Service(s) = item else {
            return None;
        };
        s.handlers.iter().find(|h| {
            matches!(
                bynk_model::lower_handler_kind_ir(&h.kind),
                bynk_model::IrHandlerKind::Http { .. }
            ) && h.span.start <= a.offset
                && a.offset < h.span.end
        })
    })?;
    let param = handler.params.iter().find(|p| p.name.name == word)?;
    let TypeRef::Named(id) = &param.type_ref else {
        return None;
    };
    let Some(TypeBody::Record(record)) = info.types.get(&id.name).map(|t| &t.body) else {
        return None;
    };
    let key = match word {
        "cookies" => "cookie",
        "headers" => "header",
        _ => "key",
    };
    let mut out = format!("{heading}\n\n| {key} | type | |\n|---|---|---|\n");
    for f in &record.fields {
        let note = match (&f.type_ref, &f.init) {
            (_, Some(init)) => format!("default `{}`", bynk_fmt::expr_to_string(init)),
            (TypeRef::Option(..), None) => "optional".to_string(),
            (TypeRef::List(..), None) => "repeatable, required".to_string(),
            _ => "required".to_string(),
        };
        let note = match (&f.type_ref, &f.init) {
            (TypeRef::List(..), Some(_)) => format!("repeatable, {note}"),
            _ => note,
        };
        // #3343: a field renamed by `@name` is read under its wire name.
        let key_name = match f.wire_name() {
            Some(w) => format!("{w}` (field `{}", f.name.name),
            None => f.name.name.clone(),
        };
        out.push_str(&format!(
            "| `{}` | `{}` | {} |\n",
            key_name,
            bynk_check::context_checks::ts_type_ref_display(&f.type_ref),
            note
        ));
    }
    Some(out)
}

/// The Markdown facts shared by rung 1's appendix and rung 4's standalone
/// render: the request envelope (all three cases), the cross-context
/// contract form + hash (`on call` only), and — HTTP handlers only — the
/// reachable response status set.
fn wire_contract_body(model: &crate::wire_contract::WireContractModel) -> String {
    use crate::wire_contract::{BoundaryKind, Envelope};

    let mut out = String::new();
    if let BoundaryKind::Http { method, path, .. } = &model.kind {
        out.push_str(&format!("`{} {}`\n\n", method.as_str(), path));
    }

    out.push_str("**Request:** ");
    match &model.envelope {
        Envelope::Empty => out.push_str("no body — the handler never reads it.\n\n"),
        Envelope::Bare { param, .. } => out.push_str(&format!(
            "the request body **is** the value of `{param}` — not wrapped in an object.\n\n"
        )),
        Envelope::Raw {
            param,
            content_type,
        } => out.push_str(&format!(
            "the request body is the raw octets of `{param}` — not JSON, not base64 — sent as \
             `{content_type}`.\n\n"
        )),
        Envelope::Keyed { params } => {
            let names: Vec<&str> = params.iter().map(|(n, _)| n.as_str()).collect();
            out.push_str(&format!(
                "an object keyed by `{}`, in declaration order.\n\n",
                names.join("`, `")
            ));
        }
    }

    if let Some(contract) = &model.contract {
        out.push_str(&format!(
            "**Cross-context contract** (hash `{}`) — change any of this and \
             already-deployed callers get a 409:\n\n```\n{}\n```\n\n",
            contract.hash,
            // #2087: each qualified key shown as its declaration's name.
            bynk_check::symbols::display_type_names_in(&contract.normal_form)
        ));
    }

    if !model.responses.is_empty() {
        out.push_str("**Responses:**\n\n");
        for r in &model.responses {
            out.push_str(&format!("- `{} {}`\n", r.status, r.variant));
        }
        out.push('\n');
    }

    out
}

/// Rung 1's wire-contract appendix — separated from whatever
/// `describe_symbol` already rendered by a rule, so it reads as a distinct
/// section rather than a continuation of the declaration's own doc comment.
fn wire_contract_appendix(model: &crate::wire_contract::WireContractModel) -> String {
    format!(
        "\n\n---\n\n**Wire contract**\n\n{}",
        wire_contract_body(model)
    )
}

/// Rung 4's standalone render — hovering the header *is* the question, so
/// this is the whole answer, headed by the service/handler name rather than
/// appended after one.
fn wire_contract_standalone(model: &crate::wire_contract::WireContractModel) -> String {
    format!(
        "**Wire contract** — `{}`\n\n{}",
        model.service,
        wire_contract_body(model)
    )
}

/// #2460: hover for a cursor inside a doc-comment `[Name]` link, or `None`
/// when the cursor is not in one (or the file has no unit to scope from).
///
/// Resolves exactly as the link itself does (`resolve_doc_link_in`, with the
/// declaration the comment is attached to as context, #2454), so the preview
/// and the click-through can never disagree: an own field or parameter
/// previews, and a unit-qualified name previews.
fn doc_link_hover(a: &HoverAnalysis<'_>, text: &str) -> Option<String> {
    // The span test is the real guard and the cheap one; the unit lookup only
    // runs for a cursor already inside a link.
    let link = crate::symbols::doc_link_spans_attached(text)
        .into_iter()
        .find(|l| l.span.start <= a.offset && a.offset < l.span.end)?;
    let name = link.name;
    let owner_unit = crate::symbols::doc_link_unit(text)?;
    let ctx = link
        .attached
        .map(|attached| crate::index_queries::DocLinkContext {
            path: a.rel,
            text,
            attached,
            locals: a.locals.get(a.rel).map_or(&[], |l| l.as_slice()),
        });
    let resolution = resolve_doc_link_in(a.index, a.doc_scope, &owner_unit, &name, ctx.as_ref());
    let resolved = match resolution {
        DocLinkResolution::Resolved(resolved) => Some(resolved),
        DocLinkResolution::Ambiguous { unit, kinds } => {
            let kinds: Vec<String> = kinds.iter().map(|k| format!("{k:?}")).collect();
            return Some(format!(
                "Ambiguous doc link `{name}` in `{unit}` (matches: {})",
                kinds.join(", ")
            ));
        }
        DocLinkResolution::Unresolved => None,
    };
    if let Some(resolved) = &resolved {
        let def_text = a.snapshots.get(&resolved.def.path);
        match (&resolved.key, def_text) {
            (Some(key), Some(def_text)) => {
                if let Some(content) = crate::symbols::describe_symbol(def_text, &key.name) {
                    // The target's own doc links resolve from the target.
                    let target_ctx = crate::index_queries::DocLinkContext {
                        path: &resolved.def.path,
                        text: def_text,
                        attached: resolved.def.span.start,
                        locals: a
                            .locals
                            .get(&resolved.def.path)
                            .map_or(&[], |l| l.as_slice()),
                    };
                    return Some(crate::doc_link_urls::linkify_doc_links(
                        &content,
                        a.index,
                        a.doc_scope,
                        a.project_root,
                        a.snapshots,
                        &key.unit,
                        Some(&target_ctx),
                    ));
                }
            }
            // No index key: a parameter, which is a local binding — described
            // from the locals table, as hovering it in code would.
            (None, Some(def_text)) => {
                let described = a.locals.get(&resolved.def.path).and_then(|locals| {
                    crate::locals_nav::describe_local_at(locals, def_text, resolved.def.span.start)
                });
                return Some(described.unwrap_or_else(|| format!("parameter `{name}`")));
            }
            _ => {}
        }
        // The link resolves (the click-through opens it) but its target has
        // no richer rendering: never report it unresolved.
        return Some(match &resolved.key {
            Some(key) => format!("`{}` — {:?} in `{}`", key.name, key.kind, key.unit),
            None => format!("parameter `{name}`"),
        });
    }
    // Nothing resolved (the ambiguous case returned above).
    let searched = a
        .doc_scope
        .get(&owner_unit)
        .map_or_else(|| owner_unit.clone(), |s| s.join(", "));
    Some(format!(
        "Unresolved doc link `{name}` — searched: {searched}"
    ))
}

#[cfg(test)]
mod tests {

    /// #3873: `Cron` hovers with its rule inside a `where` clause only, and the
    /// schedule literal of `on schedule("…")` names its fields.
    #[test]
    fn cron_predicate_and_schedule_literal_hover() {
        let src = "commons demo.m\n\ntype S = String where Cron\n";
        let h = hover_at(src, "Cron", 0).expect("`Cron` hovers");
        assert!(h.contains("cron schedule"), "{h}");
        let elsewhere = hover_at("commons demo.m\n\nfn Cron() -> Int { 1 }\n", "Cron", 0);
        assert!(!elsewhere.is_some_and(|h| h.contains("refinement predicate")));

        let line = "  on schedule(\"0 2 * * MON-FRI\") () -> Effect[Result[(), String]] {";
        let at = line.find("2 *").unwrap();
        let h = describe_cron_schedule_literal(line, at).expect("fields named");
        assert!(
            h.contains("- minute: `0`") && h.contains("- day of week: `MON-FRI`"),
            "{h}"
        );
        assert!(describe_cron_schedule_literal(line, 0).is_none());
        let bad = "  on schedule(\"61 * * * *\") () -> Effect[Result[(), String]] {";
        assert!(describe_cron_schedule_literal(bad, 16).is_none());
    }
    use super::*;

    fn hover_at(src: &str, needle: &str, nth: usize) -> Option<String> {
        let offset = src.match_indices(needle).nth(nth).unwrap().0;
        hover_content(&HoverInput {
            analysis: None,
            doc: Some((src, offset)),
            path: None,
            files: None,
        })
    }

    /// #4100: hovering `Ai.generateStream` shows its signature, as any declared operation.
    #[test]
    fn generate_stream_hovers_with_its_signature() {
        let src = "context demo.m\n\nconsumes bynk.cloudflare { Ai, GenerateRequest }\n\nservice s {\n  on call() -> Effect[()] by Caller given Ai {\n    let a <- Ai.generateStream(\"m\", GenerateRequest { messages: [] })\n    ()\n  }\n}\n";
        let h = hover_at(src, "generateStream", 0).expect("hovers");
        assert!(
            h.contains("generateStream(model: String, request: GenerateRequest)")
                && h.contains("Stream[String]"),
            "{h}"
        );
    }

    /// #4536: the built-in `HttpResult` hovers as extensible, as `FetchError` does.
    #[test]
    fn the_built_in_http_result_hovers_as_extensible() {
        let src = "context demo.m\n\nservice s from http {\n  on GET(\"/x\") () -> Effect[HttpResult[String]] by v: Visitor { Ok(\"x\") }\n}\n";
        let h = hover_at(src, "HttpResult", 0).expect("HttpResult hovers");
        assert!(h.contains("**Extensible**"), "{h}");
        assert!(h.contains("wildcard"), "{h}");
    }

    const GENERATE_VALUE: &str = "context demo.m\n\nconsumes bynk.cloudflare { Ai, GenerateRequest }\n\ntype Severity = enum { Low, High }\ntype Triage = { severity: Severity, summary: String where MaxLength(200) }\ntype Tree = { children: List[Tree] }\n\nservice s {\n  on call() -> Effect[()] by Caller given Ai {\n    let a <- Ai.generateValue[Triage](\"m\", GenerateRequest { messages: [] })\n    let b <- Ai.generateValue[Tree](\"m\", GenerateRequest { messages: [] })\n    ()\n  }\n}\n";

    /// #4099: hovering `Ai.generateValue[T]` shows the signature and the JSON Schema it sends.
    #[test]
    fn generate_value_hovers_with_the_schema_it_sends() {
        let h = hover_at(GENERATE_VALUE, "generateValue", 0).expect("hovers");
        assert!(
            h.contains("generateValue[T](model: String, request: GenerateRequest)"),
            "{h}"
        );
        assert!(h.contains("**Sent to the model**"), "{h}");
        assert!(h.contains("\"maxLength\": 200"), "{h}");
        assert!(h.contains("\"enum\": ["), "{h}");
    }

    /// #4099: a type that is not a record is shown as the object it is asked for in.
    #[test]
    fn generate_value_of_an_enum_shows_the_object_it_is_wrapped_in() {
        let src = GENERATE_VALUE.replace("generateValue[Triage]", "generateValue[Severity]");
        let h = hover_at(&src, "generateValue", 0).expect("hovers");
        assert!(
            h.contains("is not a record") && h.contains("\"value\""),
            "{h}"
        );
    }

    /// #4099: the calling unit's own declaration of a name is the one shown, not another unit's.
    #[test]
    fn generate_value_reads_the_calling_units_types_first() {
        let other = "context other.m\n\ntype Triage = { elsewhere: Int }\n";
        let files: HashMap<PathBuf, String> =
            HashMap::from([(PathBuf::from("a_other.bynk"), other.to_string())]);
        let offset = GENERATE_VALUE.find("generateValue").unwrap();
        let h = hover_content(&HoverInput {
            analysis: None,
            doc: Some((GENERATE_VALUE, offset)),
            path: None,
            files: Some(&files),
        })
        .expect("hovers");
        assert!(h.contains("severity") && !h.contains("elsewhere"), "{h}");
    }

    /// #4099: a type with no schema says so, naming the field, instead of showing one.
    #[test]
    fn generate_value_of_a_recursive_type_says_it_has_no_schema() {
        let h = hover_at(GENERATE_VALUE, "generateValue", 1).expect("hovers");
        assert!(
            h.contains("has no JSON Schema") && h.contains("Tree.children[]"),
            "{h}"
        );
        assert!(h.contains("bynk.types.ai_value_shape"), "{h}");
    }

    /// #4101: hovering `Docs.queryValue` shows its signature, the per-match result type included.
    #[test]
    fn a_typed_vectorize_read_hovers_with_its_signature() {
        let src = "context demo.m\n\nconsumes bynk.cloudflare { Vectorize, QueryOptions }\n\ncapability Docs = Vectorize @dimensions(32) @metric(\"cosine\")\n\ntype Meta = { category: String }\n\nservice s {\n  on call() -> Effect[()] by Caller given Docs {\n    let a <- Docs.queryValue[Meta]([], QueryOptions {})\n    ()\n  }\n}\n";
        let h = hover_at(src, "queryValue", 0).expect("hovers");
        assert!(
            h.contains("queryValue[M](vector: List[Float], options: QueryOptions)"),
            "{h}"
        );
        assert!(h.contains("VectorMatchOf[M]"), "{h}");
    }

    /// #3889: the constant named in `from email(Support)` hovers with the address it denotes.
    #[test]
    fn an_email_address_constant_hovers_with_its_address() {
        let src = "context shop.support\n\nconst Support: String = \"support@shop.example\"\n\nservice support from email(Support) {\n  on message(mail: InboundEmail) -> Effect[EmailVerdict] by Sender {\n    Accept\n  }\n}\n";
        let h = hover_at(src, "Support", 1).expect("the address constant hovers");
        assert!(h.contains("support@shop.example"), "{h}");
    }

    /// #2868: a function that declares `given` hovers with it, at the
    /// declaration and at a call.
    #[test]
    fn a_given_fn_hovers_with_its_capabilities() {
        let src = "context demo.m\n\ncapability Logger {\n  fn error(m: String) -> Effect[()]\n}\n\nfn warn(what: String) -> Effect[()] given Logger {\n  Logger.error(what)\n}\n\nservice s {\n  on call() -> Effect[()] by Caller given Logger {\n    warn(\"x\")\n  }\n}\n";
        for nth in [0, 1] {
            let h = hover_at(src, "warn", nth).expect("`warn` hovers");
            assert!(
                h.contains("fn warn(what: String) -> Effect[()] given Logger")
                    || h.contains("warn(what: String) -> Effect[()] given Logger"),
                "{h}"
            );
        }
    }

    /// #3983: a suite helper that declares `given` hovers with it, at the declaration and at the
    /// call in a case.
    #[test]
    fn a_suite_helper_hovers_with_its_given() {
        let src = "suite demo.m {\n  fn warm() -> Effect[Int] given Meter {\n    Meter.read()\n  }\n\n  case \"c\" {\n    let n <- warm()\n    expect n == 1\n  }\n}\n";
        for nth in [0, 1] {
            let h = hover_at(src, "warm", nth).expect("`warm` hovers");
            assert!(h.contains("warm() -> Effect[Int] given Meter"), "{h}");
        }
    }

    /// #3984: the `tests` of a test-only commons' header hovers with what the marker means.
    #[test]
    fn a_test_only_commons_marker_hovers() {
        let src = "commons shop.kit for tests\n\nconst Start: Int = 1\n";
        let h = hover_at(src, "tests", 0).expect("`tests` hovers");
        assert!(h.contains("test-only commons"), "{h}");
    }

    /// #2620: the ambient fault built-ins hover with their signature and doc; a
    /// declaration of the same name shadows the built-in.
    #[test]
    fn fault_builtins_hover_unless_shadowed() {
        let src = "commons demo.m\n\nfn f(n: Int) -> Int { if n > 0 { n } else { unreachable(\"never\") } }\n";
        let h = hover_at(src, "unreachable", 0).expect("`unreachable` hovers");
        assert!(
            h.contains("unreachable(message: String) -> never returns"),
            "{h}"
        );
        let shadowed =
            "commons demo.m\n\nfn todo(n: Int) -> Int { n }\n\nfn g() -> Int { todo(1) }\n";
        let h = hover_at(shadowed, "todo", 1).expect("the user's `todo` hovers");
        assert!(!h.contains("never returns"), "{h}");
    }

    /// #2867: `IsoDate` hovers with its rule inside a `where` clause only.
    #[test]
    fn iso_date_predicate_hovers_in_where() {
        let src = "commons demo.m\n\ntype Day = String where IsoDate\n";
        let h = hover_at(src, "IsoDate", 0).expect("`IsoDate` hovers");
        assert!(h.contains("YYYY-MM-DD") && h.contains("2028-02-29"), "{h}");
        let elsewhere = "commons demo.m\n\nfn IsoDate() -> Int { 1 }\n";
        let h = hover_at(elsewhere, "IsoDate", 0);
        assert!(
            h.as_deref().is_none_or(|h| !h.contains("calendar date")),
            "{h:?}"
        );
    }

    /// #2863: the built-in `DecodeError` hovers with its fields.
    #[test]
    fn json_error_hovers_with_its_fields() {
        let src = "commons demo.m\n\nfn f(s: String) -> Result[Int, DecodeError] { Json.decode[Int](s) }\n";
        let h = hover_at(src, "DecodeError", 0).expect("`DecodeError` hovers");
        assert!(
            h.contains("`kind`") && h.contains("`path`") && h.contains("`message`"),
            "{h}"
        );
    }

    /// #3147: the case-only `D1.peek` hovers with its signature.
    #[test]
    fn d1_peek_hovers_with_its_signature() {
        let src = "suite shop.orders as system\n\ncase \"c\" {\n  let db = D1.peek(shop.orders.Orders)\n  expect true\n}\n";
        let h = hover_at(src, "peek", 0).expect("`peek` hovers");
        assert!(h.contains("peek(<participant>.<Capability>)"), "{h}");
    }

    /// #3563: the case-only `D1.seed` hovers with its signature.
    #[test]
    fn d1_seed_hovers_with_its_signature() {
        let src = "suite shop.orders as system\n\ncase \"c\" {\n  let db = D1.seed(shop.orders.Orders)\n  expect true\n}\n";
        let h = hover_at(src, "seed", 0).expect("`seed` hovers");
        assert!(h.contains("seed(<participant>.<Capability>)"), "{h}");
    }

    /// #2866: the built-in `ValidationError` hovers with its fields, not `value`.
    #[test]
    fn validation_error_hovers_with_its_fields() {
        let src = "commons demo.m\n\ntype Age = Int where self >= 0\n\nfn f(n: Int) -> Result[Age, ValidationError] { Age.of(n) }\n";
        let h = hover_at(src, "ValidationError", 0).expect("`ValidationError` hovers");
        assert!(h.contains("`field`") && h.contains("`message`"), "{h}");
        assert!(!h.contains("`value`"), "{h}");
    }

    /// Constrained generics slice 1: `derives` and the constraint names it and
    /// a bound carry each hover; an `Ord` lookalike elsewhere does not.
    #[test]
    fn derives_and_constraint_names_hover() {
        let src = "commons demo.m\n\ntype P = Int derives Ord\n\nfn top[T: Ord](xs: List[T]) -> Option[T] { None }\n\nfn same[T: Eq](a: T) -> T { a }\n";
        let kw = hover_at(src, "derives", 0).expect("`derives` hovers");
        assert!(kw.contains("declaration order"), "{kw}");
        // `Ord` in the clause and in the bound; `Eq` in a bound.
        for nth in 0..2 {
            let ord = hover_at(src, "Ord", nth).expect("`Ord` hovers");
            assert!(ord.contains("constraint Ord"), "{ord}");
        }
        assert!(hover_at(src, "Eq", 0).unwrap().contains("constraint Eq"));
        // The type's own hover shows the clause.
        assert!(hover_at(src, "P =", 0).unwrap().contains("derives Ord"));
        // A generic's hover shows its bound.
        assert!(
            hover_at(src, "top", 0)
                .unwrap()
                .contains("fn top[T: Ord](xs: List[T])")
        );
    }
}
