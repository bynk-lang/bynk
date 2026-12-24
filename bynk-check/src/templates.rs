//! Typed HTML templates (typed-HTML track, spine #3927, slice 1; the
//! template-declaration and context-model ADRs).
//!
//! `template name: F = "embeds/…"` is an embed whose text is HTML. The build and
//! the editor read its file as they read an embed's, and this module checks it:
//! the markup is tokenised ([`crate::html_template`]), each `\(name)`
//! placeholder must name a field of the declared record `F` whose type its
//! context accepts, every field must be used, and a record that carries a
//! secret is refused. A template that passes has a [`Plan`]: its literal pieces
//! and, for each placeholder, the field and the escape it gets, which the
//! emitter turns into a function of the fields (§8).
//!
//! The declaration, its fields type and every form that makes an `Html` are
//! experimental, behind the single gate `bynk.html.typed` (§14).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use bynk_syntax::ast::{BaseType, CommonsItem, EmbedDecl, Ident, TypeBody, TypeDecl, TypeRef};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::Span;

use crate::html_template::{self, At, Context};
use crate::project_model::ErrorSink;
use crate::symbols::UnitTable;
use bynk_project::ParsedFile;

/// The `[unstable] allow` entry that admits typed HTML.
pub const GATE: &str = "bynk.html.typed";
/// The synthetic path a `template` declaration is checked under (§14).
pub const TEMPLATE_ITEM: &str = "bynk.html.typed.template";

/// The synthetic path `security { csp: computed }` is checked under (§12): behind `bynk.html.typed`.
pub const COMPUTED_CSP_ITEM: &str = "bynk.html.typed.computedCsp";
/// `bynk.html`'s `Html`, as an item path.
pub const HTML_ITEM: &str = "bynk.html.Html";
/// `bynk.html`'s `Href`, as an item path.
pub const HREF_ITEM: &str = "bynk.html.Href";

pub const AT_BOUNDARY: &str = "bynk.html.at_boundary";
pub const NO_CONSTRUCTOR: &str = "bynk.html.no_constructor";
pub const UNKNOWN_PLACEHOLDER: &str = "bynk.template.unknown_placeholder";
pub const UNUSED_FIELD: &str = "bynk.template.unused_field";
pub const AMBIGUOUS_PLACEHOLDER: &str = "bynk.template.ambiguous_placeholder";
pub const CONTEXT_TYPE: &str = "bynk.template.context_type";
pub const HTML_IN_RCDATA: &str = "bynk.template.html_in_rcdata";
pub const SECRET_PLACEHOLDER: &str = "bynk.template.secret_placeholder";
pub const FIELDS_NOT_RECORD: &str = "bynk.template.fields_not_record";
pub const NEEDS_BYNK_HTML: &str = "bynk.template.needs_bynk_html";
pub const PLACEHOLDER_WITHOUT_FIELDS: &str = "bynk.template.placeholder_without_fields";
pub const CONFLICTING_CONTEXTS: &str = "bynk.template.conflicting_contexts";
pub const CODE_LOADING_NOT_ASSET: &str = "bynk.template.code_loading_not_asset";
pub const FRAGMENT_UNCLOSED_STATE: &str = "bynk.template.fragment_unclosed_state";
pub const JSON_NOT_CODABLE: &str = "bynk.template.json_not_codable";

/// Whether `decl` is `bynk.html`'s `Html`, found by where it is declared (as
/// [`crate::context_checks::secret_kind`] finds a secret), so a project's own
/// `type Html` is never mistaken for it.
pub fn is_html_decl(decl: &TypeDecl) -> bool {
    if !matches!(decl.body, TypeBody::Opaque { .. }) || decl.name.name != "Html" {
        return false;
    }
    crate::firstparty::unit(bynk_std::HTML_UNIT)
        .is_some_and(|unit| decl.span.file == crate::project_model::firstparty_file_id(unit))
}

/// `bynk.html.rewriter`'s types (#3519), as item paths. The unit is experimental, so a use of one
/// needs `bynk.html.rewriter` in `[unstable] allow`.
pub const EDIT_ITEM: &str = "bynk.html.rewriter.Edit";
pub const REWRITER_ITEM: &str = "bynk.html.rewriter.HtmlRewriter";
pub const ELEMENT_ITEM: &str = "bynk.html.rewriter.Element";
pub const ATTR_ITEM: &str = "bynk.html.rewriter.Attr";
pub const REWRITE_ERROR_ITEM: &str = "bynk.html.rewriter.RewriteError";

/// The item path of `decl` when it is one of `bynk.html.rewriter`'s types (`Edit`, `Element`, `Attr`,
/// `RewriteError` or `HtmlRewriter`), found by where it is declared, as [`is_html_decl`] finds `Html`.
pub fn rewriter_item(decl: &TypeDecl) -> Option<&'static str> {
    let item = match (decl.name.name.as_str(), &decl.body) {
        ("Edit", TypeBody::Sum(_)) => EDIT_ITEM,
        ("HtmlRewriter", TypeBody::Opaque { .. }) => REWRITER_ITEM,
        ("Element", TypeBody::Record(_)) => ELEMENT_ITEM,
        ("Attr", TypeBody::Record(_)) => ATTR_ITEM,
        ("RewriteError", TypeBody::Sum(_)) => REWRITE_ERROR_ITEM,
        _ => return None,
    };
    crate::firstparty::unit(bynk_std::HTML_REWRITER_UNIT)
        .is_some_and(|unit| decl.span.file == crate::project_model::firstparty_file_id(unit))
        .then_some(item)
}

/// Whether the type named `name` in `types` is `bynk.html.rewriter`'s `HtmlRewriter`, a built-in
/// whose value the runtime holds (its steps carry closures, which no Bynk record may), so it is
/// found by its declaration as `Forwarded` is.
pub fn is_rewriter_type(name: &str, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    types
        .get(name)
        .is_some_and(|d| rewriter_item(d) == Some(REWRITER_ITEM))
}

/// Whether the type named `name` in `types` is `bynk.html`'s `Html`.
pub fn is_html_type(name: &str, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    types.get(name).is_some_and(|d| is_html_decl(d))
}

/// Whether `decl` is `bynk.html`'s `Href`, found by where it is declared, as
/// [`is_html_decl`] finds `Html`.
pub fn is_href_decl(decl: &TypeDecl) -> bool {
    if !matches!(decl.body, TypeBody::Opaque { .. }) || decl.name.name != "Href" {
        return false;
    }
    crate::firstparty::unit(bynk_std::HTML_UNIT)
        .is_some_and(|unit| decl.span.file == crate::project_model::firstparty_file_id(unit))
}

