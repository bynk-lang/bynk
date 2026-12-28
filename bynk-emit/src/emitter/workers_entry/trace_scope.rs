//! #3895: every entry point runs inside a trace.
//!
//! The Worker's `fetch`, `scheduled`, `queue` and `email` each move their body
//! into `__enterTrace(async () => { ... })`, which starts a trace (the platform's
//! own id when it gives one, otherwise a random one) and holds it in the request
//! scope for everything the entry awaits. A signed call or event delivery is also
//! an entry: `__verifyCall` replaces its trace with the one the caller carried,
//! after the signature has held, so a public request, which never reaches
//! `__verifyCall`, can never choose one.
//!
//! A Worker's own `fetch` is also run under `__confirmBuild` (#5700): a request that names a build
//! (`X-Bynk-Build`) is served only by that build, so a run against a fresh deploy never judges the
//! version before it. A member of a `[deploy.workers]` group leaves that to the group's entry, the
//! one the platform calls: a member answers the dispatcher, which knows a miss by the response's
//! identity, and the check would hand it a copy.
//!
//! Where the platform has no request scope (a Worker without `nodejs_als`), the
//! runtime runs the body as it is and nothing is carried.

use crate::ts_build::{block_arrow, call, ident, return_};
use bynk_ts::{TsExpr, TsObjectEntry};

/// The entry points a request, a cron run, a queue batch or an email reaches.
const ENTRY_POINTS: &[&str] = &["fetch", "scheduled", "queue", "email"];

/// Whether the platform calls an entry module itself, or a group's dispatcher does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CalledBy {
    Platform,
    Dispatcher,
}

/// The Worker's default export: its entries, each entry point run under a trace, and `fetch` only
/// for a request that names no other build when the platform calls it.
pub(crate) fn export_default(entries: Vec<TsObjectEntry>, called_by: CalledBy) -> TsExpr {
    let entries = enter_trace(entries);
    TsExpr::multiline_object_entries(match called_by {
        CalledBy::Platform => confirm_build(entries),
        CalledBy::Dispatcher => entries,
    })
}

/// `entries` with `fetch`'s body, which returns one expression, run by `__confirmBuild`.
fn confirm_build(mut entries: Vec<TsObjectEntry>) -> Vec<TsObjectEntry> {
    for entry in &mut entries {
        if let TsObjectEntry::Method {
            name, params, body, ..
        } = entry
            && name == "fetch"
        {
            let [request, env, ..] = params.as_slice() else {
                unreachable!("a Worker's `fetch` takes a request and its bindings");
            };
            let args = vec![
                ident(&request.name),
                ident(&env.name),
                block_arrow(Vec::new(), false, std::mem::take(body)),
            ];
            *body = vec![return_(Some(call(ident("__confirmBuild"), args)))];
        }
    }
    entries
}

/// `entries` with each entry point's body run under a new trace.
pub(crate) fn enter_trace(entries: Vec<TsObjectEntry>) -> Vec<TsObjectEntry> {
    entries
        .into_iter()
        .map(|entry| match entry {
            TsObjectEntry::Method {
                name,
                is_async,
                generics,
                params,
                return_type,
                doc,
                inline: _,
                body,
                span,
            } if ENTRY_POINTS.contains(&name.as_str()) => TsObjectEntry::Method {
                name,
                is_async,
                generics,
                params,
                return_type,
                doc,
                inline: false,
                body: vec![return_(Some(call(
                    ident("__enterTrace"),
                    vec![block_arrow(Vec::new(), true, body)],
                )))],
                span,
            },
            other @ (TsObjectEntry::Prop { .. }
            | TsObjectEntry::Shorthand(_)
            | TsObjectEntry::Method { .. }
            | TsObjectEntry::Spread(_)) => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bynk_ts::TsParam;

    fn printed(called_by: CalledBy) -> String {
        let method = |name: &str, params: &[&str]| {
            TsObjectEntry::method(
                name,
                true,
                params.iter().map(|p| TsParam::new(*p, None)).collect(),
                None,
                vec![return_(Some(ident("answer")))],
            )
        };
        let entries = vec![
            method("fetch", &["request", "env", "ctx"]),
            method("queue", &["batch", "env", "ctx"]),
        ];
        bynk_ts::print_expr(&export_default(entries, called_by))
    }

    /// #5700: only the entry the platform calls checks the build a request names, and only `fetch`.
    /// A group's member does not: its dispatcher knows a miss by the response's identity.
    #[test]
    fn only_the_entry_the_platform_calls_confirms_the_build() {
        let own = printed(CalledBy::Platform);
        assert_eq!(
            own.matches("__confirmBuild(request, env, () =>").count(),
            1,
            "{own}"
        );
        assert_eq!(own.matches("__enterTrace(").count(), 2, "{own}");
        let member = printed(CalledBy::Dispatcher);
        assert!(!member.contains("__confirmBuild"), "{member}");
        assert_eq!(member.matches("__enterTrace(").count(), 2, "{member}");
    }
}
