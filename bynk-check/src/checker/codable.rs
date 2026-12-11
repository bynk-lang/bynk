//! Which types are `Codable`, and the checks that need it. Constrained generics
//! slice 3 (#2715; the model is the track's Q4/Q7 in
//! `design/archive/retired-tracks.md`).
//!
//! `Codable` is automatic, never derived, and its meaning is one predicate: the
//! domain `Json.decode` accepts , which `Json.encode`,
//! `Json.decode` and a `Codable` bound all share so they cannot drift. A type is
//! `Codable` when it is:
//!
//! - a base type (including `Float` and `Bytes`), or a refined or opaque type;
//! - `Option`, `List`, `Set`, `Map` or `Result` of `Codable` types;
//! - a record, sum or enum, or a generic instantiation whose arguments are
//!   `Codable`;
//! - a type parameter declared `T: Codable` (checked separately: see
//!   `super::equality::require_codable_vars`).
//!
//! Not `Codable`: top-level `()` (it encodes but does not decode), functions,
//! `Effect`, `Query`, `Stream` and anything that carries one, `Connection`, the
//! HTTP and queue result types, `Asset`, request headers, token claims,
//! statements, actors, a recursive generic record, and an unbounded type
//! parameter. The declaration-position rule (`context_checks::reject_fn_types`)
//! stays separate: its answer depends on the position.
//!
//! A `Codable` type parameter gets a hidden codec witness (`__codec_T`), ordered
//! with the comparator witnesses by [`witness_list`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bynk_syntax::ast::{FnDecl, FnName, TypeDecl};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::Span;

use super::equality::{has_codable, has_ord, require_codable_vars};
use super::ordering::{OrdSite, check_ord};
use super::{Ctx, Ty, TyId, Types};

/// The domain a `Json` codec covers. A type variable counts when it is in `vars`
/// (the type parameters in scope); whether it declared `Codable` is
/// `require_codable_vars`'s question.
pub(crate) fn json_codable(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
    vars: &HashSet<String>,
) -> bool {
    codable_in(t, types, tys, vars, false)
}

/// #5363: whether `t` can be **decoded** from JSON: [`json_codable`], except that a `Secret`, or a
/// record that holds one, is allowed. A token exchange's reply keeps its token a `Secret`, so it is
/// never a `String` in the program; encoding one stays refused.
pub(crate) fn json_decodable(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
    vars: &HashSet<String>,
) -> bool {
    codable_in(t, types, tys, vars, true)
}