/// Whether `name` in `types` is `Html`, or holds one at any depth in a record
/// field or a variant's payload: a type that is not data at a boundary
/// (`bynk.html.at_boundary`).
pub fn type_carries_html(name: &str, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    fn walk(
        name: &str,
        types: &HashMap<String, Arc<TypeDecl>>,
        seen: &mut BTreeSet<String>,
    ) -> bool {
        let Some(decl) = types.get(name) else {
            return false;
        };
        if is_html_decl(decl) || is_href_decl(decl) {
            return true;
        }
        if !seen.insert(name.to_string()) {
            return false;
        }
        let fields: Vec<&TypeRef> = match &decl.body {
            TypeBody::Record(r) => r.fields.iter().map(|f| &f.type_ref).collect(),
            TypeBody::Sum(s) => s
                .variants
                .iter()
                .flat_map(|v| v.payload.iter().map(|f| &f.type_ref))
                .collect(),
            _ => Vec::new(),
        };
        fields.into_iter().any(|f| {
            bynk_syntax::ast::type_ref_heads(f)
                .iter()
                .any(|h| walk(h, types, seen))
        })
    }
    walk(name, types, &mut BTreeSet::new())
}

/// `bynk.html.at_boundary`: a type that is or holds `Html`, written at `id` in `what`. `Html` is
/// markup the compiler checked, and a decoded, restored or received one would skip that check,
/// so a type that holds one is not data at a boundary. A record field or sum payload may hold
/// one (a template's fields do); `context_checks::reject_fn_types` refuses every other position.
pub fn html_at_boundary(id: &Ident, what: &str) -> CompileError {
    CompileError::new(
        AT_BOUNDARY,
        id.span,
        format!("`{}` cannot appear in {what}: `Html` and `Href` are not data at a boundary", id.name),
    )
    .with_note("markup or a URL from outside would skip the compiler's checks, so `Html` and `Href` are never decoded, stored, received or sent; send its `toString()`, or keep the text and build the markup, or call `Href.of`, where it is used")
}

/// `bynk.html.at_boundary` for a `Json`, `Yaml` or `Form` codec over `t`, when it
/// is or holds `Html` (at any depth of a container, record or sum).
pub fn html_codec_error(
    t: crate::checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &crate::checker::Types,
    span: Span,
) -> Option<CompileError> {
    carried_html_name(t, types, tys)?;
    Some(
        CompileError::new(
            AT_BOUNDARY,
            span,
            format!("`{}` is or holds `Html` or `Href`, which no codec encodes or decodes", t.display(tys)),
        )
        .with_note("markup or a URL from outside would skip the compiler's checks, so `Html` and `Href` are never decoded, stored, received or sent; encode its `toString()` instead, and call `Href.of` on a URL read back"),
    )
}

/// `bynk.test.snapshot_not_codable` on a type that is or holds `Html` or `Href`: `err`, with a note
/// that a page is snapshotted as its text.
pub fn with_html_snapshot_note(
    err: CompileError,
    t: crate::checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &crate::checker::Types,
) -> CompileError {
    if carried_html_name(t, types, tys).is_none() {
        return err;
    }
    err.with_note(
        "`Html` and `Href` are never encoded; snapshot the markup as text: `expect page.toString() matches snapshot \"home\"`",
    )
}

/// The named type in `t` that is or holds `Html`, if any.
fn carried_html_name(
    t: crate::checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &crate::checker::Types,
) -> Option<String> {
    use crate::checker::Ty;
    match &*tys.get(t) {
        Ty::Named { name, args, .. } => {
            if type_carries_html(name, types) {
                Some(name.clone())
            } else {
                args.iter().find_map(|a| carried_html_name(*a, types, tys))
            }
        }
        Ty::Option(a) | Ty::List(a) | Ty::Set(a) => carried_html_name(*a, types, tys),
        Ty::Result(a, b) | Ty::Map(a, b) => {
            carried_html_name(*a, types, tys).or_else(|| carried_html_name(*b, types, tys))
        }
        _ => None,
    }
}

/// How a field's type meets a context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    /// A scalar, or a refinement of one: the base type decides its text.
    Scalar(BaseType),
    Html,
    Href,
    Secret,
    /// An `Asset`: the value of a hole in a fragment's code-loading attribute (C7). A template
    /// names an asset by its own name instead, so no template field is one.
    Asset,
    /// A type with a JSON codec that is none of the above: a record, a sum, a list, an option, and so
    /// on. Only a JSON data block (C9) takes one.
    Data(String),
    /// Anything else, by its written name.
    Other(String),
}

pub(crate) fn is_scalar(b: BaseType) -> bool {
    matches!(
        b,
        BaseType::String
            | BaseType::Int
            | BaseType::Float
            | BaseType::Bool
            | BaseType::Decimal
            | BaseType::Duration
            | BaseType::Instant
    )
}

fn field_kind(r: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> FieldKind {
    match r {
        TypeRef::Base(b, _) if is_scalar(*b) => FieldKind::Scalar(*b),
        TypeRef::Named(id) => match types.get(&id.name) {
            Some(d) if is_html_decl(d) => FieldKind::Html,
            Some(d) if is_href_decl(d) => FieldKind::Href,
            Some(d) if crate::context_checks::secret_kind(d).is_some() => FieldKind::Secret,
            Some(d) => match &d.body {
                TypeBody::Refined { base, .. } if is_scalar(*base) => FieldKind::Scalar(*base),
                _ if type_ref_json_codable(r, types) => FieldKind::Data(id.name.clone()),
                _ => FieldKind::Other(id.name.clone()),
            },
            // A secret kind a unit `consumes` from `bynk` is not in the view the template is
            // checked in; its name alone is enough, since a type of the unit's own would be.
            None if matches!(id.name.as_str(), "Secret" | "Authorization" | "ApiKeyValue") => {
                FieldKind::Secret
            }
            None => FieldKind::Other(id.name.clone()),
        },
        other if type_ref_json_codable(other, types) => {
            FieldKind::Data(bynk_syntax::print::type_ref_to_string(other))
        }
        other => FieldKind::Other(bynk_syntax::print::type_ref_to_string(other)),
    }
}

/// Whether a field's written type has a JSON codec, so a JSON data block (C9) can take it: the same
/// domain as `Json.encode` (`checker::codable::json_codable`), read from the declared type. A `Secret`,
/// a key, markup, a stream and a pass-through request carry no codec, and an unknown name is not
/// assumed to have one.
pub(crate) fn type_ref_json_codable(r: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    let named = |name: &str| {
        types.contains_key(name)
            && !crate::context_checks::is_crypto_key_type(name, types)
            && !crate::context_checks::type_carries_secret(name, types)
            && !type_carries_html(name, types)
            && crate::http_pass_through::held_in(name, types).is_none()
            && !bynk_syntax::ast::type_carries_stream(name, types)
    };
    match r {
        TypeRef::Base(..) | TypeRef::Unit(_) => true,
        TypeRef::Named(id) => named(&id.name),
        TypeRef::App { name, args, .. } => {
            named(&name.name) && args.iter().all(|a| type_ref_json_codable(a, types))
        }
        TypeRef::Option(a, _) | TypeRef::List(a, _) | TypeRef::Set(a, _) => {
            type_ref_json_codable(a, types)
        }
        TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
            type_ref_json_codable(a, types) && type_ref_json_codable(b, types)
        }
        _ => false,
    }
}

