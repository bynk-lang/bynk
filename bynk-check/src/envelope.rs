//! The envelope-refinement track, S5 and S6 (`design/tracks/envelope-refinement.md`): an actor's
//! `envelope` clauses, and the handlers of one route told apart by them.
//!
//! An envelope field is a fact about the request, a header, read after the actor's scheme has
//! verified it (ADR 1203, ADR 1205). `bynk_project::envelope_types` declares the record type its
//! values have; the rules here are the ones the actor and its routes add.
//!
//! A refinement of such an actor whose `where` reads envelope fields is a *discriminator*: it
//! selects among the handlers of one method and path, all `by` one base actor, and never admits or
//! refuses a caller (ADR 1207, ADR 1208).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use bynk_syntax::CompileError;
use bynk_syntax::ast::{
    ActorDecl, BinOp, ByClause, Expr, ExprKind, Handler, HandlerKind, HttpMethod, TypeDecl,
    TypeRef, expr_children,
};
use bynk_syntax::span::Span;

use crate::actors::Scheme;
use crate::stability::StabilityPolicy;
use crate::symbols::UnitTable;

/// The `[unstable] allow` entry that admits the clause, its separators and the discriminators.
pub const GATE: &str = "bynk.actor.envelope";

/// The names a predicate's scope keeps for what a scheme produces (ADR 1205).
const SCHEME_OUTPUTS: &[&str] = &["identity", "claims"];

/// What the emitter needs of a route whose actor declares an envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvelopeSeam {
    /// The `by` binder, or `None` for `by <Actor>`.
    pub binder: Option<String>,
    /// The record type the headers are decoded into.
    pub type_name: String,
}

/// The actor `name` resolves to that declares an envelope: itself, or the base it refines.
fn enveloped<'a>(name: &str, actors: &'a HashMap<String, ActorDecl>) -> Option<&'a ActorDecl> {
    let actor = actors.get(name)?;
    let base = match &actor.refinement {
        Some(r) => actors.get(&r.base.name)?,
        None => actor,
    };
    (!base.envelope.is_empty() && is_signature(base)).then_some(base)
}

fn is_signature(actor: &ActorDecl) -> bool {
    actor.auth.as_ref().and_then(|a| Scheme::from_name(&a.name)) == Some(Scheme::Signature)
}

/// The envelope of an HTTP handler's single actor, when it declares one.
pub fn envelope_seam_for(
    handler: &Handler,
    actors: &HashMap<String, ActorDecl>,
) -> Option<EnvelopeSeam> {
    if !matches!(handler.kind, HandlerKind::Http { .. }) {
        return None;
    }
    envelope_seam_for_by(handler.by_clause.as_ref()?, actors)
}

/// [`envelope_seam_for`] from the `by` clause alone.
pub fn envelope_seam_for_by(
    by: &ByClause,
    actors: &HashMap<String, ActorDecl>,
) -> Option<EnvelopeSeam> {
    if by.is_sum() {
        return None;
    }
    let base = enveloped(&by.primary().name, actors)?;
    Some(EnvelopeSeam {
        binder: by.binder.as_ref().map(|b| b.name.clone()),
        type_name: base.envelope_type_name(),
    })
}

/// The record type of the envelope the actor `name` carries, itself or through its base.
pub fn envelope_type_of(name: &str, actors: &HashMap<String, ActorDecl>) -> Option<String> {
    Some(enveloped(name, actors)?.envelope_type_name())
}

/// The actor whose envelope a refinement's predicate reads, when its base declares one.
pub fn discriminator_base<'a>(
    actor: &ActorDecl,
    actors: &'a HashMap<String, ActorDecl>,
) -> Option<&'a ActorDecl> {
    actor.refinement.as_ref()?;
    enveloped(&actor.name.name, actors)
}

/// The name of the discriminator a `by` clause names, which tells its handler from the others of
/// its route.
pub fn arm_of(by: &ByClause, actors: &HashMap<String, ActorDecl>) -> Option<String> {
    if by.is_sum() {
        return None;
    }
    let actor = actors.get(&by.primary().name)?;
    discriminator_base(actor, actors)?;
    Some(actor.name.name.clone())
}

