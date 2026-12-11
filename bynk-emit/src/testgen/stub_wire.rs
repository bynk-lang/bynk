//! #4190: the wire a stubbed cross-context call crosses at `integration`.
//!
//! A real call encodes its arguments and decodes its result through the consumed
//! context's codecs. At `integration` the stub's double is wrapped in
//! `__bynkWireStub` with those same codecs, imported from the context's emitted
//! `workers` handlers module (one codec per type), so a value the wire would
//! not carry fails the call.

use super::*;
use crate::emitter::RuntimeUse;
use crate::emitter::serialisation::{deserialise_ref_via, serialise_ref_via};
use bynk_check::test_suites::ResolvedStub;
use bynk_syntax::ast::TypeRef;
use bynk_ts::{TsDecl, TsExpr, TsStmt};

/// What a test module's printed text holds when it imports a context's codecs: the driver reads
/// it to build the `workers` output those imports resolve against.
pub const WIRE_IMPORT_MARK: &str = "__wire from \"../workers/";

/// The namespace the consumed context's codecs are imported under.
pub(super) fn wire_ns(ctx: &str) -> String {
    [&ctx.replace('.', "_"), "__wire"].concat()
}

/// `import * as <ns> from "../workers/<ctx>/handlers.js"`.
pub(super) fn wire_import(
    ctx: &str,
    ext: &str,
    layout: &bynk_project::worker_layout::WorkerLayout,
) -> TsStmt {
    let module = [
        "workers/",
        &layout.dir(ctx),
        "/",
        layout
            .own_module_specifier(ctx, "handlers.ts")
            .trim_start_matches("./")
            .trim_end_matches(".js"),
    ]
    .concat();
    TsStmt::decl(
        TsDecl::ImportNamespace {
            type_only: false,
            alias: wire_ns(ctx),
            from: parent_specifier(&module, ext),
        },
        None,
    )
}

/// `[serialise, deserialise]` for a type: the codecs a real call's wire applies, a base type's
/// included (a non-finite `Float` and an out-of-range `Int` are refused there).
fn codec_pair(t: &TypeRef, ns: &str, ru: &RuntimeUse) -> TsExpr {
    TsExpr::Array {
        items: vec![serialise_ref_via(t, ns, ru), deserialise_ref_via(t, ns, ru)],
        multiline: false,
    }
}

/// `__bynkWireStub(<double>, { <service>: { args: [...], ret: [...] }, ... })`.
pub(super) fn wire_wrap(rp: &ResolvedStub, ctx: &str, double: TsExpr, ru: &RuntimeUse) -> TsExpr {
    let ns = [&wire_ns(ctx), "."].concat();
    let ops: Vec<(String, TsExpr)> = rp
        .cap_decl
        .ops
        .iter()
        .map(|op| {
            let args = op
                .params
                .iter()
                .map(|p| codec_pair(&p.type_ref, &ns, ru))
                .collect();
            (
                op.name.name.clone(),
                TsExpr::object(vec![
                    (
                        "args".to_string(),
                        TsExpr::Array {
                            items: args,
                            multiline: false,
                        },
                    ),
                    ("ret".to_string(), codec_pair(&op.return_type, &ns, ru)),
                ]),
            )
        })
        .collect();
    call(ident("__bynkWireStub"), vec![double, TsExpr::object(ops)])
}

/// #5368 (the unit-suite side of the group fix): a stubbed consumed service's codecs are imported
/// from the Worker the layout puts its context in, behind the member prefix in a group.
#[cfg(test)]
mod wire_import_tests {
    use super::*;
    use bynk_project::worker_groups::{WorkerGroup, WorkerGroups};

    fn printed(layout: &bynk_project::worker_layout::WorkerLayout, ctx: &str) -> String {
        bynk_ts::print_stmt(&wire_import(ctx, "js", layout), 0)
    }

    #[test]
    fn an_ungrouped_context_is_imported_from_its_own_directory() {
        let layout = bynk_project::worker_layout::WorkerLayout::identity();
        assert!(
            printed(&layout, "shop.pricing").contains("\"../workers/shop-pricing/handlers.js\""),
            "{}",
            printed(&layout, "shop.pricing")
        );
    }

    #[test]
    fn a_group_member_is_imported_from_its_groups_directory_behind_its_prefix() {
        let groups = WorkerGroups::from([(
            "core".to_string(),
            WorkerGroup {
                contexts: vec!["shop.stock".to_string(), "shop.pricing".to_string()],
                ..WorkerGroup::default()
            },
        )]);
        let layout = bynk_project::worker_layout::WorkerLayout::from_groups(&groups);
        let text = printed(&layout, "shop.pricing");
        assert!(
            text.contains("\"../workers/core/shop-pricing.handlers.js\""),
            "{text}"
        );
    }
}