/// What a placeholder's value becomes in the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Treatment {
    /// A scalar, written as its text and escaped with `escapeText` (C1, C2).
    Text(BaseType),
    /// A scalar, written as its text and escaped with `escapeAttr` (C3).
    Attr(BaseType),
    /// An `Html` value, inserted as is (C1).
    Html,
    /// An `Href`, the whole value of a URL attribute, escaped for an attribute (C5).
    Href,
    /// A scalar after a safe URL prefix: its text percent-encoded, then escaped for
    /// an attribute (C6).
    UrlPart(BaseType),
    /// An asset, the whole value of a code-loading attribute: its URL (C7). The
    /// hole's `field` is the asset's name.
    Asset,
    /// A `Codable` value, the whole body of a JSON data block: its `Json.encode` text, with `<`, `>`, `&`,
    /// U+2028 and U+2029 written as `\u` escapes (C9).
    Json,
}

/// One `Html.unsafe` call: where it is, and the reason it gives, for `bynk check --unsafe-html`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsafeSite {
    /// The whole call.
    pub span: Span,
    pub reason: String,
}

/// One placeholder of a checked template: the field it reads and its treatment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanHole {
    pub field: String,
    pub treatment: Treatment,
}

/// A checked template: its literal pieces, verbatim, with a hole between each
/// two. `pieces.len() == holes.len() + 1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub pieces: Vec<String>,
    pub holes: Vec<PlanHole>,
}

/// What a template is checked against: the types and the asset names in scope
/// in its unit.
pub struct Scope<'a> {
    pub types: &'a HashMap<String, Arc<TypeDecl>>,
    pub assets: &'a BTreeSet<String>,
}

/// Where a template diagnostic is: in the `.bynk` file that declares the
/// template, or in the template file itself.
#[derive(Debug, Clone)]
pub enum Located {
    Declaration(CompileError),
    Template(CompileError),
}

/// The fields record a template declares, or why it has none that works.
fn fields_record<'a>(
    e: &EmbedDecl,
    fields: &TypeRef,
    types: &'a HashMap<String, Arc<TypeDecl>>,
) -> Result<&'a Arc<TypeDecl>, CompileError> {
    let not_record = |what: String| {
        CompileError::new(
            FIELDS_NOT_RECORD,
            fields.span(),
            format!("template `{}`'s fields type {what}", e.name.name),
        )
        .with_note("a template's fields are a record type declared in Bynk, such as `type PageFields = { title: String }`, which `fill` takes whole")
    };
    let TypeRef::Named(id) = fields else {
        return Err(not_record(format!(
            "`{}` is not a record",
            bynk_syntax::print::type_ref_to_string(fields)
        )));
    };
    let Some(decl) = types.get(&id.name) else {
        return Err(CompileError::new(
            "bynk.resolve.unknown_type",
            id.span,
            format!("unknown type `{}`", id.name),
        ));
    };
    if !matches!(decl.body, TypeBody::Record(_)) || !decl.type_params.is_empty() {
        return Err(not_record(format!(
            "`{}` is not a non-generic record",
            id.name
        )));
    }
    Ok(decl)
}

fn secret_refusal(e: &EmbedDecl, fields: &TypeRef, record: &TypeDecl) -> CompileError {
    CompileError::new(
        SECRET_PLACEHOLDER,
        fields.span(),
        format!(
            "template `{}`'s fields `{}` carry a secret, which can never reach a page",
            e.name.name, record.name.name
        ),
    )
    .with_note("`Secret`, `Authorization` and `ApiKeyValue` have no string form and are refused in every context; a page shows a secret only through an explicit `reveal()`")
}

/// The record's fields, by name, with their types and name spans.
fn record_fields(record: &TypeDecl) -> Vec<(String, TypeRef, Span)> {
    match &record.body {
        TypeBody::Record(r) => r
            .fields
            .iter()
            .map(|f| (f.name.name.clone(), f.type_ref.clone(), f.name.span))
            .collect(),
        _ => Vec::new(),
    }
}

/// The declared type of template `e`'s field `name`, for the emitter to encode a JSON data block's value.
pub fn field_type(
    e: &EmbedDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    name: &str,
) -> Option<TypeRef> {
    let head = e.template.as_ref()?.fields.as_ref()?;
    let record = fields_record(e, head, types).ok()?;
    record_fields(record)
        .into_iter()
        .find(|(n, _, _)| n == name)
        .map(|(_, t, _)| t)
}

fn nearest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    candidates
        .map(|c| (crate::exports::strsim(name, c), c))
        .filter(|(d, _)| *d <= 2)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// The diagnostic code of a tokeniser refusal.
pub fn refusal_code(kind: html_template::tokeniser::Kind) -> &'static str {
    use html_template::tokeniser::Kind;
    match kind {
        Kind::Unsupported => "bynk.template.unsupported_markup",
        Kind::Unquoted => "bynk.template.unquoted_attribute",
        Kind::InScript => "bynk.template.placeholder_in_script",
        Kind::InStyle => "bynk.template.placeholder_in_style",
        Kind::InCodeAttribute => "bynk.template.placeholder_in_code_attribute",
        Kind::Position => "bynk.template.placeholder_position",
        Kind::InRawText => "bynk.template.placeholder_in_raw_text",
        Kind::ForeignUnbalanced => "bynk.template.foreign_unbalanced",
        Kind::UrlPrefix => "bynk.template.url_prefix",
        Kind::Srcset => "bynk.template.srcset",
        Kind::CodeLoadingNotAsset => CODE_LOADING_NOT_ASSET,
        Kind::FragmentUnclosed => FRAGMENT_UNCLOSED_STATE,
    }
}

fn refusal_error(r: &html_template::Refusal, span: Span) -> CompileError {
    let mut err = CompileError::new(refusal_code(r.code), span, r.message.clone());
    if let Some(note) = &r.note {
        err = err.with_note(note.clone());
    }
    err
}

/// Check one template's text against its declaration, in `scope`. The plan,
/// when the template passes, and every diagnostic either way.
pub fn check_template(
    e: &EmbedDecl,
    text: &str,
    scope: &Scope<'_>,
) -> (Option<Plan>, Vec<Located>) {
    let mut out = Vec::new();
    let Some(head) = &e.template else {
        return (None, out);
    };
    if !scope.types.values().any(|d| is_html_decl(d)) {
        out.push(Located::Declaration(
            CompileError::new(
                NEEDS_BYNK_HTML,
                e.name.span,
                format!("template `{}` needs `uses bynk.html`", e.name.name),
            )
            .with_note("a template's value is `Html`, which `bynk.html` declares; add `uses bynk.html` to this unit"),
        ));
        return (None, out);
    }
    let mut fields: Vec<(String, TypeRef, Span)> = Vec::new();
    if let Some(ty) = &head.fields {
        match fields_record(e, ty, scope.types) {
            Ok(record) => {
                if crate::context_checks::type_carries_secret(&record.name.name, scope.types) {
                    out.push(Located::Declaration(secret_refusal(e, ty, record)));
                    return (None, out);
                }
                fields = record_fields(record);
            }
            Err(err) => {
                out.push(Located::Declaration(err));
                return (None, out);
            }
        }
    }
    let analysed = html_template::analyse_template(text);
    for r in &analysed.analysis.markup {
        let at = match r.at {
            At::Offset(o) => Span::new(
                o,
                o + text[o.min(text.len())..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8),
            ),
            At::Hole(h) => {
                let p = &analysed.split.placeholders[h];
                Span::new(p.start, p.end)
            }
        };
        out.push(Located::Template(
            refusal_error(r, at).with_label(e.path_span, "in this template"),
        ));
    }
    let (holes, used) = judge_placeholders(e, &fields, (text, &analysed), scope, &mut out);
    for (name, _, span) in &fields {
        if !used.contains(name) {
            out.push(Located::Declaration(
                CompileError::new(
                    UNUSED_FIELD,
                    e.name.span,
                    format!(
                        "field `{name}` is used by no placeholder of template `{}`",
                        e.name.name
                    ),
                )
                .with_label(*span, "the field is declared here")
                .with_note(format!(
                    "add `\\({name})` to `{}`, or remove the field",
                    e.path
                )),
            ));
        }
    }
    if !out.is_empty() {
        return (None, out);
    }
    let pieces = analysed.split.pieces.into_iter().map(|(_, s)| s).collect();
    (Some(Plan { pieces, holes }), out)
}