/// The rules on one actor's envelope clauses.
pub(crate) fn check_actor_envelope(
    actor: &ActorDecl,
    policy: &StabilityPolicy,
    types: &HashMap<String, Arc<TypeDecl>>,
    errors: &mut Vec<CompileError>,
) {
    let used = actor.envelope.first().map(|f| f.name.span);
    if let Some(at) = used.or(actor.open_separator)
        && let Some(err) = policy.check(GATE, at)
    {
        errors.push(err);
    }
    let Some(first) = actor.envelope.first() else {
        return;
    };
    if !is_signature(actor) {
        let scheme = actor.auth.as_ref().map_or("", |a| a.name.as_str());
        errors.push(
            CompileError::new(
                "bynk.actor.envelope_scheme_unsupported",
                first.span,
                format!("a `{scheme}` actor does not take an `envelope` clause"),
            )
            .with_note(
                "only a `Signature` actor declares an envelope for now; read the header in the handler, as a field of a typed `headers` record",
            ),
        );
        return;
    }
    let signature_headers: Vec<String> = ["header", "timestamp"]
        .iter()
        .filter_map(|k| actor.scheme_arg(k)?.value.as_str())
        .map(str::to_ascii_lowercase)
        .collect();
    for f in &actor.envelope {
        let name = f.name.name.as_str();
        if SCHEME_OUTPUTS.contains(&name) {
            errors.push(
                CompileError::new(
                    "bynk.actor.envelope_name_reserved",
                    f.name.span,
                    format!("an envelope field cannot be named `{name}`"),
                )
                .with_note(
                    "`identity` and `claims` name what an actor's scheme verified; an envelope field is a fact about the request, so give it another name",
                ),
            );
        }
        match f.header() {
            Some(header) if f.source.name == "Header" => {
                if signature_headers.contains(&header.to_ascii_lowercase()) {
                    errors.push(
                        CompileError::new(
                            "bynk.http.headers_field_consumed",
                            f.source_arg.span,
                            format!(
                                "envelope field `{name}` reads the `{header}` header, which the signature check of `{}` consumes",
                                actor.name.name
                            ),
                        )
                        .with_note("the router checks this header and the handler never sees it; drop the field"),
                    );
                }
            }
            _ => errors.push(
                CompileError::new(
                    "bynk.actor.envelope_source_unsupported",
                    f.source.span.merge(f.source_arg.span),
                    "an envelope field is read from `Header(\"<name>\")`",
                )
                .with_note("the argument is the header's name, written as a string literal"),
            ),
        }
        if !crate::context_checks::is_query_field_type(&f.type_ref, types)
            && !unknown_type(&f.type_ref, types)
        {
            errors.push(
                CompileError::new(
                    "bynk.http.headers_field_not_stringy",
                    f.type_ref.span(),
                    format!(
                        "envelope field `{name}` has type `{}`, which a header cannot carry",
                        crate::context_checks::ts_type_ref_display(&f.type_ref),
                    ),
                )
                .with_note(
                    "a header field is a `String`, `Int`, `Bool`, `Decimal`, an enum, or a refined or opaque type over one, optionally in an `Option` or a `List` (a comma-separated list)",
                ),
            );
        }
    }
}

/// Whether `t` names a type that does not exist, which the resolver reports.
fn unknown_type(t: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    match t {
        TypeRef::Named(id) => !types.contains_key(&id.name),
        TypeRef::Option(inner, _) | TypeRef::List(inner, _) => unknown_type(inner, types),
        _ => false,
    }
}

/// `bynk.actor.envelope_in_sum`: an actor with an envelope is not a member of an actor sum, whose
/// arms carry an identity and no envelope.
pub(crate) fn check_sum_member(
    member: &bynk_syntax::ast::Ident,
    actors: &HashMap<String, ActorDecl>,
    errors: &mut Vec<CompileError>,
) {
    if enveloped(&member.name, actors).is_none() {
        return;
    }
    errors.push(
        CompileError::new(
            "bynk.actor.envelope_in_sum",
            member.span,
            format!(
                "`{}` declares an envelope, so it cannot be a member of an actor sum",
                member.name
            ),
        )
        .with_note("name it alone, `by h: Actor`, on a route of its own"),
    );
}

/// Every name `e` mentions as a bare identifier.
fn mentioned(e: &Expr, out: &mut BTreeSet<String>) {
    if let ExprKind::Ident(id) = &e.kind {
        out.insert(id.name.clone());
    }
    for child in expr_children(e) {
        mentioned(child, out);
    }
}