fn codable_in(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
    vars: &HashSet<String>,
    decoding: bool,
) -> bool {
    let json_codable =
        |t: TyId, types: &HashMap<String, Arc<TypeDecl>>, tys: &Types, vars: &HashSet<String>| {
            codable_in(t, types, tys, vars, decoding)
        };
    match &*tys.get(t) {
        // R4.3: an already-diagnosed type doesn't also earn a
        // `bynk.types.json_uncodable` diagnostic — the resolution failure was
        // reported once, at its own site.
        Ty::Error | Ty::Never => true,
        // #3519: an `HtmlRewriter` is steps and closures the runtime holds, never a wire value:
        // decoding one would make a string that never went through `.on`'s checks.
        Ty::Named { name, .. } if crate::templates::is_rewriter_type(name, types) => false,
        // #2784: a `bynk.crypto` key is non-extractable and never sent, so it has no codec.
        Ty::Named { name, .. } if crate::context_checks::is_crypto_key_type(name, types) => false,
        // Queue-batch-handler track (#3882): a `Handle` names one message of one batch and is not a
        // wire value, nor is a type that holds one (`Queued`).
        Ty::Named { name, .. } if crate::queue_batch::type_name_carries_handle(name, types) => {
            false
        }
        // #4111: a `Secret` is never encoded, stored, sent or returned across a boundary. #5363: it
        // is decoded from the wire (a `Secret`, or a record whose carried secrets are all `Secret`s).
        Ty::Named { name, .. }
            if crate::context_checks::type_carries_secret(name, types)
                && !(decoding
                    && crate::context_checks::carries_only_plain_secrets(name, types)) =>
        {
            false
        }
        // #3927: nor `Html`, or a type that holds one: markup from outside would skip the
        // compiler's escaping.
        Ty::Named { name, .. } if crate::templates::type_carries_html(name, types) => false,
        // #3752: nor one holding a pass-through route's `InboundRequest` or `Forwarded`.
        Ty::Named { name, .. } if crate::http_pass_through::held_in(name, types).is_some() => false,
        // K-streams (#2623): a record or sum carrying a `Stream` has no codec.
        Ty::Named { name, .. } if bynk_syntax::ast::type_carries_stream(name, types) => false,
        // v0.174 (#592): a generic record instantiation is boundary-serialisable
        // through its monomorphised codec exactly when its type arguments are.
        Ty::Named { args, .. } if !args.is_empty() => {
            args.iter().all(|a| json_codable(*a, types, tys, vars))
        }
        Ty::Base(_) | Ty::Named { .. } | Ty::Unit => true,
        Ty::Result(a, b) => {
            json_codable(*a, types, tys, vars) && json_codable(*b, types, tys, vars)
        }
        Ty::Option(a) | Ty::List(a) | Ty::Set(a) => json_codable(*a, types, tys, vars),
        Ty::Map(k, v) => json_codable(*k, types, tys, vars) && json_codable(*v, types, tys, vars),
        Ty::Var(name) => vars.contains(name),
        Ty::Fn { .. }
        | Ty::Effect(_)
        | Ty::Query(_)
        | Ty::Stream(_)
        | Ty::TestConnection(_)
        | Ty::Connection(_)
        | Ty::HttpResult(_, _)
        | Ty::HttpOutcome(_)
        | Ty::QueueResult
        | Ty::BoundaryRejection
        | Ty::Asset
        | Ty::RequestHeaders
        | Ty::RequestQuery
        | Ty::RequestCookies
        | Ty::TokenClaims
        | Ty::ValidationError
        | Ty::DecodeError
        | Ty::Actor(_)
        | Ty::ActorSum(_) => false,
    }
}