/// What a placeholder names, for the editor's index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceholderRef {
    /// A field of the template's fields record, as `"Record.field"`.
    Field(String),
    /// An asset in scope, by name (a code-loading attribute's value, §5.2).
    Asset(String),
}

/// The names a template's placeholders read: each placeholder's name span in the template's text
/// and what it names, for the editor's index, so that hover, go to definition, references, rename
/// and semantic tokens reach a placeholder as they reach a field or an asset written in code. A
/// placeholder the checker refuses is not one: one naming neither, or both (ambiguous), an asset outside a
/// code-loading attribute, a field inside one, or one in markup that is refused.
pub fn placeholder_refs(
    e: &EmbedDecl,
    text: &str,
    scope: &Scope<'_>,
) -> Vec<(Span, PlaceholderRef)> {
    let record = e
        .template
        .as_ref()
        .and_then(|h| h.fields.as_ref())
        .and_then(|ty| fields_record(e, ty, scope.types).ok());
    let fields = record.map(|r| record_fields(r)).unwrap_or_default();
    let analysed = html_template::analyse_template(text);
    let contexts = contexts_of(&analysed);
    analysed
        .split
        .placeholders
        .iter()
        .zip(contexts)
        // The reference is the name, not the whole `\(name)`, so a rename rewrites the name.
        .filter(|(p, _)| text.get(p.start + 2..p.start + 2 + p.name.len()) == Some(p.name.as_str()))
        .filter_map(|(p, judged)| {
            let span = Span::new(p.start + 2, p.start + 2 + p.name.len());
            let is_field = fields.iter().any(|(f, _, _)| *f == p.name);
            let is_asset = scope.assets.contains(&p.name);
            // As `judge_placeholders` decides: a name that is both is ambiguous; an asset fills
            // only a code-loading attribute and a field never does; a refused place binds nothing.
            match (judged, record, is_field, is_asset) {
                (Some(Ok(Context::CodeLoading { .. })), _, false, true) => {
                    Some((span, PlaceholderRef::Asset(p.name.clone())))
                }
                (Some(Ok(Context::CodeLoading { .. })), _, _, _) => None,
                (Some(Ok(_)), Some(r), true, false) => Some((
                    span,
                    PlaceholderRef::Field(format!("{}.{}", r.name.name, p.name)),
                )),
                _ => None,
            }
        })
        .collect()
}

/// What the template `e` may fill: the fields of its fields record and the assets in scope.
fn template_scope(e: &EmbedDecl, scope: &Scope<'_>) -> crate::index::TemplateScope {
    let fields = e
        .template
        .as_ref()
        .and_then(|h| h.fields.as_ref())
        .and_then(|ty| fields_record(e, ty, scope.types).ok())
        .map(|record| {
            record_fields(record)
                .into_iter()
                .map(|(name, ty, _)| crate::index::TemplateField {
                    kind: field_kind(&ty, scope.types),
                    ty: bynk_syntax::print::type_ref_to_string(&ty),
                    name,
                })
                .collect()
        })
        .unwrap_or_default();
    crate::index::TemplateScope {
        fields,
        assets: scope.assets.iter().cloned().collect(),
    }
}

/// One name the editor offers inside a placeholder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceholderCandidate {
    pub name: String,
    /// A field's type as written, or `asset`.
    pub detail: String,
    pub asset: bool,
}

/// The names to offer at `offset` of a template's `text`, when it is just after `\(` (and the
/// start of a name): the fields the placeholder's context accepts (`treatment`), or, in a
/// code-loading attribute, the assets in scope, which only an asset fills. Where the context is
/// refused or unknown every field is offered, so the author sees what the template declares.
/// `None` anywhere else, including after `\\(`, which is text and not a placeholder.
pub fn placeholder_candidates(
    text: &str,
    offset: usize,
    scope: &crate::index::TemplateScope,
) -> Option<Vec<PlaceholderCandidate>> {
    let is_name = |c: &char| c.is_alphanumeric() || *c == '_';
    let before = text.get(..offset)?;
    let typed: usize = before
        .chars()
        .rev()
        .take_while(is_name)
        .map(char::len_utf8)
        .sum();
    let head = &before[..offset - typed];
    let opener = head.strip_suffix("\\(")?;
    if opener.ends_with('\\') {
        return None;
    }
    // The name as it would stand complete, so the tokeniser can judge where it sits.
    let after = text.get(offset..)?;
    let rest: usize = after.chars().take_while(is_name).map(char::len_utf8).sum();
    let tail = offset + rest + usize::from(text[offset + rest..].starts_with(')'));
    let probe = format!("{head}__probe__){}", &text[tail..]);
    let analysed = html_template::analyse_template(&probe);
    let n = analysed
        .split
        .placeholders
        .iter()
        .position(|p| p.name == "__probe__")?;
    let judged = contexts_of(&analysed).into_iter().nth(n).flatten();
    let field = |f: &crate::index::TemplateField| PlaceholderCandidate {
        name: f.name.clone(),
        detail: f.ty.clone(),
        asset: false,
    };
    Some(match judged {
        Some(Ok(Context::CodeLoading { .. })) => scope
            .assets
            .iter()
            .map(|a| PlaceholderCandidate {
                name: a.clone(),
                detail: "asset".to_string(),
                asset: true,
            })
            .collect(),
        Some(Ok(context)) => scope
            .fields
            .iter()
            .filter(|f| treatment(&context, &f.kind).is_ok())
            .map(field)
            .collect(),
        _ => scope.fields.iter().map(field).collect(),
    })
}