/// The rules on a discriminator's predicate that its names decide: it reads the envelope, and only
/// the envelope (ADR 1208). Whether it may be type-checked and emitted.
pub(crate) fn check_discriminator(
    actor: &ActorDecl,
    base: &ActorDecl,
    errors: &mut Vec<CompileError>,
) -> bool {
    let Some(r) = &actor.refinement else {
        return false;
    };
    let mut names = BTreeSet::new();
    mentioned(&r.predicate, &mut names);
    let scheme = SCHEME_OUTPUTS.iter().find(|n| names.contains(**n));
    let reads_envelope = base.envelope.iter().any(|f| names.contains(&f.name.name));
    if let Some(output) = scheme {
        errors.push(if reads_envelope {
            CompileError::new(
                "bynk.actor.predicate_mixes_admission_and_envelope",
                r.predicate.span,
                format!(
                    "the predicate of `{}` reads both `{output}` and the envelope",
                    actor.name.name
                ),
            )
            .with_note(
                "a header is the sender's to choose, so it selects which handler runs and never decides who is admitted; test `identity` and `claims` in one refinement, or in the handler, and the envelope in another",
            )
        } else {
            CompileError::new(
                "bynk.actor.refinement_predicate_unsupported",
                r.predicate.span,
                format!("a `Signature` actor has no `{output}` to test"),
            )
            .with_note("a refinement of one tests its envelope fields")
        });
        return false;
    }
    if !reads_envelope {
        errors.push(
            CompileError::new(
                "bynk.actor.refinement_predicate_unsupported",
                r.predicate.span,
                format!(
                    "the predicate of `{}` reads no envelope field of `{}`",
                    actor.name.name, base.name.name
                ),
            )
            .with_note(
                "a refinement of a `Signature` actor selects a handler by an envelope field, as in `actor Push = GitHub where event == \"push\"`",
            ),
        );
        return false;
    }
    crate::actors::is_open_admission(&r.predicate)
}

/// A value an envelope field is compared with: `"push"`, `Some("push")`, or `None`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Literal {
    Text(String),
    Some(String),
    None,
}

fn unparen(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Paren(inner) => unparen(inner),
        _ => e,
    }
}

fn literal(e: &Expr) -> Option<Literal> {
    match &unparen(e).kind {
        ExprKind::StrLit(s, None) => Some(Literal::Text(s.clone())),
        ExprKind::None => Some(Literal::None),
        ExprKind::Some(inner) => match &unparen(inner).kind {
            ExprKind::StrLit(s, None) => Some(Literal::Some(s.clone())),
            _ => None,
        },
        _ => None,
    }
}

/// `f == L`, or an `||` of such equalities on one field: the field and the literals.
fn equality(e: &Expr) -> Option<(String, BTreeSet<Literal>)> {
    let ExprKind::BinOp(op, l, r) = &unparen(e).kind else {
        return None;
    };
    match op {
        BinOp::Eq => {
            let field = |x: &Expr| match &unparen(x).kind {
                ExprKind::Ident(id) => Some(id.name.clone()),
                _ => None,
            };
            let (name, value) = match (field(l), literal(r)) {
                (Some(n), Some(v)) => (n, v),
                _ => (field(r)?, literal(l)?),
            };
            Some((name, BTreeSet::from([value])))
        }
        BinOp::Or => {
            let (name, mut values) = equality(l)?;
            let (other, more) = equality(r)?;
            values.extend(more);
            (name == other).then_some((name, values))
        }
        _ => None,
    }
}

/// The equalities a predicate requires: itself, or each `&&` conjunct that is one (ADR 1209).
fn required_equalities(e: &Expr, out: &mut Vec<(String, BTreeSet<Literal>)>) {
    if let ExprKind::BinOp(BinOp::And, l, r) = &unparen(e).kind {
        required_equalities(l, out);
        required_equalities(r, out);
    } else if let Some(eq) = equality(e) {
        out.push(eq);
    }
}

/// Whether two discriminators can never both match, by the one rule ADR 1209 admits: a field each
/// compares with literals, whose sets share none.
fn provably_disjoint(a: &Expr, b: &Expr) -> bool {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    required_equalities(a, &mut left);
    required_equalities(b, &mut right);
    left.iter()
        .any(|(f, xs)| right.iter().any(|(g, ys)| f == g && xs.is_disjoint(ys)))
}

