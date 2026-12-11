//! The `cloudflare api` row (#4056 Decision F): whether the two variables that `bynk deploy`
//! needs to manage the project's account resources through Cloudflare's REST API are set.
//!
//! - It shows only for a project that declares an account resource
//!   ([`declares_account_resources`]), as the Docker row shows only for a Container.
//! - It is `ok` or `warn`, never `fail`: `bynk dev` runs the Deploy gate too and needs no token,
//!   and a redeploy with everything recorded needs none either. The deploy's own pre-flight
//!   refuses exactly when one is needed. `--strict` escalates the warning, as for every row.
//! - It is offline: whether each variable is set, never its value and never a call to check the
//!   token. The deploy's own calls report a bad token with the permission it lacks.

use super::{Level, Row, any_bynk_line, capability_of};
use crate::probe::Toolbox;

/// The variables, in the order the row names them.
const VARIABLES: [&str; 2] = ["CLOUDFLARE_API_TOKEN", "CLOUDFLARE_ACCOUNT_ID"];

/// The capability kinds whose resources live on the account and are managed or looked up
/// through Cloudflare's API: KV, R2, D1, queues, Vectorize, Hyperdrive (`Postgres`, `MySql`),
/// and the linked kinds.
const ACCOUNT_KINDS: &[&str] = &[
    "AiSearch",
    "D1",
    "Kv",
    "MtlsCertificate",
    "MySql",
    "Postgres",
    "Queue",
    "R2",
    "StoredSecret",
    "Vectorize",
];

const REMEDY: &str = "set CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID: `bynk deploy` creates, checks and deletes this project's account resources through Cloudflare's API; `wrangler login` covers the push only";

/// Whether the project declares an account resource: a `capability X = Kind …` of one of
/// [`ACCOUNT_KINDS`], a `queue(…)` source, or a use of the bare `Kv`. A text scan, as for the
/// Docker row: a comment that spells one counts.
pub(crate) fn declares_account_resources(root: &std::path::Path) -> bool {
    any_bynk_line(root, |line| {
        capability_of(line, ACCOUNT_KINDS)
            || has_queue_source(line)
            || uses_bare_kv(line)
            || has_events_source(line)
    })
}

/// #3898 (3c): whether the project has an event subscriber (`from Events(…)`), whose Worker
/// consumes a compiler-owned event queue the deploy provisions. A text scan, as above.
pub(crate) fn declares_event_subscribers(root: &std::path::Path) -> bool {
    any_bynk_line(root, has_events_source)
}

/// Whether `line` names a `from Events(…)` source.
fn has_events_source(line: &str) -> bool {
    starts_a_word(line, "from Events(")
}

/// #3898 (D9, D13): the event delivery row, a `warn` for any project with subscribers. Bynk
/// cannot read the account's plan yet (a follow-up), so it says what Workers Free allows rather
/// than whether it applies; it never fails a run.
pub(crate) fn event_delivery_row() -> Row {
    Row {
        label: "event delivery".into(),
        level: Level::Warn,
        detail: crate::deploy::FREE_PLAN_EVENT_LIMIT.into(),
        remedy: Some("use Workers Paid for production event workloads; Bynk does not read the account's plan, so this is said for every project with event subscribers".into()),
    }
}

/// #3517: whether `bynk.toml` names any Tail Worker consumer: a non-empty `tail_consumers` list under
/// `[deploy]` or in a worker group. An empty list names none (a group's turns the project's off).
pub(crate) fn names_tail_consumers(root: &std::path::Path) -> bool {
    let key = bynk_project::tail_consumers::KEY;
    let non_empty = |t: &toml::Table| {
        t.get(key)
            .and_then(toml::Value::as_array)
            .is_some_and(|list| !list.is_empty())
    };
    let Ok(text) = std::fs::read_to_string(root.join("bynk.toml")) else {
        return false;
    };
    let Ok(doc) = text.parse::<toml::Table>() else {
        return false;
    };
    let Some(deploy) = doc.get("deploy").and_then(toml::Value::as_table) else {
        return false;
    };
    non_empty(deploy)
        || deploy
            .get("workers")
            .and_then(toml::Value::as_table)
            .is_some_and(|groups| {
                groups
                    .values()
                    .filter_map(toml::Value::as_table)
                    .any(non_empty)
            })
}