/// What a context is and what it accepts, in words, for the editor's hover on a placeholder
/// (§12): the context and the type it takes, as the checker decides it (`treatment`).
pub fn describe_context(context: &Context) -> String {
    const SCALAR: &str = "a scalar (`String`, `Int`, `Float`, `Bool`, `Decimal`, `Duration`, `Instant` or a refinement of one)";
    match context {
        Context::Text => {
            format!("Element text: takes {SCALAR}, escaped as text, or `Html`, inserted as is")
        }
        Context::SelectText => format!("Text inside `<select>`: takes {SCALAR}, escaped as text"),
        Context::Rcdata { element } => {
            format!("Text of `<{element}>`: takes {SCALAR}, escaped as text")
        }
        Context::Attr { element, attr } => {
            format!("Attribute `{attr}` of `<{element}>`: takes {SCALAR}, escaped for an attribute")
        }
        Context::Url {
            element,
            attr,
            whole: true,
        } => format!("URL attribute `{attr}` of `<{element}>`: takes `Href`"),
        Context::Url {
            element,
            attr,
            whole: false,
        } => format!(
            "URL attribute `{attr}` of `<{element}>`, after a safe literal prefix: takes {SCALAR}, percent-encoded"
        ),
        Context::CodeLoading { element, attr } => format!(
            "Code-loading attribute `{attr}` of `<{element}>`: takes an asset in scope, filled at compile time"
        ),
        Context::JsonData => "Body of a JSON data block: takes any value with a JSON codec, written as JSON with `<`, `>`, `&` escaped".to_string(),
    }
}

/// The hover note for the placeholder at `offset` of a template's `text`: where the placeholder
/// sits and what fills it there, or why that place is refused. `None` off a placeholder.
pub fn describe_placeholder_at(text: &str, offset: usize) -> Option<String> {
    let analysed = html_template::analyse_template(text);
    let (n, _) = analysed
        .split
        .placeholders
        .iter()
        .enumerate()
        .find(|(_, p)| (p.start..p.end).contains(&offset))?;
    Some(match contexts_of(&analysed).into_iter().nth(n)? {
        Some(Ok(context)) => describe_context(&context),
        Some(Err(refusal)) => format!("Refused here: {}", refusal.message),
        None => "Not judged: the markup around it is refused".to_string(),
    })
}

/// Whether `context` is one a whole-URL `Href` fills (C5), for
/// `bynk.template.conflicting_contexts`: no type fills both it and another context.
fn takes_href(context: &Context) -> bool {
    matches!(context, Context::Url { whole: true, .. })
}

/// Each placeholder's judgement: its context, or the refusal to report.
fn contexts_of(
    analysed: &html_template::TemplateAnalysis,
) -> Vec<Option<Result<Context, html_template::Refusal>>> {
    let refused: BTreeMap<usize, _> = analysed.analysis.refused_holes().collect();
    (0..analysed.split.placeholders.len())
        .map(|n| match analysed.analysis.holes() {
            // A context is good only in accepted markup; a refusal always is.
            Ok(holes) => holes.get(n).cloned().flatten(),
            Err(_) => refused.get(&n).map(|r| Err((*r).clone())),
        })
        .collect()
}

/// `bynk.template.conflicting_contexts` for each field one placeholder uses as a
/// whole URL and another elsewhere, at the first of each; the names reported.
fn conflicts(
    e: &EmbedDecl,
    analysed: &html_template::TemplateAnalysis,
    contexts: &[Option<Result<Context, html_template::Refusal>>],
    out: &mut Vec<Located>,
) -> BTreeSet<String> {
    let mut href: BTreeMap<&str, Span> = BTreeMap::new();
    let mut other: BTreeMap<&str, Span> = BTreeMap::new();
    for (p, c) in analysed.split.placeholders.iter().zip(contexts) {
        let Some(Ok(c)) = c else { continue };
        if matches!(c, Context::CodeLoading { .. }) {
            continue;
        }
        let side = if takes_href(c) { &mut href } else { &mut other };
        side.entry(p.name.as_str())
            .or_insert(Span::new(p.start, p.end));
    }
    let mut named = BTreeSet::new();
    for (name, at) in &href {
        let Some(elsewhere) = other.get(name) else {
            continue;
        };
        named.insert(name.to_string());
        out.push(Located::Template(
            CompileError::new(
                CONFLICTING_CONTEXTS,
                *at,
                format!("`\\({name})` is a whole URL here and text or an attribute value elsewhere, and no type is both"),
            )
            .with_label(*elsewhere, "used here as text or an attribute value")
            .with_label(e.name.span, "in this template")
            .with_note(format!("a whole URL takes an `Href` and text takes a scalar; use two fields, or a scalar `{name}` here after a literal prefix such as `/`")),
        ));
    }
    named
}

/// Judge every placeholder of a template against its fields and the assets in
/// scope: each one's plan hole, the fields used, and a diagnostic in `out` for
/// each that is refused.
fn judge_placeholders(
    e: &EmbedDecl,
    fields: &[(String, TypeRef, Span)],
    (text, analysed): (&str, &html_template::TemplateAnalysis),
    scope: &Scope<'_>,
    out: &mut Vec<Located>,
) -> (Vec<PlanHole>, BTreeSet<String>) {
    let contexts = contexts_of(analysed);
    let conflicting = conflicts(e, analysed, &contexts, out);
    let without_fields = e.template.as_ref().is_some_and(|h| h.fields.is_none());
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut holes = Vec::new();
    for (p, judged) in analysed.split.placeholders.iter().zip(contexts) {
        let span = Span::new(p.start, p.end);
        let field = fields.iter().find(|(f, _, _)| *f == p.name);
        let asset = scope.assets.contains(&p.name);
        if field.is_some() {
            used.insert(p.name.clone());
        }
        // An asset fills a code-loading attribute, a field never does; a name that is both is
        // reported as ambiguous below.
        if let Some(Ok(Context::CodeLoading { element, attr })) = &judged
            && !(asset && field.is_some())
        {
            if asset {
                holes.push(PlanHole {
                    field: p.name.clone(),
                    treatment: Treatment::Asset,
                });
            } else {
                out.push(Located::Template(code_loading_refusal(
                    e,
                    span,
                    &p.name,
                    element,
                    attr,
                    field.is_some(),
                )));
            }
            continue;
        }
        if without_fields {
            out.push(Located::Template(
                CompileError::new(
                    PLACEHOLDER_WITHOUT_FIELDS,
                    span,
                    format!("template `{}` has no fields, so `\\({})` fills nothing", e.name.name, p.name),
                )
                .with_label(e.name.span, "declared without a fields type")
                .with_note(format!("declare the fields, `template {}: Fields = \"…\"`, or write `&#92;({})` for the text itself", e.name.name, p.name)),
            ));
            continue;
        }
        if field.is_some() && asset {
            out.push(Located::Template(
                CompileError::new(
                    AMBIGUOUS_PLACEHOLDER,
                    span,
                    format!("`\\({})` names both a field and an asset in scope", p.name),
                )
                .with_label(e.name.span, "in this template")
                .with_note(
                    "rename the field or the asset, so the placeholder can only mean one of them",
                ),
            ));
            continue;
        }
        let Some((_, ty, field_span)) = field else {
            out.push(Located::Template(unknown_placeholder(
                e, span, &p.name, asset, fields,
            )));
            continue;
        };
        let context = match judged {
            Some(Ok(c)) => c,
            Some(Err(r)) => {
                out.push(Located::Template(placeholder_refusal(
                    e,
                    &r,
                    span,
                    (text, &p.name),
                )));
                continue;
            }
            // Not judged: the markup was refused before it.
            None => continue,
        };
        if conflicting.contains(&p.name) {
            continue;
        }
        match treatment(&context, &field_kind(ty, scope.types)) {
            Ok(t) => holes.push(PlanHole {
                field: p.name.clone(),
                treatment: t,
            }),
            Err((code, message, note)) => out.push(Located::Template(
                CompileError::new(code, span, message)
                    .with_note(note)
                    .with_label(*field_span, "the field is declared here"),
            )),
        }
    }
    (holes, used)
}