/// A route some handler of is `by` a discriminator: its handlers, in source order.
type Routes<'a> = BTreeMap<(String, &'static str, String), Vec<&'a Handler>>;

fn discriminated_routes(table: &UnitTable) -> Routes<'_> {
    let mut routes: Routes<'_> = BTreeMap::new();
    for service in table.services.values() {
        for h in &service.handlers {
            if let HandlerKind::Http { method, path, .. } = &h.kind {
                let key = (service.name.name.clone(), method.as_str(), path.clone());
                routes.entry(key).or_default().push(h);
            }
        }
    }
    routes.retain(|_, hs| {
        hs.iter()
            .filter_map(|h| h.by_clause.as_ref())
            .any(|by| arm_of(by, &table.actors).is_some())
    });
    routes
}

/// The routes whose handlers repeat a method and path on purpose, as `(service, method, path)`.
pub(crate) fn discriminated_route_keys(
    table: &UnitTable,
) -> BTreeSet<(String, &'static str, String)> {
    discriminated_routes(table).into_keys().collect()
}

/// The rules on routes whose actor declares an envelope. ADR 1207, ADR 1209, ADR 1210: the handlers
/// of a discriminated route are each `by` a refinement of one base, no two of which can both match,
/// and the last is `by` the base itself.
pub(crate) fn check_envelope_routes(table: &UnitTable, errors: &mut Vec<CompileError>) {
    for ((_, method, path), handlers) in discriminated_routes(table) {
        check_discriminated_route(method, &path, &handlers, table, errors);
    }
    for h in table.services.values().flat_map(|s| &s.handlers) {
        let HandlerKind::Http { method, .. } = &h.kind else {
            continue;
        };
        if *method == HttpMethod::Get
            && !h.params.iter().any(|p| p.name.name == "body")
            && envelope_seam_for(h, &table.actors).is_some()
        {
            errors.push(
                CompileError::new(
                    "bynk.actor.signature_requires_body",
                    h.by_clause.as_ref().map_or(h.span, |by| by.span),
                    "a `Signature` actor signs a request's body, and a `GET` request has none",
                )
                .with_note("use a `POST` route, or an actor that does not sign the body"),
            );
        }
    }
}