/// #2991: the first `Option` payload that can encode as `null` in `t`, as plain
/// JSON would write it (`context_checks::null_payload_option`, the rule of a
/// plain HTTP route), for a checked type. `t` must already be `Codable`: types
/// with no codec are not walked.
pub(crate) fn null_payload_option_ty(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<String> {
    let tref = codable_type_ref(t, tys)?;
    crate::context_checks::null_payload_option(&tref, types, &mut HashSet::new())
}

/// A `Codable` checker type as the `TypeRef` the codec machinery reads: the shared
/// `Ty` to `TypeRef` conversion ([`crate::ty_ref::ty_to_type_ref`]).
fn codable_type_ref(t: TyId, tys: &Types) -> Option<bynk_syntax::ast::TypeRef> {
    crate::ty_ref::ty_to_type_ref(t, tys)
}

/// The `bynk.crypto` key type (`SigningKey`/`VerifyKey`) `t` is or contains, if any.
pub(crate) fn crypto_key_in(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<String> {
    match &*tys.get(t) {
        Ty::Named { name, .. } if crate::context_checks::is_crypto_key_type(name, types) => {
            Some(name.clone())
        }
        Ty::Named { args, .. } => args.iter().find_map(|a| crypto_key_in(*a, types, tys)),
        Ty::Result(a, b) | Ty::Map(a, b) => {
            crypto_key_in(*a, types, tys).or_else(|| crypto_key_in(*b, types, tys))
        }
        Ty::Option(a) | Ty::List(a) | Ty::Set(a) => crypto_key_in(*a, types, tys),
        _ => None,
    }
}

/// The note a `Codable`/`Json` rejection of `t` adds when a crypto key is the cause.
pub(crate) fn key_note(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<String> {
    crypto_key_in(t, types, tys).map(|k| {
        format!(
            "a `{k}` is held non-extractable by the platform and never sent or persisted \
             (`bynk.types.key_at_boundary`); keep the key bytes in `Secrets` and import the \
             key again where it is used"
        )
    })
}

/// The variable-dependent half of a `Codable` requirement on `ty`: every type
/// parameter in it is declared `Codable`. Reports and returns `false` otherwise.
/// A user generic type over a type parameter is allowed: its codec is built
/// from the declaration and the witnesses of its arguments (#2792).
pub(crate) fn require_codable_rigid(ctx: &mut Ctx, ty: TyId, span: Span, clause: &str) -> bool {
    require_codable_vars(ctx, ty, span, clause)
}

/// #5363: the type table a codec check reads: the unit's own, plus (when it consumes contexts) the
/// types a consumed context exports. A record another context declares, holding a `Secret`, is not in
/// the unit's own table, so reading that alone would let a `Json.encode` of it through to the runtime.
pub(crate) fn codec_types<'a>(
    ctx: &'a Ctx<'_>,
) -> std::borrow::Cow<'a, HashMap<String, Arc<TypeDecl>>> {
    match crate::checker::consumer_projection(ctx) {
        Some((types, _)) => std::borrow::Cow::Owned(types),
        None => std::borrow::Cow::Borrowed(&ctx.input.types),
    }
}

/// #5363: the note on a refusal to encode (or require `Codable` of) a type that holds a `Secret`:
/// the wire fills a `Secret` field, and nothing writes one back. Found through containers and
/// generic arguments, so a `List[InstallationToken]` is explained as well as the record itself.
pub(crate) fn secret_note(
    t: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<String> {
    fn holder(t: TyId, types: &HashMap<String, Arc<TypeDecl>>, tys: &Types) -> Option<String> {
        match &*tys.get(t) {
            Ty::Named { name, args, .. } => {
                if crate::context_checks::type_carries_secret(name, types)
                    && crate::context_checks::carries_only_plain_secrets(name, types)
                {
                    return Some(name.clone());
                }
                args.iter().find_map(|a| holder(*a, types, tys))
            }
            Ty::Option(a) | Ty::List(a) | Ty::Set(a) => holder(*a, types, tys),
            Ty::Result(a, b) | Ty::Map(a, b) => {
                holder(*a, types, tys).or_else(|| holder(*b, types, tys))
            }
            _ => None,
        }
    }
    holder(t, types, tys).map(|name| {
        format!(
            "`{name}` holds a `Secret`, which `Json.decode` fills from a JSON string but nothing encodes: a secret is never written to the wire, a log or storage"
        )
    })
}

/// What a use of `Codable` is for, which decides the diagnostic's wording.
pub(crate) enum CodableSite<'a> {
    /// A call to a `Codable`-bounded callee: `callee` requires `param: Codable`.
    Call { callee: &'a str, param: &'a str },
    /// A call to a capability operation whose `param` is `Codable`.
    Op { op: &'a str, param: &'a str },
}

/// Check that `ty` can be a `Codable` instantiation at `span`: it is in the
/// codec domain, top-level `()` excepted, it names no recursive generic or
/// statement, and every type parameter in it is declared `Codable`.
pub(crate) fn check_codable(ctx: &mut Ctx, ty: TyId, span: Span, site: &CodableSite) -> bool {
    let tys = ctx.tys;
    let (what, param) = match site {
        CodableSite::Call { callee, param } => (format!("`{callee}`"), *param),
        CodableSite::Op { op, param } => (format!("capability operation `{op}`"), *param),
    };
    let clause = format!("{what} requires `{param}: Codable`");
    if let Some(rec) = super::kernels::first_recursive_generic(ty, &ctx.input.types, tys) {
        ctx.errors
            .push(super::kernels::recursive_generic_error(&rec, span));
        return false;
    }
    if let Some(statement) = super::d1::carried_statement(ty, &ctx.input.types, tys) {
        ctx.errors.push(super::d1::statement_at_boundary(
            span,
            "a `Codable` type",
            &statement,
        ));
        return false;
    }
    if crate::queue_batch::ty_carries_handle(ty, &ctx.input.types, tys) {
        ctx.errors
            .push(crate::queue_batch::handle_escapes(span, "a `Codable` type"));
        return false;
    }
    let types = codec_types(ctx);
    if !json_codable(ty, &types, tys, &ctx.type_vars) || ty == tys.intern(Ty::Unit) {
        let shown = tys.display(ty);
        let key_note = key_note(ty, &types, tys).or_else(|| secret_note(ty, &types, tys));
        let mut err = CompileError::new(
            "bynk.types.not_codable",
            span,
            format!("{clause}, but this call makes `{param}` `{shown}`, which is not `Codable`"),
        )
        .with_note(
            "`Codable` types are the ones `Json.decode` accepts: base types, named types, \
                 and the built-in containers over them — not `()`, functions, effects, streams \
                 (or a type that carries one), `bynk.crypto` keys, or error builtins",
        );
        if let Some(n) = key_note {
            err = err.with_note(n);
        }
        ctx.errors.push(err);
        return false;
    }
    require_codable_rigid(ctx, ty, span, &clause)
}

/// Which hidden witness a type parameter takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WitnessKind {
    /// A comparator, for `T: Ord` (`__cmp_T`).
    Cmp,
    /// A codec, for `T: Codable` (`__codec_T`).
    Codec,
}