/// A refused placeholder's diagnostic, with a hint when it sits in code.
fn placeholder_refusal(
    e: &EmbedDecl,
    r: &html_template::Refusal,
    span: Span,
    (text, name): (&str, &str),
) -> CompileError {
    let mut err = refusal_error(r, span).with_label(e.name.span, "in this template");
    if r.code == html_template::tokeniser::Kind::Unquoted
        && let Some(fix) = quoted_value(text, span)
    {
        // Quoting changes what the template means only by making the placeholder safe, but the
        // value's extent is read from the text, so it is offered, never applied by fix-all.
        err = err.with_suggestion(
            "quote the attribute value",
            vec![fix],
            bynk_syntax::error::Applicability::MaybeIncorrect,
        );
    }
    if matches!(
        r.code,
        html_template::tokeniser::Kind::InScript
            | html_template::tokeniser::Kind::InStyle
            | html_template::tokeniser::Kind::InRawText
    ) {
        err = err.with_note(format!(
            "if `\\({name})` here is text, not a placeholder, rewrite it so it is not a backslash, `(`, a name and `)`"
        ));
    }
    err
}

/// The edit that quotes the unquoted attribute value a placeholder at `span` is in: the value runs
/// from after the `=` to the next blank or `>`, and is wrapped in `"`. `None` when the value holds
/// a character a quoted value would change the meaning of (a quote, `<`, `=` or a backtick), where
/// the author has to decide.
fn quoted_value(text: &str, span: Span) -> Option<(Span, String)> {
    let before = text.get(..span.start)?;
    // The attribute starts after the last blank or `>` before the placeholder, and its value
    // after the attribute's own first `=`: a later `=` is part of the value, which is refused.
    let attr = before
        .rfind(|c: char| c.is_whitespace() || c == '>')
        .map_or(0, |i| i + 1);
    let start = attr + before[attr..].find('=')? + 1;
    let after = text.get(span.end..)?;
    let len = after
        .char_indices()
        .find(|(i, c)| c.is_whitespace() || *c == '>' || after[*i..].starts_with("/>"))
        .map_or(after.len(), |(i, _)| i);
    let value = text.get(start..span.end + len)?;
    if value.contains(['"', '\'', '<', '=', '`']) {
        return None;
    }
    Some((Span::new(start, span.end + len), format!("\"{value}\"")))
}

/// `bynk.template.code_loading_not_asset` for a placeholder in a code-loading
/// attribute that names a field, or `unknown_placeholder` for one that names nothing.
fn code_loading_refusal(
    e: &EmbedDecl,
    span: Span,
    name: &str,
    element: &str,
    attr: &str,
    is_field: bool,
) -> CompileError {
    if is_field {
        return CompileError::new(
            CODE_LOADING_NOT_ASSET,
            span,
            format!("`<{element} {attr}>` takes an asset, and `\\({name})` is a field"),
        )
        .with_label(e.name.span, "in this template")
        .with_note(format!("`{attr}` decides what code the page runs, so only an asset the service ships fills it: declare `asset {name} = \"…\"` and drop the field, or write the URL literally"));
    }
    CompileError::new(
        UNKNOWN_PLACEHOLDER,
        span,
        format!("`\\({name})` names no asset in scope"),
    )
    .with_label(e.name.span, "in this template")
    .with_note(format!(
        "`<{element} {attr}>` takes an asset by its name, as `asset {name} = \"…\"` declares one"
    ))
}

/// `bynk.template.unknown_placeholder`, with an asset's note or the nearest field.
fn unknown_placeholder(
    e: &EmbedDecl,
    span: Span,
    name: &str,
    asset: bool,
    fields: &[(String, TypeRef, Span)],
) -> CompileError {
    let mut err = CompileError::new(
        UNKNOWN_PLACEHOLDER,
        span,
        format!("`\\({name})` names no field of template `{}`", e.name.name),
    )
    .with_label(e.name.span, "in this template");
    if asset {
        err = err.with_note(format!("`{name}` is an asset; an asset fills only a code-loading attribute, such as `<script src>`"));
    } else if let Some(near) = nearest(name, fields.iter().map(|(f, _, _)| f.as_str())) {
        err = err.with_note(format!("did you mean `{near}`?"));
    }
    err
}

