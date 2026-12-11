//! #3519 (HTMLRewriter, slice 1a): the compile-time rules of `bynk.html.rewriter`.
//!
//! A rewriter is plain data: `HtmlRewriter.empty().on(selector, edits).onEnd(edits)`, whose edits are
//! `Edit` values. The rules here are what make that safe and checkable before any markup runs
//! through it, so each is a check on a call or a construction, not a filter at run time.
//!
//! - **Attribute names are literals, and the unsafe ones are refused** (`Edit.SetAttr`,
//!   `SetUrlAttr`, `RemoveAttr`): `on…`, `srcdoc`, `style` and every URL-bearing name cannot be
//!   set from a string, so neither a script handler nor `javascript:` arrives as text. A URL goes
//!   in through `SetUrlAttr`, which takes an `Href`. Every comparison ignores case.
//! - **A selector is a literal or a constant** and is in the grammar the engine takes
//!   ([`crate::html_selector`]).
//! - **`.onEnd` appends**: the engine's document-end handler can only append, so any other edit there
//!   is refused (`bynk.html.end_edit_unsupported`).
//! - **Slice 1a's edits are constants**: written out where `.on` is called, built from literals,
//!   constants and fragments with no holes. An edit that depends on anything else needs a
//!   callback, which the next slice adds (`bynk.html.edit_not_constant`).
//! - **A `Rule` and an `HtmlRewriter` are built only by `bynk.html.rewriter`**, so the rules above cannot be
//!   bypassed by writing the data out by hand.

use super::*;
use crate::templates::{self, EDIT_ITEM, REWRITER_ITEM, RULE_ITEM};

/// A selector is not in the grammar the engine takes.
pub const SELECTOR_INVALID: &str = "bynk.html.selector_invalid";
/// An edit list `.on` or `.onEnd` takes is not a constant.
pub const EDIT_NOT_CONSTANT: &str = "bynk.html.edit_not_constant";
/// An attribute name an edit may not set, or one that is not a literal.
pub const UNSAFE_ATTRIBUTE: &str = "bynk.html.rewrite_unsafe_attribute";
/// A `Rule` or an `HtmlRewriter` written out outside `bynk.html.rewriter`.
pub const REWRITER_CONSTRUCTION: &str = "bynk.html.rewriter_construction";
/// An edit `.onEnd` takes that has no meaning at the end of a document.
pub const END_EDIT_UNSUPPORTED: &str = "bynk.html.end_edit_unsupported";

/// The attribute names that carry a URL, which `SetAttr` refuses and `SetUrlAttr` takes. The
/// typed-HTML track's list of URL attributes (its §11, C5 and C6).
const URL_ATTRIBUTES: &[&str] = &[
    "action",
    "background",
    "cite",
    "codebase",
    "data",
    "formaction",
    "href",
    "icon",
    "itemid",
    "longdesc",
    "manifest",
    "ping",
    "poster",
    "profile",
    "src",
    "usemap",
    "xlink:href",
];

/// Attribute names whose value is a list of URL candidates, which a `Href` cannot express.
const URL_LIST_ATTRIBUTES: &[&str] = &["imagesrcset", "srcset"];

/// Why `name` may not be set from a string, or `None` when it may.
fn set_attr_refusal(name: &str) -> Option<String> {
    let n = name.to_ascii_lowercase();
    if n.starts_with("on") {
        return Some(format!(
            "`{name}` is an event-handler attribute: markup from a rewriter never runs script"
        ));
    }
    if n == "srcdoc" {
        return Some("`srcdoc` makes a page of its own from a string".to_string());
    }
    if n == "style" {
        return Some(
            "a `style` attribute is not set from a string: it is a place a style injection lands (typed HTML refuses it too)"
                .to_string(),
        );
    }
    if URL_LIST_ATTRIBUTES.contains(&n.as_str()) {
        return Some(format!(
            "`{name}` is a list of URL candidates, which an `Href` cannot express"
        ));
    }
    if URL_ATTRIBUTES.contains(&n.as_str()) {
        return Some(format!(
            "`{name}` carries a URL: set it with `Edit.SetUrlAttr`, which takes an `Href`, so `javascript:` cannot arrive as a string"
        ));
    }
    None
}

/// Whether `name` is a well-formed attribute name: no space, `=`, quote, `/` or `>`.
fn attribute_name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == ':')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '-'))
}

