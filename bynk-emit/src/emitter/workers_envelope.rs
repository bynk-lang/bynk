//! The compose method of a handler whose actor declares an `envelope` (ADR 1204).

use super::http_handler_method_name_ir;
use super::workers::{handler_return, qualified_ts_type_ref};
use super::workers_entry::wire_ident;
use crate::ts_build::ident;
use bynk_syntax::ast::Handler;
use bynk_ts::{TsObjectEntry, TsParam, TsType};

/// The compose method of a handler whose actor declares an `envelope`. The router has verified the
/// delivery and decoded the envelope, so this takes the record, when the `by` clause binds it, and
/// hands it to the handler as the binder's value.
pub(super) fn emit_http_envelope_wrapper(
    sname: &str,
    h: &Handler,
    method: bynk_model::IrHttpMethod,
    path: &str,
    seam: &bynk_check::envelope::EnvelopeSeam,
) -> TsObjectEntry {
    let method_key = http_handler_method_name_ir(method, path, h.kind.arm());
    let mut params: Vec<TsParam> = Vec::new();
    let mut extras: Vec<TsObjectEntry> = Vec::new();
    if seam.binder.is_some() {
        params.push(TsParam::new(
            "__envelope".to_string(),
            Some(TsType::named(["handlers.", &seam.type_name].concat())),
        ));
        extras.push(TsObjectEntry::prop(
            "identity".to_string(),
            ident("__envelope"),
        ));
    }
    params.extend(h.params.iter().map(|p| {
        TsParam::new(
            wire_ident(&p.name.name),
            Some(qualified_ts_type_ref(&p.type_ref)),
        )
    }));
    let args = h
        .params
        .iter()
        .map(|p| ident(wire_ident(&p.name.name)))
        .collect();
    TsObjectEntry::Method {
        name: method_key.clone(),
        is_async: true,
        generics: Vec::new(),
        params,
        return_type: None,
        doc: None,
        inline: false,
        body: vec![handler_return(sname, &method_key, args, extras)],
        span: None,
    }
}