/// One hidden trailing parameter of a bounded generic function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WitnessParam {
    /// The type parameter's name.
    pub param: String,
    pub kind: WitnessKind,
}

/// The hidden witness parameters of `f`, in order: the receiver type's
/// parameters first, then the function's own, each in declaration order; within
/// one parameter the comparator comes before the codec (the order of
/// `CONSTRAINTS`). A bound is declared inline (`T: Ord`), in a `where` entry, or,
/// for a receiver parameter, on the type. The emitter adds one trailing parameter
/// per entry and every call site passes one argument per entry, so this order is
/// the contract between them across units; it is not part of the published ABI.
pub fn witness_list(f: &FnDecl, types: &HashMap<String, Arc<TypeDecl>>) -> Vec<WitnessParam> {
    let where_has = |name: &str, has: fn(&[bynk_syntax::ast::Ident]) -> bool| {
        f.where_bounds
            .iter()
            .any(|wb| wb.param.name == name && has(&wb.bounds))
    };
    let mut out = Vec::new();
    let mut push = |name: &str, bounds: &[bynk_syntax::ast::Ident]| {
        if has_ord(bounds) || where_has(name, has_ord) {
            out.push(WitnessParam {
                param: name.to_string(),
                kind: WitnessKind::Cmp,
            });
        }
        if has_codable(bounds) || where_has(name, has_codable) {
            out.push(WitnessParam {
                param: name.to_string(),
                kind: WitnessKind::Codec,
            });
        }
    };
    if let FnName::Method { type_name, .. } = &f.name
        && let Some(decl) = types.get(&type_name.name)
    {
        for tp in &decl.type_params {
            push(&tp.name.name, &tp.bounds);
        }
    }
    for tp in &f.type_params {
        push(&tp.name.name, &tp.bounds);
    }
    out
}

/// At a call, check each witness-bearing type parameter of the callee (`params`,
/// in witness order) against its instantiation (`subst`) and collect the
/// instantiations: the call's witnesses. `None` after reporting the first
/// violation.
pub(crate) fn check_declared_witness_args(
    callee: &str,
    call_span: Span,
    params: &[WitnessParam],
    subst: &HashMap<String, TyId>,
    ctx: &mut Ctx,
) -> Option<Vec<TyId>> {
    let mut out = Vec::new();
    for w in params {
        let &arg_ty = subst.get(&w.param)?;
        let param = w.param.as_str();
        let ok = match w.kind {
            WitnessKind::Cmp => check_ord(ctx, arg_ty, call_span, &OrdSite::Call { callee, param }),
            WitnessKind::Codec => {
                check_codable(ctx, arg_ty, call_span, &CodableSite::Call { callee, param })
            }
        };
        if !ok {
            return None;
        }
        out.push(arg_ty);
    }
    Some(out)
}