pub(crate) type Mismatch = (&'static str, String, String);

/// The treatment a field of `kind` gets in `context`, or why it is refused.
pub(crate) fn treatment(context: &Context, kind: &FieldKind) -> Result<Treatment, Mismatch> {
    let shown = match kind {
        FieldKind::Scalar(b) => b.name().to_string(),
        FieldKind::Html => "Html".to_string(),
        FieldKind::Href => "Href".to_string(),
        FieldKind::Secret => "a secret".to_string(),
        FieldKind::Asset => "an `Asset`".to_string(),
        FieldKind::Data(n) | FieldKind::Other(n) => n.clone(),
    };
    const SCALARS: &str =
        "`String`, `Int`, `Float`, `Bool`, `Decimal`, `Duration`, `Instant` or a refinement of one";
    match (context, kind) {
        (_, FieldKind::Secret) => Err((
            SECRET_PLACEHOLDER,
            "a secret can never reach a page".to_string(),
            "`Secret`, `Authorization` and `ApiKeyValue` are refused in every context".to_string(),
        )),
        (Context::Text, FieldKind::Scalar(b)) | (Context::SelectText, FieldKind::Scalar(b)) => {
            Ok(Treatment::Text(*b))
        }
        (Context::Rcdata { .. }, FieldKind::Scalar(b)) => Ok(Treatment::Text(*b)),
        (Context::Attr { .. }, FieldKind::Scalar(b)) => Ok(Treatment::Attr(*b)),
        (Context::Text, FieldKind::Html) => Ok(Treatment::Html),
        (Context::Url { whole: true, .. }, FieldKind::Href) => Ok(Treatment::Href),
        (Context::Url { whole: false, .. }, FieldKind::Scalar(b)) => Ok(Treatment::UrlPart(*b)),
        (Context::Url { whole: true, attr, .. }, _) => Err((
            CONTEXT_TYPE,
            format!("`{shown}` cannot be the whole value of `{attr}`"),
            format!("a whole URL takes an `Href`: change the field's type to `Href`, or build the `Href` with `Href.of(s)` (which refuses `javascript:` and every scheme but `http`, `https`, `mailto` and `tel`) and `match` on it where the template is filled; or write a literal prefix, such as `{attr}=\"/orders/\\(id)\"`, before a scalar"),
        )),
        (Context::Url { attr, .. }, _) => Err((
            CONTEXT_TYPE,
            format!("`{shown}` cannot follow a URL prefix in `{attr}`"),
            format!("after a literal prefix, `{attr}` takes a scalar ({SCALARS}), percent-encoded; an `Href` is a whole URL, so make it the whole value"),
        )),
        (Context::JsonData, FieldKind::Scalar(_) | FieldKind::Data(_)) => Ok(Treatment::Json),
        (Context::JsonData, _) => Err((
            JSON_NOT_CODABLE,
            if matches!(kind, FieldKind::Asset) {
                format!("{shown} has no JSON codec, so a JSON data block cannot take it")
            } else {
                format!("`{shown}` has no JSON codec, so a JSON data block cannot take it")
            },
            "a JSON data block takes a value `Json.encode` accepts: a scalar, a record, a list, an option and so on; `Html`, `Href`, an `Asset` and a function are not data".to_string(),
        )),
        (Context::CodeLoading { .. }, FieldKind::Asset) => Ok(Treatment::Asset),
        (Context::CodeLoading { element, attr }, _) => Err((
            CODE_LOADING_NOT_ASSET,
            format!("`<{element} {attr}>` takes an asset, not a field"),
            format!("`{attr}` decides what code the page runs, so only an asset the service ships fills it"),
        )),
        (_, FieldKind::Asset) => Err((
            CONTEXT_TYPE,
            "an `Asset` can only be the whole value of a code-loading attribute".to_string(),
            "an asset fills `<script src>` and the other attributes that load code; for a link, use `Href.asset(a)`".to_string(),
        )),
        (_, FieldKind::Href) => Err((
            CONTEXT_TYPE,
            "an `Href` can only be the whole value of a URL attribute".to_string(),
            "an `Href` fills `href`, `src` and the other URL attributes; to show the URL as text, pass `h.toString()` in a `String` field".to_string(),
        )),
        (Context::Rcdata { element }, FieldKind::Html) => Err((
            HTML_IN_RCDATA,
            format!("an `Html` value cannot be the text of `<{element}>`"),
            format!("the text of `<{element}>` is never parsed as markup, so it takes a scalar, escaped as text; pass the text instead"),
        )),
        (Context::SelectText, FieldKind::Html) => Err((
            CONTEXT_TYPE,
            "an `Html` value cannot be inside `<select>`".to_string(),
            "inside `<select>` a browser ignores most tags, so markup could change how the rest of the page is read; pass the text instead".to_string(),
        )),
        (Context::Attr { attr, .. }, FieldKind::Html) => Err((
            CONTEXT_TYPE,
            format!("an `Html` value cannot be the value of `{attr}`"),
            format!("an attribute value takes a scalar ({SCALARS}), escaped for an attribute; markup is not text"),
        )),
        (Context::Text, FieldKind::Other(_) | FieldKind::Data(_)) => Err((
            CONTEXT_TYPE,
            format!("`{shown}` cannot fill element text"),
            format!("element text takes {SCALARS}, escaped as text, or `Html`, inserted as is"),
        )),
        (_, FieldKind::Other(_) | FieldKind::Data(_)) => Err((
            CONTEXT_TYPE,
            format!("`{shown}` cannot fill this placeholder"),
            format!("it takes {SCALARS}, escaped for where it sits"),
        )),
    }
}

/// The names template `e` may read as assets once it has passed its check, for its
/// emission, which has no unit tables: every placeholder that names no field.
pub fn checked_asset_names(
    e: &EmbedDecl,
    text: &str,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> BTreeSet<String> {
    let fields: BTreeSet<String> = e
        .template
        .as_ref()
        .and_then(|h| h.fields.as_ref())
        .and_then(|f| fields_record(e, f, types).ok())
        .map(|r| record_fields(r).into_iter().map(|(n, _, _)| n).collect())
        .unwrap_or_default();
    html_template::placeholders::split(text)
        .placeholders
        .into_iter()
        .map(|p| p.name)
        .filter(|n| !fields.contains(n))
        .collect()
}

/// The asset names visible in `unit`: its own and those of the commons it
/// `uses` (a used commons' `private` assets stay in it).
fn visible_assets(
    unit: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    if let Some(t) = unit_tables.get(unit) {
        out.extend(t.assets.keys().cloned());
    }
    for used in unit_uses.get(unit).into_iter().flatten() {
        if let Some(t) = unit_tables.get(used) {
            out.extend(
                t.assets
                    .iter()
                    .filter(|(_, d)| d.private.is_none())
                    .map(|(n, _)| n.clone()),
            );
        }
    }
    out
}

/// Every checked template, by declaring unit and name.
pub type Plans = BTreeMap<(String, String), Plan>;

/// The project's units as a template check needs them.
pub struct Units<'a> {
    pub parsed: &'a [ParsedFile],
    pub tables: &'a HashMap<String, UnitTable>,
    pub uses: &'a HashMap<String, Vec<String>>,
}

/// Check every template the project declares against its file's text (keyed by
/// normalised path, as `embeds::read_declared_embeds` reads it), and the gate.
/// A template whose text was not read (a missing or refused file, reported
/// already) is skipped. Each template file read is added to `snapshots` under
/// its path, so a renderer can show a diagnostic at its line.
pub fn phase_templates(
    units: &Units<'_>,
    texts: &BTreeMap<String, String>,
    policy: &crate::stability::StabilityPolicy,
    errors: &mut ErrorSink,
    mut refs: Option<&mut crate::index::RefSink>,
) -> Plans {
    let mut plans = Plans::new();
    for pf in units.parsed {
        for item in pf.items() {
            let CommonsItem::Embed(e) = item else {
                continue;
            };
            let Some(head) = &e.template else {
                continue;
            };
            if !pf.is_synthetic()
                && let Some(err) = policy.check(TEMPLATE_ITEM, head.keyword)
            {
                errors.push_for(Some(&pf.identity_path()), err);
            }
            if crate::embeds::path_errors(e).is_some() {
                continue;
            }
            let key = bynk_project::assets::normalise_asset_path(&e.path);
            let Some(text) = texts.get(&key) else {
                continue;
            };
            let unit = pf.unit().name().joined();
            let types = crate::symbols::combined_types_for(&unit, units.tables, units.uses);
            let assets = visible_assets(&unit, units.tables, units.uses);
            let scope = Scope {
                types: &types,
                assets: &assets,
            };
            let (plan, diagnostics) = check_template(e, text, &scope);
            // The editor's index: each placeholder is a reference to the field it reads.
            if let Some(refs) = refs.as_deref_mut() {
                refs.record_template_scope(Path::new(&key), template_scope(e, &scope));
                refs.enter_file(Path::new(&key), &unit, pf.is_synthetic());
                for (span, named) in placeholder_refs(e, text, &scope) {
                    match named {
                        PlaceholderRef::Field(name) => {
                            refs.record(span, crate::index::SymbolKind::Field, &name)
                        }
                        PlaceholderRef::Asset(name) => {
                            refs.record(span, crate::index::SymbolKind::Asset, &name)
                        }
                    }
                }
            }
            for d in diagnostics {
                match d {
                    Located::Declaration(err) => errors.push_for(Some(&pf.identity_path()), err),
                    Located::Template(err) => errors.push_for(Some(Path::new(&key)), err),
                }
            }
            if let Some(plan) = plan {
                plans.insert((unit, e.name.name.clone()), plan);
            }
        }
    }
    plans
}

/// The texts of the declared template files, as the editor reads them: from
/// the overlay (an unsaved buffer) or the disk, under the embed size cap. Only
/// files a `template` declaration names are read.
pub fn read_template_texts(
    project_root: &Path,
    parsed: &[ParsedFile],
    overlay: &HashMap<std::path::PathBuf, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pf in parsed {
        for item in pf.items() {
            let CommonsItem::Embed(e) = item else {
                continue;
            };
            if !e.is_template() || crate::embeds::path_errors(e).is_some() {
                continue;
            }
            let key = bynk_project::assets::normalise_asset_path(&e.path);
            if out.contains_key(&key) {
                continue;
            }
            let abs = project_root.join(&key);
            let bytes = match overlay.get(&abs) {
                Some(text) => text.clone().into_bytes(),
                None => match std::fs::read(&abs) {
                    Ok(b) => b,
                    Err(_) => continue,
                },
            };
            if bytes.len() > crate::embeds::MAX_EMBED_BYTES {
                continue;
            }
            if let Ok(text) = crate::embeds::embedded_text(&bytes) {
                out.insert(key, text);
            }
        }
    }
    out
}

/// A template's name as a placeholder-less value, or a `.fill` receiver: the
/// declaration, when `name` names a template in `embeds`.
pub fn template_named<'a>(
    name: &Ident,
    embeds: &'a HashMap<String, EmbedDecl>,
) -> Option<&'a EmbedDecl> {
    embeds.get(&name.name).filter(|e| e.is_template())
}

