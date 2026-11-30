//! `security { csp: computed }` (typed-HTML track, §12): each unit's inline scripts and styles, and the
//! check that the policy made from them is small enough to send.

use std::collections::{BTreeMap, HashMap};

use bynk_check::html_template::InlineCode;
use bynk_check::html_template::{analyse_template, inline_code};
use bynk_emit::emitter::computed_csp::{MAX_POLICY_BYTES, closure_inline_code, computed_policy};
use bynk_emit::emitter::framing_sources;
use bynk_project::discovery::ParsedFile;
use bynk_syntax::ast::{Block, CommonsItem, Expr, ExprKind};
use bynk_syntax::error::CompileError;

use super::diagnostics::ErrorSink;

/// Each unit's own inline code, from its templates and fragments.
pub(super) fn unit_inline_codes(
    groups: &BTreeMap<String, Vec<usize>>,
    parsed: &[ParsedFile],
    embed_text: &BTreeMap<String, String>,
) -> HashMap<String, InlineCode> {
    groups
        .iter()
        .map(|(unit, indices)| (unit.clone(), unit_inline_code(indices, parsed, embed_text)))
        .collect()
}

/// A service whose computed policy is larger than a header can safely be is an error: a platform that
/// refuses or drops an oversize header would send no policy at all.
pub(super) fn check_policy_size(
    parsed: &[ParsedFile],
    unit_uses: &HashMap<String, Vec<String>>,
    inline_code: &HashMap<String, InlineCode>,
    errors: &mut ErrorSink,
) {
    for pf in parsed {
        for item in pf.items() {
            let CommonsItem::Service(service) = item else {
                continue;
            };
            let Some(policy) = service.security.as_ref().filter(|p| p.csp_computed()) else {
                continue;
            };
            let Some(field) = policy.field("csp") else {
                continue;
            };
            let unit = pf.unit().name().joined();
            let code = closure_inline_code(&unit, unit_uses, inline_code);
            let len = computed_policy(&code, &framing_sources(Some(policy))).len();
            if len > MAX_POLICY_BYTES {
                errors.push_for(
                    Some(&pf.identity_path()),
                    CompileError::new(
                        "bynk.http.csp_too_large",
                        field.span,
                        [
                            "the computed Content-Security-Policy is ",
                            &len.to_string(),
                            " bytes, over the ",
                            &MAX_POLICY_BYTES.to_string(),
                            " a header can safely be",
                        ]
                        .concat(),
                    )
                    .with_note(
                        "it lists a hash for each distinct inline script and style of the service's pages; move code to a file served from the page's own origin, or share it between pages",
                    ),
                );
            }
        }
    }
}

/// The inline code of one unit: every template and fragment its files hold.
fn unit_inline_code(
    indices: &[usize],
    parsed: &[ParsedFile],
    embed_text: &BTreeMap<String, String>,
) -> InlineCode {
    let mut out = InlineCode::default();
    let mut fragments = |e: &Expr| {
        if let ExprKind::HtmlLit(parts) = &e.kind {
            let c = bynk_check::checker::fragment_inline_code(parts);
            out.scripts.extend(c.scripts);
            out.styles.extend(c.styles);
        }
    };
    let mut templates: Vec<InlineCode> = Vec::new();
    for &i in indices {
        for item in parsed[i].items() {
            match item {
                CommonsItem::Embed(e) if e.is_template() => {
                    let key = bynk_project::assets::normalise_asset_path(&e.path);
                    if let Some(text) = embed_text.get(&key) {
                        templates.push(inline_code(&analyse_template(text).analysis.tokens));
                    }
                }
                CommonsItem::Fn(f) => walk(&f.body, &mut fragments),
                CommonsItem::Service(s) => {
                    for h in &s.handlers {
                        walk(&h.body, &mut fragments);
                    }
                }
                CommonsItem::Agent(a) => {
                    for h in &a.handlers {
                        walk(&h.body, &mut fragments);
                    }
                }
                CommonsItem::Provider(p) => {
                    for op in &p.ops {
                        walk(&op.body, &mut fragments);
                    }
                }
                CommonsItem::Const(c) => {
                    bynk_model::vocabulary::walk_exprs(&c.init, &mut fragments)
                }
                CommonsItem::Type(_)
                | CommonsItem::Capability(_)
                | CommonsItem::Actor(_)
                | CommonsItem::Messages(_)
                | CommonsItem::Event(_)
                | CommonsItem::Asset(_)
                | CommonsItem::Embed(_) => {}
            }
        }
    }
    for t in templates {
        out.scripts.extend(t.scripts);
        out.styles.extend(t.styles);
    }
    out
}

fn walk(b: &Block, f: &mut impl FnMut(&Expr)) {
    bynk_model::vocabulary::walk_block_exprs(b, f);
}