/// The text of a string literal, or of a constant whose initialiser is one.
fn string_constant<'a>(e: &'a Expr, ctx: &'a Ctx) -> Option<&'a str> {
    match &e.kind {
        ExprKind::StrLit(s) => Some(s.as_str()),
        ExprKind::Paren(inner) => string_constant(inner, ctx),
        ExprKind::Ident(id) if ctx.lookup(&id.name).is_none() => {
            match ctx.input.consts.get(&id.name).map(|c| &c.init.kind) {
                Some(ExprKind::StrLit(s)) => Some(s.as_str()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn unsafe_attribute(span: Span, message: String, note: &str) -> CompileError {
    CompileError::new(UNSAFE_ATTRIBUTE, span, message).with_note(note.to_string())
}

/// `Edit.SetAttr`, `SetUrlAttr` and `RemoveAttr`: the name is a literal, and a name that may not be
/// set from a string is refused. Called for every construction of one of `bynk.html.rewriter`'s
/// `Edit`s outside that unit itself.
pub(super) fn check_edit_variant(owner: &TypeDecl, variant: &str, args: &[Expr], ctx: &mut Ctx) {
    if templates::rewriter_item(owner) != Some(EDIT_ITEM)
        || ctx.input.is_local_type(&owner.name.name)
        || !matches!(variant, "SetAttr" | "SetUrlAttr" | "RemoveAttr")
    {
        return;
    }
    let Some(name_arg) = args.first() else {
        return;
    };
    let Some(name) = string_constant(name_arg, ctx).map(str::to_owned) else {
        ctx.errors.push(unsafe_attribute(
            name_arg.span,
            format!("`Edit.{variant}`'s attribute name must be a string literal or a constant"),
            "the name is checked at compile time, so it is written at the call, not computed: `Edit.SetAttr(\"id\", \"main\")`",
        ));
        return;
    };
    if !attribute_name_ok(&name) {
        ctx.errors.push(unsafe_attribute(
            name_arg.span,
            format!("`{name}` is not an attribute name"),
            "an attribute name is letters, digits, `_`, `:`, `.` and `-`, and starts with a letter, `_` or `:`",
        ));
        return;
    }
    let lower = name.to_ascii_lowercase();
    match variant {
        "SetAttr" => {
            if let Some(why) = set_attr_refusal(&name) {
                ctx.errors.push(unsafe_attribute(
                    name_arg.span,
                    format!("`Edit.SetAttr` cannot set `{name}`"),
                    &why,
                ));
            }
        }
        "SetUrlAttr" if !URL_ATTRIBUTES.contains(&lower.as_str()) => {
            ctx.errors.push(unsafe_attribute(
                name_arg.span,
                format!("`Edit.SetUrlAttr` sets a URL attribute, and `{name}` is not one"),
                "the URL attributes are `href`, `src`, `action`, `formaction`, `poster`, `data`, `ping`, `cite`, `background`, `codebase`, `longdesc`, `usemap`, `manifest`, `profile`, `icon`, `itemid` and `xlink:href`; any other attribute is set with `Edit.SetAttr`",
            ));
        }
        _ => {}
    }
}

/// A `Rule` variant or an `HtmlRewriter` record written out outside `bynk.html.rewriter`: refused, since
/// the checks on `.on` and `.onEnd` would be bypassed. `true` when it was refused.
pub(super) fn refuse_closed_construction(owner: &TypeDecl, span: Span, ctx: &mut Ctx) -> bool {
    let item = templates::rewriter_item(owner);
    if !matches!(item, Some(RULE_ITEM | REWRITER_ITEM)) || ctx.input.is_local_type(&owner.name.name)
    {
        return false;
    }
    ctx.errors.push(
        CompileError::new(
            REWRITER_CONSTRUCTION,
            span,
            format!(
                "`{}` is built by `HtmlRewriter.empty()`, `.on` and `.onEnd`, not written out",
                owner.name.name
            ),
        )
        .with_note(
            "a rewriter's selectors and edits are checked where they are added, so the data is not built by hand: `HtmlRewriter.empty().on(\"head\", [Edit.Append(html\"…\")])`",
        ),
    );
    true
}

/// Whether `e` is an `HtmlRewriter` value, going by its type.
fn is_rewriter_type(e: &Expr, ctx: &Ctx) -> bool {
    ctx.expr_types.get(&e.id).is_some_and(|t| {
        matches!(&*ctx.tys.get(t.ty), Ty::Named { name, .. }
            if ctx.input.types.get(name).is_some_and(|d| templates::rewriter_item(d) == Some(REWRITER_ITEM)))
    })
}

/// `.on(selector, edits)` and `.onEnd(edits)` on an `HtmlRewriter`: the selector is a literal or
/// a constant in the engine's grammar, and the edits are a constant list. Checked after the call
/// itself, so a type error in an argument is reported first and these rules only judge arguments
/// that are well typed.
pub(super) fn check_rewriter_call(receiver: &Expr, method: &Ident, args: &[Expr], ctx: &mut Ctx) {
    if !matches!(method.name.as_str(), "on" | "onEnd") || !is_rewriter_type(receiver, ctx) {
        return;
    }
    let (selector, edits) = match (method.name.as_str(), args) {
        ("on", [selector, edits]) => (Some(selector), edits),
        ("onEnd", [edits]) => (None, edits),
        _ => return,
    };
    if let Some(selector) = selector {
        check_selector(selector, ctx);
    }
    if method.name == "onEnd" {
        check_end_edits(edits, ctx);
    }
    if !is_constant_edit_list(edits, ctx) {
        ctx.errors.push(
            CompileError::new(
                EDIT_NOT_CONSTANT,
                edits.span,
                format!("the edits of `.{}` must be constants", method.name),
            )
            .with_note(
                "write the list out where `.on` is called, from literals, constants and `html\"…\"` fragments with no holes: `[Edit.SetAttr(\"id\", \"main\"), Edit.Append(html\"<hr>\")]`; an edit that depends on the element or on anything computed needs a callback, which a later slice adds",
            ),
        );
    }
}

/// The engine's document-end handler can only append, so any other edit in `.onEnd` means nothing
/// at the end of a document: `Remove`, an attribute edit, or an insertion before or after.
fn check_end_edits(edits: &Expr, ctx: &mut Ctx) {
    let ExprKind::ListLit(items, ..) = &edits.kind else {
        return;
    };
    for item in items {
        let tag = match &item.kind {
            ExprKind::Ident(id) => Some(id.name.clone()),
            ExprKind::FieldAccess { field, .. } => Some(field.name.clone()),
            ExprKind::Call { .. } | ExprKind::MethodCall { .. } => {
                match ctx.callees.get(&item.id) {
                    Some(Callee::Ctor { sum, tag })
                        if templates::rewriter_item(sum) == Some(EDIT_ITEM) =>
                    {
                        Some(tag.clone())
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(tag) = tag
            && !matches!(tag.as_str(), "Append" | "AppendText")
            && is_edit_item(item, ctx)
        {
            ctx.errors.push(
                CompileError::new(
                    END_EDIT_UNSUPPORTED,
                    item.span,
                    format!("`{tag}` has no meaning at the end of a document"),
                )
                .with_note(
                    "the document's end can only be appended to: `.onEnd([Edit.Append(html\"…\")])`; to change an element, use `.on(selector, …)`",
                ),
            );
        }
    }
}

/// Whether `e` is typed `Edit`.
fn is_edit_item(e: &Expr, ctx: &Ctx) -> bool {
    ctx.expr_types
        .get(&e.id)
        .is_some_and(|t| is_edit_type(t.ty, ctx))
}

fn check_selector(selector: &Expr, ctx: &mut Ctx) {
    let Some(text) = string_constant(selector, ctx).map(str::to_owned) else {
        ctx.errors.push(
            CompileError::new(
                SELECTOR_INVALID,
                selector.span,
                "a selector must be a string literal or a constant",
            )
            .with_note("it is checked at compile time against the selector grammar, so it is not computed: `.on(\"a[href^=\\\"http://\\\"]\", …)`"),
        );
        return;
    };
    if let Err(e) = crate::html_selector::check(&text) {
        ctx.errors.push(
            CompileError::new(
                SELECTOR_INVALID,
                selector.span,
                format!("`{text}` is not a selector the rewriter takes: {} (at offset {})", e.reason, e.offset),
            )
            .with_note("the grammar is a comma-separated list of compound selectors joined by a space or `>`: a type or `*`, `.class`, `#id`, `[attribute]` tests, `:first-child`, `:first-of-type`, `:nth-child(…)`, `:nth-of-type(…)` and `:not(…)`"),
        );
    }
}

/// A list literal of constant edits, or a constant.
fn is_constant_edit_list(e: &Expr, ctx: &Ctx) -> bool {
    match &e.kind {
        ExprKind::Paren(inner) => is_constant_edit_list(inner, ctx),
        ExprKind::ListLit(items, ..) => items.iter().all(|i| is_constant_edit(i, ctx)),
        ExprKind::Ident(id) => {
            ctx.lookup(&id.name).is_none() && ctx.input.consts.contains_key(&id.name)
        }
        _ => false,
    }
}

/// An `Edit` constructor whose arguments are constants.
fn is_constant_edit(e: &Expr, ctx: &Ctx) -> bool {
    match &e.kind {
        ExprKind::Paren(inner) => is_constant_edit(inner, ctx),
        ExprKind::Call { args, .. } | ExprKind::MethodCall { args, .. } => {
            is_edit_constructor(e, ctx) && args.iter().all(|a| is_constant_arg(a, ctx))
        }
        // A payload-free variant: `Edit.Remove`, or a bare `Remove`. Not a local or a field that
        // merely has the type `Edit`: that may hold a computed edit.
        ExprKind::Ident(id) => {
            ctx.lookup(&id.name).is_none()
                && ctx
                    .expr_types
                    .get(&e.id)
                    .is_some_and(|t| is_edit_type(t.ty, ctx))
        }
        ExprKind::FieldAccess { receiver, .. } => {
            matches!(&receiver.kind, ExprKind::Ident(t) if ctx.lookup(&t.name).is_none())
                && ctx
                    .expr_types
                    .get(&e.id)
                    .is_some_and(|t| is_edit_type(t.ty, ctx))
        }
        _ => false,
    }
}

fn is_edit_type(ty: TyId, ctx: &Ctx) -> bool {
    matches!(&*ctx.tys.get(ty), Ty::Named { name, .. }
        if ctx.input.types.get(name).is_some_and(|d| templates::rewriter_item(d) == Some(EDIT_ITEM)))
}

/// Whether a call is the construction of an `Edit` variant, as the checker recorded it.
fn is_edit_constructor(e: &Expr, ctx: &Ctx) -> bool {
    matches!(ctx.callees.get(&e.id),
        Some(Callee::Ctor { sum, .. }) if templates::rewriter_item(sum) == Some(EDIT_ITEM))
}

/// A constant argument of an edit: a string literal, a constant, a fragment with no holes, or the
/// `Html` and `Href` forms that are constants when their own arguments are.
fn is_constant_arg(e: &Expr, ctx: &Ctx) -> bool {
    match &e.kind {
        ExprKind::StrLit(_) => true,
        ExprKind::Paren(inner) => is_constant_arg(inner, ctx),
        ExprKind::HtmlLit(parts) => parts.iter().all(|p| matches!(p, InterpPart::Chunk(_))),
        ExprKind::Ident(id) => {
            ctx.lookup(&id.name).is_none()
                && (ctx.input.consts.contains_key(&id.name)
                    || ctx.input.assets.contains_key(&id.name))
        }
        ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            let ExprKind::Ident(ty) = &receiver.kind else {
                return false;
            };
            match (ty.name.as_str(), method.name.as_str()) {
                ("Html", "empty") | ("Href", "root") => args.is_empty(),
                ("Html", "text") | ("Href", "asset") => {
                    args.iter().all(|a| is_constant_arg(a, ctx))
                }
                ("Html", "join") => match args.as_slice() {
                    [list] => match &list.kind {
                        ExprKind::ListLit(items, ..) => {
                            items.iter().all(|i| is_constant_arg(i, ctx))
                        }
                        _ => false,
                    },
                    _ => false,
                },
                _ => false,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_attr_refuses_what_could_run_script_or_load_a_url() {
        for refused in [
            "onclick",
            "ONCLICK",
            "onload",
            "srcdoc",
            "SrcDoc",
            "style",
            "STYLE",
            "href",
            "HREF",
            "src",
            "action",
            "formaction",
            "poster",
            "xlink:href",
            "srcset",
            "imagesrcset",
        ] {
            assert!(set_attr_refusal(refused).is_some(), "{refused}");
        }
        for allowed in [
            "id",
            "class",
            "rel",
            "alt",
            "title",
            "data-x",
            "aria-label",
            "nonce",
        ] {
            assert_eq!(set_attr_refusal(allowed), None, "{allowed}");
        }
    }

    #[test]
    fn a_url_attribute_points_the_author_at_set_url_attr() {
        let why = set_attr_refusal("href").unwrap();
        assert!(why.contains("SetUrlAttr") && why.contains("Href"), "{why}");
    }

    #[test]
    fn an_attribute_name_is_letters_digits_and_a_few_marks() {
        for ok in ["id", "data-x", "aria-label", "xlink:href", "_a", "a.b"] {
            assert!(attribute_name_ok(ok), "{ok}");
        }
        for bad in ["", "a b", "a=b", "a\"b", "a/b", "a>b", "1a", "-a"] {
            assert!(!attribute_name_ok(bad), "{bad:?}");
        }
    }
}