/// #3517: the Tail Workers row, a `warn` for any project whose manifest names consumers. Cloudflare
/// accepts a Worker's `tail_consumers` only on Workers Paid and refuses a Free account's deploy
/// (code 100150); Bynk cannot read the account's plan before the push, so it says so up front and
/// never fails a run.
pub(crate) fn tail_workers_row() -> Row {
    Row {
        label: "tail workers".into(),
        level: Level::Warn,
        detail: "Tail Workers need the Workers Paid plan; a Free account's deploy is refused with Cloudflare code 100150 (`bynk.deploy.tail_needs_paid_plan`)".into(),
        remedy: Some("use Workers Paid, or remove `tail_consumers` from bynk.toml; Bynk does not read the account's plan, so this is said for every project that names Tail Worker consumers".into()),
    }
}

/// Whether `line` names a `queue(…)` source: `queue(` not preceded by an identifier character,
/// so `enqueue(` and `dequeue(` do not count.
fn has_queue_source(line: &str) -> bool {
    starts_a_word(line, "queue(")
}

/// Whether `line` calls the bare `Kv` (`Kv.get(…)`), which declares the Worker's own namespace.
fn uses_bare_kv(line: &str) -> bool {
    starts_a_word(line, "Kv.")
}

/// Whether `needle` occurs in `line` with no identifier character just before it.
fn starts_a_word(line: &str, needle: &str) -> bool {
    line.match_indices(needle).any(|(at, _)| {
        !line[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// The row: `ok` when both variables are set, else `warn` naming what is not.
pub(crate) fn cloudflare_api_row(tb: &dyn Toolbox) -> Row {
    let unset: Vec<&str> = VARIABLES
        .into_iter()
        .filter(|name| !tb.env_set(name))
        .collect();
    if unset.is_empty() {
        return Row {
            label: "cloudflare api".into(),
            level: Level::Ok,
            detail:
                "CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID set (the token is not checked here)"
                    .into(),
            remedy: None,
        };
    }
    Row {
        label: "cloudflare api".into(),
        level: Level::Warn,
        detail: format!("{} not set", unset.join(" and ")),
        remedy: Some(REMEDY.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_that_names_tail_consumers_is_found() {
        let dir = std::env::temp_dir().join(format!("bynk-doctor-tail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (manifest, names) in [
            ("[deploy]\ntail_consumers = [\"ops.logs\"]\n", true),
            (
                "[deploy.workers.core]\n  tail_consumers = [\"ops.logs\"]\n",
                true,
            ),
            ("[deploy.workers.core]\n  tail_consumers = []\n", false),
            ("[deploy]\ntail_consumers = []\n", false),
            ("[deploy]\n# tail_consumers = [\"ops.logs\"]\n", false),
            ("[project]\nname = \"p\"\n", false),
        ] {
            std::fs::write(dir.join("bynk.toml"), manifest).unwrap();
            assert_eq!(names_tail_consumers(&dir), names, "{manifest}");
        }
        assert_eq!(tail_workers_row().level, Level::Warn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_declaration_is_found_by_its_kind_or_a_queue_source_or_the_bare_kv() {
        for line in [
            "capability Sessions = Kv",
            "  capability Files = R2 @jurisdiction(\"eu\")",
            "capability Orders = D1",
            "capability Docs = Vectorize(dimensions: 768)",
            "capability Db = Postgres",
            "capability Jobs = Queue(\"jobs\")",
            "service fulfil from queue(\"order-events\") {",
            "\tlet stored <- Kv.get(keyOf(name))",
        ] {
            assert!(
                capability_of(line, ACCOUNT_KINDS) || has_queue_source(line) || uses_bare_kv(line),
                "{line}"
            );
        }
        for line in [
            "capability Limit = RateLimit",
            "capability Box = Container",
            "capability Cache = EdgeCache",
            "capability Store = Kvv",
            "let x <- MyKv.get(k)",
            "do jobs.enqueue(item)",
            "let next <- dequeue(q)",
        ] {
            assert!(
                !(capability_of(line, ACCOUNT_KINDS)
                    || has_queue_source(line)
                    || uses_bare_kv(line)),
                "{line}"
            );
        }
    }

    /// #3898 (3c): a subscriber is an account resource (its event queues), and its project gets
    /// the event delivery row; an emitting context alone does not.
    #[test]
    fn an_event_subscriber_is_found_by_its_source() {
        assert!(has_events_source("service OnPlaced from Events(Placed) {"));
        assert!(has_events_source(
            "service OnRush from Events(Placed { rush: true, .. }) {"
        ));
        assert!(!has_events_source(
            "\tlet _ <- Events.emit(Placed { id: id })"
        ));
        assert!(!has_events_source("// MyEvents(Placed)"));
        let row = event_delivery_row();
        assert_eq!(row.level, Level::Warn);
        assert!(row.detail.starts_with("on Workers Free"), "{}", row.detail);
        assert!(
            row.detail.contains("about 3,300 deliveries a day"),
            "{}",
            row.detail
        );
    }
}