/// The hidden type names written in a unit (`resolver::check_hidden_type_names`)
/// and, typed HTML (#3927, §14), its uses of `bynk.html`'s experimental types
/// while the project's policy blocks them. #5621: and those of the experimental types of a unit
/// consumed whole (`table.first_party_whole`), which no `consumes` list names. One that a list names is refused there.
pub fn hidden_or_gated_types(
    resolved: &crate::resolver::ResolvedCommons,
    hidden: &BTreeMap<String, String>,
    table: &UnitTable,
) -> Vec<CompileError> {
    let items = &resolved.commons.items;
    let mut out = crate::resolver::check_hidden_type_names(items, hidden);
    let policy = &resolved.stability.policy;
    let gated: BTreeMap<String, String> = resolved
        .types
        .iter()
        .filter_map(|(name, d)| {
            if is_html_decl(d) {
                Some((name.clone(), HTML_ITEM.to_string()))
            } else if is_href_decl(d) {
                Some((name.clone(), HREF_ITEM.to_string()))
            } else {
                crate::project_model::firstparty_unit_for(d.span.file)
                    .filter(|unit| table.first_party_whole.contains(unit.name))
                    .map(|unit| (name.clone(), format!("{}.{}", unit.name, d.name.name)))
            }
        })
        .filter(|(_, path)| policy.blocks(path))
        .collect();
    if !gated.is_empty() {
        out.extend(crate::resolver::check_gated_type_names(
            items, &gated, policy,
        ));
    }
    out
}

/// What [`editor_phase`] reads: the project root, the editor's overlay, the parsed files, the
/// unit tables and each unit's `uses`.
pub type EditorUnits<'a> = (
    &'a Path,
    &'a HashMap<std::path::PathBuf, String>,
    &'a [ParsedFile],
    &'a HashMap<String, UnitTable>,
    &'a HashMap<String, Vec<String>>,
);

/// The editor's embed and template phase (`analysis::analyse_project_inner`): every declared embed
/// names a file in `embeds/` (`embeds::phase_embed_files`), then each template's text is read from
/// the overlay or the disk ([`read_template_texts`]) and checked ([`phase_templates`]), and joins
/// `snapshots`, so the language server publishes its diagnostics at the template's own line.
pub fn editor_phase(
    (project_root, overlay, parsed, tables, uses): EditorUnits<'_>,
    policy: &crate::stability::StabilityPolicy,
    snapshots: &mut Vec<(std::path::PathBuf, String)>,
    errors: &mut ErrorSink,
    refs: &mut crate::index::RefSink,
) {
    let available = bynk_project::assets::list_embed_files(project_root).ok();
    crate::embeds::phase_embed_files(parsed, available.as_ref(), errors);
    let texts = read_template_texts(project_root, parsed, overlay);
    let units = Units {
        parsed,
        tables,
        uses,
    };
    phase_templates(&units, &texts, policy, errors, Some(refs));
    for (key, text) in texts {
        let path = std::path::PathBuf::from(&key);
        if !snapshots.iter().any(|(p, _)| *p == path) {
            snapshots.push((path, text));
        }
    }
}

#[cfg(test)]
mod quoted_value_tests {
    use super::*;

    /// The quoted text for the placeholder `\(v)` in `text`, or `None` when no fix is offered.
    fn fixed(text: &str) -> Option<String> {
        let at = text.find("\\(v)").expect("a placeholder");
        let (span, quoted) = quoted_value(text, Span::new(at + 2, at + 3))?;
        Some(format!(
            "{}{quoted}{}",
            &text[..span.start],
            &text[span.end..]
        ))
    }

    #[test]
    fn a_bare_placeholder_is_quoted() {
        assert_eq!(
            fixed("<img alt=\\(v)>").as_deref(),
            Some("<img alt=\"\\(v)\">")
        );
    }

    #[test]
    fn text_before_and_after_the_placeholder_is_in_the_value() {
        assert_eq!(
            fixed("<img alt=x\\(v)y>").as_deref(),
            Some("<img alt=\"x\\(v)y\">")
        );
    }

    #[test]
    fn a_value_ends_at_a_blank_or_a_self_closing_slash() {
        assert_eq!(
            fixed("<img alt=\\(v) title=t>").as_deref(),
            Some("<img alt=\"\\(v)\" title=t>")
        );
        assert_eq!(
            fixed("<img alt=\\(v)/>").as_deref(),
            Some("<img alt=\"\\(v)\"/>")
        );
    }

    #[test]
    fn a_value_with_an_inner_equals_gets_no_fix() {
        // The `=` after `href`'s own is part of the value: quoting only the placeholder, or
        // from the later `=`, would be wrong.
        assert_eq!(fixed("<a href=/x?a=\\(v)>"), None);
    }

    #[test]
    fn a_value_with_a_quote_or_a_backtick_gets_no_fix() {
        assert_eq!(fixed("<a title=\\(v)'x>"), None);
        assert_eq!(fixed("<a title=\\(v)\"x>"), None);
        assert_eq!(fixed("<a title=`\\(v)>"), None);
    }

    #[test]
    fn a_placeholder_that_is_not_in_a_value_gets_no_fix() {
        // An attribute name: no `=` before it in its own attribute.
        assert_eq!(fixed("<a \\(v)=x>"), None);
    }
}