// -- capability operations --

/// Whether `t` mentions any of `names`, as a bare name or a generic argument.
pub fn mentions_any(t: &bynk_syntax::ast::TypeRef, names: &[String]) -> bool {
    if names.is_empty() {
        return false;
    }
    let mut found = Vec::new();
    crate::project_model::type_ref_names(t, &HashSet::new(), &mut found);
    found.iter().any(|n| names.contains(n))
}

/// The type parameters of a capability operation declared `Codable`.
pub fn codable_op_params(op: &bynk_syntax::ast::CapabilityOp) -> Vec<String> {
    op.type_params
        .iter()
        .filter(|tp| has_codable(&tp.bounds))
        .map(|tp| tp.name.name.clone())
        .collect()
}

/// #4116: the operation's type parameters declared `Key`; a call's instantiation of each must
/// be a key type.
pub fn key_op_params(op: &bynk_syntax::ast::CapabilityOp) -> Vec<String> {
    op.type_params
        .iter()
        .filter(|tp| super::equality::has_key(&tp.bounds))
        .map(|tp| tp.name.name.clone())
        .collect()
}

/// The internal annotation a first-party operation uses to declare what a reply
/// that does not decode means (#3458): `@onUndecodable(miss)` or
/// `@onUndecodable(fault)`. Not user-visible surface: the resolver refuses it
/// outside the standard library.
pub const REPLY_POLICY_ANNOTATION: &str = "onUndecodable";

/// What a capability operation's reply that does not decode as its payload type
/// means, declared per operation (#3458). The default is a fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyPolicy {
    /// The call faults, naming the capability, operation, type and path.
    Fault,
    /// The call returns `None`, and a warning goes to the runtime console.
    Miss,
}

/// The policy word an `@onUndecodable(...)` annotation carries, when it is a
/// single bare `miss` or `fault`.
pub fn reply_policy_word(ann: &bynk_syntax::ast::Annotation) -> Option<ReplyPolicy> {
    let [arg] = ann.args.as_slice() else {
        return None;
    };
    if arg.label.is_some() {
        return None;
    }
    match &arg.value.kind {
        bynk_syntax::ast::ExprKind::Ident(id) => match id.name.as_str() {
            "miss" => Some(ReplyPolicy::Miss),
            "fault" => Some(ReplyPolicy::Fault),
            _ => None,
        },
        _ => None,
    }
}

/// The failure policy an operation declares for an undecodable reply: its
/// `@onUndecodable(..)` annotation, or a fault when it has none.
pub fn op_reply_policy(op: &bynk_syntax::ast::CapabilityOp) -> ReplyPolicy {
    op.annotations
        .iter()
        .find(|a| a.name.name == REPLY_POLICY_ANNOTATION)
        .and_then(reply_policy_word)
        .unwrap_or(ReplyPolicy::Fault)
}

/// The failure policy of a typed read, `None` for any other operation (#3458): one
/// whose `Effect[P]` payload mentions a `Codable` type parameter of its own.
/// Hover renders it, so the clause is read off the same rule the call site uses.
pub fn typed_read_policy(op: &bynk_syntax::ast::CapabilityOp) -> Option<ReplyPolicy> {
    let codable = codable_op_params(op);
    match &op.return_type {
        bynk_syntax::ast::TypeRef::Effect(payload, _) if mentions_any(payload, &codable) => {
            Some(op_reply_policy(op))
        }
        _ => None,
    }
}

