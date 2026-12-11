//! D11(b) (`design/tracks/gradual-deployments.md` §12, bynk-lang/bynk#5316): a candidate caller
//! pins each split callee it calls on a **changed** contract to that callee's candidate, so the
//! pair (candidate caller, stable callee), which the stable callee cannot answer, never occurs.
//!
//! A call between Workers is a service-binding `fetch`, and a caller may set
//! `Cloudflare-Workers-Version-Overrides` on it to choose the callee's version (P9, P14 to P18).
//! The candidate is uploaded with one plain-text variable, [`PINS_VAR`], a JSON object from each
//! pinned callee's script name to its candidate's version id, which the emitted runtime turns into
//! that header (`bynk-emit/runtime/src/boundary.ts`). Only a candidate is
//! uploaded with the variable, so a stable version uploaded by an ordinary deploy carries none; but a
//! promote routes the candidate to 100% without re-uploading it, so **a promoted caller keeps its
//! pins**. They name the version the callee had as its candidate: once the callee is promoted that
//! is its only version and the pin is harmless, and once the callee is redeployed it names a version
//! outside the deployment and Cloudflare ignores it (P14). A later split of the callee whose stable
//! is that very version would send every call from that caller to the stable and starve the
//! candidate of its share: that is D11-3's warning (`bynk.split.pin_baked`), not built here. A
//! callee with no key is routed by its percentages. The version id exists once the callee's
//! candidate is uploaded, and the callee goes first, so the id is a variable at upload, not code.

use std::collections::BTreeMap;

use super::*;
use crate::deploy::plan::Entry;
use crate::deploy::split_checks::code;

/// The variable a candidate caller is uploaded with.
pub(crate) const PINS_VAR: &str = bynk_project::env_protocol::SPLIT_PINS;

/// Cloudflare caps a plain-text variable at 5,120 bytes (error 10054, measured in P17).
pub(crate) const MAX_PINS_BYTES: usize = 5120;

/// The callees `worker`'s candidate is pinned to: each Worker it binds to that has a split and
/// whose contract this candidate expects differently from what the stable callee provides (a
/// **changed** edge; an unchanged edge pins nothing). Callee Worker key → its candidate's version
/// id. `expects` is the candidate's compiled view of each dependency's contract.
///
/// A callee whose candidate is not routed cannot be pinned to: the override applies only to a
/// version in the callee's current deployment, and is otherwise ignored. That is refused
/// (`contract_callee_fixed`) rather than uploaded without the pin.
pub(crate) fn needed(
    worker: &str,
    resources: &BTreeMap<String, Resources>,
    expects: &BTreeMap<String, BTreeMap<String, String>>,
    lock: &DeployLock,
    environment: &str,
) -> Result<BTreeMap<String, String>, Entry> {
    let mut pins = BTreeMap::new();
    let Some(declared) = resources.get(worker) else {
        return Ok(pins);
    };
    for callee in &declared.binds_to {
        let (Some(split), Some(callee_resources)) =
            (lock.splits(environment).get(callee), resources.get(callee))
        else {
            continue;
        };
        let Some((provides, _)) = lock.live_contract_record(environment, callee) else {
            continue;
        };
        let changed = hosted_contexts(callee_resources, callee)
            .iter()
            .filter_map(|context| expects.get(context))
            .flat_map(|services| services.iter())
            .any(|(service, hash)| provides.get(service) != Some(hash));
        if !changed {
            continue;
        }
        if split.is_pending() || split.percentage == 0 {
            return Err(Entry::new(
                code::CONTRACT_CALLEE_FIXED,
                format!(
                    "`{}` calls `{}` on a changed contract and `{}`'s candidate is not routed yet: a candidate caller is pinned to the callee's candidate, which must be in the callee's deployment first. Split the callee in the same run (callee first), or route its candidate with `--percentage`",
                    deployed_worker_name(environment, worker),
                    deployed_worker_name(environment, callee),
                    deployed_worker_name(environment, callee)
                ),
            )
            .with("caller", deployed_worker_name(environment, worker))
            .with("callee", deployed_worker_name(environment, callee)));
        }
        pins.insert(callee.clone(), split.candidate.clone());
    }
    Ok(pins)
}

/// The variable's value: each callee's **script name** (the structured-header key Cloudflare
/// matches) to its candidate's version id.
pub(crate) fn value(environment: &str, pins: &BTreeMap<String, String>) -> String {
    let by_script: BTreeMap<String, &String> = pins
        .iter()
        .map(|(callee, version)| (deployed_worker_name(environment, callee), version))
        .collect();
    serde_json::to_string(&by_script).unwrap_or_default()
}

/// The `--var` arguments of an upload: none for a Worker that pins nothing. A value over
/// [`MAX_PINS_BYTES`] is refused before anything is uploaded (`bynk.split.pins_too_large`): the
/// upload would otherwise fail at Cloudflare with an opaque variable error.
pub(crate) fn var_args(
    worker: &str,
    environment: &str,
    pins: &BTreeMap<String, String>,
) -> Result<Vec<String>, Entry> {
    if pins.is_empty() {
        return Ok(Vec::new());
    }
    let text = value(environment, pins);
    if text.len() > MAX_PINS_BYTES {
        return Err(Entry::new(
            code::PINS_TOO_LARGE,
            format!(
                "`{}` would pin {} split callees, and the pins ({} bytes) do not fit a variable (Cloudflare allows {MAX_PINS_BYTES}): nothing was uploaded; split fewer of its callees in one run",
                deployed_worker_name(environment, worker),
                pins.len(),
                text.len()
            ),
        )
        .with("worker", deployed_worker_name(environment, worker))
        .with("bytes", text.len() as u64));
    }
    Ok(vec!["--var".to_string(), format!("{PINS_VAR}:{text}")])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_keys_each_pin_by_the_callees_script_name() {
        let pins = BTreeMap::from([("shop-orders".to_string(), "v-2".to_string())]);
        assert_eq!(value("default", &pins), r#"{"shop-orders":"v-2"}"#);
        assert_eq!(
            var_args("shop-web", "default", &BTreeMap::new()),
            Ok(Vec::new())
        );
        assert_eq!(
            var_args("shop-web", "default", &pins).unwrap(),
            ["--var", r#"BYNK_SPLIT_PINS:{"shop-orders":"v-2"}"#]
        );
    }

    #[test]
    fn pins_over_the_variable_cap_are_refused_with_their_own_code() {
        let pins: BTreeMap<String, String> = (0..200)
            .map(|i| {
                (
                    format!("callee-{i:03}"),
                    "11111111-2222-3333-4444-555555555555".to_string(),
                )
            })
            .collect();
        let refused = var_args("shop-web", "default", &pins).unwrap_err();
        assert_eq!(refused.code, "bynk.split.pins_too_large");
        assert!(
            refused.message.contains("do not fit a variable"),
            "{}",
            refused.message
        );
    }
}