fn check_discriminated_route(
    method: &str,
    path: &str,
    handlers: &[&Handler],
    table: &UnitTable,
    errors: &mut Vec<CompileError>,
) {
    let actors = &table.actors;
    let route = format!("{method} {path}");
    let mut base: Option<(&str, Span)> = None;
    let mut arms: Vec<(&ActorDecl, &Handler)> = Vec::new();
    let mut catch_all: Option<&Handler> = None;
    let mut late: Option<&Handler> = None;
    for h in handlers {
        // A sum, a missing `by` and an actor with no envelope have their own errors or belong to
        // another base; either way the route is declared twice.
        let actor = h
            .by_clause
            .as_ref()
            .filter(|by| !by.is_sum())
            .and_then(|by| actors.get(&by.primary().name));
        let own_base = actor.and_then(|a| enveloped(&a.name.name, actors));
        let same = match (own_base, base) {
            (Some(b), Some((name, _))) => b.name.name == name,
            (Some(b), None) => {
                base = Some((&b.name.name, h.span));
                true
            }
            (None, _) => false,
        };
        let repeated = actor.is_some_and(|a| a.refinement.is_none()) && catch_all.is_some();
        let (Some(actor), true, false) = (actor, same, repeated) else {
            let first = catch_all.map_or_else(
                || base.map_or(handlers[0].span, |(_, at)| at),
                |c: &Handler| c.span,
            );
            errors.push(
                CompileError::new(
                    "bynk.http.duplicate_route",
                    h.span,
                    format!("duplicate HTTP route: another handler already declares `{route}`"),
                )
                .with_label(first, "previously declared here")
                .with_note(
                    "handlers share a route only when each is `by` a refinement of the same actor, with one `by` that actor itself, last",
                ),
            );
            continue;
        };
        if actor.refinement.is_none() {
            catch_all = Some(h);
        } else {
            if catch_all.is_some() {
                late.get_or_insert(h);
            }
            arms.push((actor, h));
        }
    }
    for (i, (a, h)) in arms.iter().enumerate() {
        for (b, other) in &arms[..i] {
            let (Some(p), Some(q)) = (&a.refinement, &b.refinement) else {
                continue;
            };
            if provably_disjoint(&p.predicate, &q.predicate) {
                continue;
            }
            errors.push(
                CompileError::new(
                    "bynk.http.discriminator_overlap_unproven",
                    h.span,
                    format!(
                        "`{}` and `{}` both handle `{route}`, and nothing shows that no request matches both",
                        b.name.name, a.name.name
                    ),
                )
                .with_label(other.span, format!("the handler `by {}`", b.name.name))
                .with_note(
                    "compare one envelope field with different strings in each, as `where event == \"push\"` and `where event == \"ping\"` do; an `||` of such equalities, or one beside other tests under `&&`, counts too",
                ),
            );
        }
    }
    let base_name = base.map_or("", |(name, _)| name);
    let missing = |at: Span, message: String| {
        CompileError::new("bynk.http.discriminated_route_no_catch_all", at, message).with_note(
            format!(
                "end the route with a handler `by {base_name}` that answers every event no other handler takes, with `204` for one it ignores: a sender that is refused retries, and may stop sending"
            ),
        )
    };
    match (catch_all, late) {
        (None, _) => errors.push(missing(
            arms.last().map_or(handlers[0].span, |(_, h)| h.span),
            format!("no handler of `{route}` takes the requests its discriminators do not match"),
        )),
        (Some(c), Some(l)) => errors.push(
            missing(
                l.span,
                format!(
                    "this handler of `{route}` is never reached: an earlier one takes every request"
                ),
            )
            .with_label(c.span, format!("`by {base_name}` matches every request")),
        ),
        _ => {}
    }
    for (actor, h) in &arms {
        if let Some(limit) = h.annotations.iter().find(|a| a.name.name == "rateLimit") {
            errors.push(
                CompileError::new(
                    "bynk.http.discriminated_arm_rate_limit",
                    limit.span,
                    format!(
                        "`@rateLimit` is asked before the request is read, so before `{}` is known to match",
                        actor.name.name
                    ),
                )
                .with_note(format!(
                    "write it on the route's last handler, `by {base_name}`: it counts every request to the route"
                )),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn predicate(text: &str) -> Expr {
        let source = format!("context t\n\nactor A = B where {text}\n");
        let tokens = bynk_syntax::lexer::tokenize(&source).expect("lex");
        let bynk_syntax::ast::SourceUnit::Context(c) =
            bynk_syntax::parser::parse_unit(&tokens, &source).expect("parse")
        else {
            panic!("a context")
        };
        c.items
            .iter()
            .find_map(|i| i.as_actor()?.refinement.clone())
            .expect("a refinement")
            .predicate
    }

    fn disjoint(a: &str, b: &str) -> bool {
        provably_disjoint(&predicate(a), &predicate(b))
    }

    #[test]
    fn equalities_on_one_field_with_different_literals_are_disjoint() {
        assert!(disjoint(r#"event == "a""#, r#"event == "b""#));
        assert!(disjoint(r#""a" == event"#, r#"event == "b""#));
        assert!(disjoint(
            r#"event == "a" || event == "b""#,
            r#"(event == "c")"#
        ));
        assert!(disjoint(
            r#"event == "a" && x == "1""#,
            r#"y == "2" && event == "b""#
        ));
        assert!(disjoint(r#"event == None"#, r#"event == Some("push")"#));
        assert!(disjoint(r#"event == Some("a")"#, r#"event == Some("b")"#));
    }

    #[test]
    fn every_other_form_is_unproven() {
        for (a, b) in [
            (r#"event == "a""#, r#"event == "a""#),
            (r#"event == "a" || event == "b""#, r#"event == "b""#),
            (r#"event == "a""#, r#"event != "a""#),
            (r#"event == "a""#, r#"other == "b""#),
            (r#"event == "a" || other == "x""#, r#"event == "b""#),
            (r#"event == "a""#, r#"!(event == "a")"#),
            (r#"event.startsWith("a")"#, r#"event.startsWith("b")"#),
        ] {
            assert!(!disjoint(a, b), "{a} / {b}");
        }
    }
}