/// How a call to a capability operation with `Codable` parameters is lowered:
/// the provider receives plain JSON, never a witness (DECISION D).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapEncoding {
    /// Per argument: the instantiated parameter type to encode whole with its
    /// codec, or `None` for an argument that passes through unchanged. An
    /// argument is encoded when its declared type mentions a `Codable` type
    /// parameter.
    pub encode: Vec<Option<TyId>>,
    /// Per type parameter: whether the emitted interface still mentions it. A
    /// parameter that only occurs in encoded arguments is dropped from the
    /// interface (those arguments are `unknown`), and so from a call's type
    /// arguments.
    pub keep_type_args: Vec<bool>,
    /// Typed reads (#3458): set when the operation's `Effect[P]` payload `P`
    /// mentions a `Codable` type parameter. The provider replies with plain
    /// JSON and the call site decodes it as the instantiated `P`.
    pub reply: Option<ReplyDecode>,
}

/// How a call site decodes the reply of a typed read (#3458).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyDecode {
    /// The instantiated payload `P` of the operation's `Effect[P]`, decoded whole.
    pub payload: TyId,
    /// What a reply that does not decode means, as the operation declares it.
    pub policy: ReplyPolicy,
}

/// The encoding of a call to an operation, given its pattern parameter types
/// (`params`), return type and the call's `subst`. `None` when the operation has
/// no `Codable` parameter, so every other call lowers as it always did.
pub(crate) fn op_encoding(
    type_params: &[String],
    codable: &[String],
    params: &[TyId],
    ret: TyId,
    policy: ReplyPolicy,
    subst: &HashMap<String, TyId>,
    tys: &Types,
) -> Option<Arc<CapEncoding>> {
    if codable.is_empty() {
        return None;
    }
    let mentions_codable = |t: TyId| {
        let mut vars = HashSet::new();
        super::equality::collect_vars(t, tys, &mut vars);
        vars.iter().any(|v| codable.contains(v))
    };
    let encode: Vec<Option<TyId>> = params
        .iter()
        .map(|p| mentions_codable(*p).then(|| super::substitute(*p, subst, tys)))
        .collect();
    let mut kept = HashSet::new();
    for (p, e) in params.iter().zip(&encode) {
        if e.is_none() {
            super::equality::collect_vars(*p, tys, &mut kept);
        }
    }
    // A payload that mentions a `Codable` parameter is decoded whole from plain
    // JSON, so the interface returns `unknown` there and the parameter does not
    // survive in it.
    let reply = match &*tys.get(ret) {
        Ty::Effect(payload) if mentions_codable(*payload) => Some(ReplyDecode {
            payload: super::substitute(*payload, subst, tys),
            policy,
        }),
        _ => None,
    };
    if reply.is_none() {
        super::equality::collect_vars(ret, tys, &mut kept);
    }
    Some(Arc::new(CapEncoding {
        encode,
        keep_type_args: type_params.iter().map(|tp| kept.contains(tp)).collect(),
        reply,
    }))
}

/// At a call to a capability operation, check each `Codable` type parameter
/// against its instantiation. Reports and returns `false` on the first failure.
pub(crate) fn check_op_codable_args(
    op: &str,
    span: Span,
    codable: &[String],
    subst: &HashMap<String, TyId>,
    ctx: &mut Ctx,
) -> bool {
    for param in codable {
        let Some(&ty) = subst.get(param) else {
            continue;
        };
        if !check_codable(ctx, ty, span, &CodableSite::Op { op, param }) {
            return false;
        }
    }
    true
}

/// #3458: the payload of a typed read is decoded whole, so the instantiated `P`
/// of `Effect[P]` must be `Codable` too (`Result[T, FetchError]` is not).
pub(crate) fn check_reply_codable(
    op: &str,
    span: Span,
    codable: &[String],
    wire: &CapEncoding,
    ctx: &mut Ctx,
) -> bool {
    let (Some(reply), Some(param)) = (&wire.reply, codable.first()) else {
        return true;
    };
    check_codable(ctx, reply.payload, span, &CodableSite::Op { op, param })
}
