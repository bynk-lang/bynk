//! Queues over REST (1D.4d, #4056 Decision C): each operation as a [`Request`] and a decoder for
//! its answer. [`super::super::Account`] runs them.
//!
//! Cloudflare's endpoints (`/accounts/{account_id}/queues`), as the API reference documents them:
//! the listing is paged (`page`, `per_page` up to 500, `result_info.total_pages`) and each entry
//! has a `queue_id` and a `queue_name`. A queue is created by name but deleted by id, and the
//! reference has no lookup by name, so a name is found by listing and matching it exactly. The
//! reference documents `10104 QueueNotFound` for a queue that does not exist, but Cloudflare
//! answers a delete of a queue already gone with 404 `11000` ("Queue '…' not found"), as the 1D.4
//! sandbox check recorded (#4056, #4600): both mean gone. A name already taken was answered 409
//! `11009`, but a refused create is read from the account, not from its code
//! (`deploy::provisioning`).

use super::{Method, Request};
use crate::cloudflare::Idempotent;

/// The account's queues.
pub(crate) const QUEUES: &str = "/queues";

/// The codes that mean a queue does not exist: `11000`, which a delete of a queue already gone
/// answers (recorded by the 1D.4 sandbox check, #4056, #4600), and `10104 QueueNotFound`, which
/// the Queues error-code reference documents.
pub(crate) const NOT_FOUND: [u64; 2] = [11000, 10104];

/// How many queues a listing page asks for.
const PER_PAGE: u32 = 100;

/// The most listing pages a lookup reads. The listing is documented as paged to
/// `result_info.total_pages`; this bound, and the stop on a page that brings no queue not already
/// seen, keep an answer without `total_pages` that ignored `page=N` from being asked for forever
/// (the 1D.4c review's finding for Vectorize). A hundred pages of 100 is far beyond any account
/// the deploy has met.
pub(crate) const MAX_PAGES: u64 = 100;

/// The `queue_id` of each entry on one listing page.
pub(crate) fn ids(body: &serde_json::Value) -> Vec<String> {
    body["result"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|q| q["queue_id"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `id` can be a queue id: plain ASCII alphanumeric, at most 32 (the reference's
/// "maxLength 32"). Anything else is refused before it can reach a request path.
pub(crate) fn is_queue_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// `GET /queues?per_page=100&page=N`: one page of the listing.
pub(crate) fn list_page(page: u64) -> Request {
    Request {
        method: Method::Get,
        path: format!("{QUEUES}?per_page={PER_PAGE}&page={page}"),
        body: None,
        header: None,
        idempotent: Idempotent::Yes,
    }
}

/// The id of the queue named exactly `name` on one listing page, and how many entries the page
/// held; `None` when the answer has no `result` list.
pub(crate) fn found(body: &serde_json::Value, name: &str) -> Option<(Option<String>, usize)> {
    let entries = body["result"].as_array()?;
    let id = entries
        .iter()
        .find(|q| q["queue_name"].as_str() == Some(name))
        .and_then(|q| q["queue_id"].as_str())
        .map(str::to_string);
    Some((id, entries.len()))
}

/// `POST /queues {"queue_name": …}`. Not idempotent: a second create of the same name fails.
pub(crate) fn create(name: &str) -> Request {
    Request {
        method: Method::Post,
        path: QUEUES.to_string(),
        body: Some(serde_json::json!({ "queue_name": name })),
        header: None,
        idempotent: Idempotent::No,
    }
}

/// #3898 (3c): the message retention a compiler-owned event queue is created with, in seconds:
/// 14 days, the longest Workers Paid allows (durable event delivery D5).
pub(crate) const EVENT_QUEUE_RETENTION_SECONDS: u64 = 1_209_600;

/// #4679 (live check L6.1): the longest message retention Workers Free allows, in seconds: 1 day.
/// A create asking for more is refused with [`RETENTION_OUT_OF_RANGE`].
pub(crate) const FREE_PLAN_EVENT_QUEUE_RETENTION_SECONDS: u64 = 86_400;

/// #4679 (live check L6.1): Cloudflare's code for a `message_retention_period` the account's plan
/// does not allow ("must be between 60 and 86400 seconds" on Workers Free).
pub(crate) const RETENTION_OUT_OF_RANGE: u64 = 100_128;

/// #3898 (3c): `POST /queues {"queue_name": …, "settings": {"message_retention_period": …}}`,
/// an event queue (or event dead-letter queue) made with `retention_seconds` of message
/// retention. Not idempotent, as [`create`] is not. Retention is only ever set here, at the
/// create: a `PATCH` of it answers an opaque `10013` (L6.1).
pub(crate) fn create_event_queue(name: &str, retention_seconds: u64) -> Request {
    Request {
        method: Method::Post,
        path: QUEUES.to_string(),
        body: Some(serde_json::json!({
            "queue_name": name,
            "settings": { "message_retention_period": retention_seconds },
        })),
        header: None,
        idempotent: Idempotent::No,
    }
}

/// #4680: how far back an orphaned event queue's backlog is read, in minutes. The dataset is a
/// per-minute average that lags (live check L6.3), so the window is wide and the answer is
/// approximate: a guard, not a count.
pub(crate) const BACKLOG_WINDOW_MINUTES: u32 = 30;

/// The most messages and bytes any minute of the window averaged waiting in a queue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Backlog {
    pub(crate) messages: f64,
    pub(crate) bytes: f64,
}

impl Backlog {
    /// Whether anything waited: any average above zero counts, however small.
    pub(crate) fn any(self) -> bool {
        self.messages > 0.0 || self.bytes > 0.0
    }

    /// `~3 messages, 21 bytes`, rounded up so a fraction never reads as nothing.
    pub(crate) fn shown(self) -> String {
        let n = self.messages.ceil() as u64;
        format!(
            "~{n} message{}, {} byte{}",
            if n == 1 { "" } else { "s" },
            self.bytes.ceil() as u64,
            if self.bytes.ceil() as u64 == 1 {
                ""
            } else {
                "s"
            },
        )
    }
}

/// The GraphQL query for a queue's backlog, one row per minute of `[since, until]` (RFC 3339).
pub(crate) const BACKLOG_QUERY: &str = "query($account: String!, $queue: String!, $since: Time!, $until: Time!) { viewer { accounts(filter: {accountTag: $account}) { queueBacklogAdaptiveGroups(limit: 100, filter: {queueId: $queue, datetimeMinute_geq: $since, datetimeMinute_leq: $until}, orderBy: [datetimeMinute_DESC]) { dimensions { datetimeMinute } avg { messages bytes } } } } }";

/// The query's variables.
pub(crate) fn backlog_variables(
    account: &str,
    queue_id: &str,
    since: &str,
    until: &str,
) -> serde_json::Value {
    serde_json::json!({ "account": account, "queue": queue_id, "since": since, "until": until })
}

/// The window's backlog from the answer; `None` when the answer does not have the shape asked
/// for (no `viewer.accounts[0]`, or a row without numbers), which the caller fails closed on. No
/// rows is `Some` of nothing waiting: a queue that is idle has no row.
pub(crate) fn backlog(body: &serde_json::Value) -> Option<Backlog> {
    let rows = body["data"]["viewer"]["accounts"][0]["queueBacklogAdaptiveGroups"].as_array()?;
    let mut worst = Backlog {
        messages: 0.0,
        bytes: 0.0,
    };
    for row in rows {
        worst.messages = worst.messages.max(row["avg"]["messages"].as_f64()?);
        worst.bytes = worst.bytes.max(row["avg"]["bytes"].as_f64()?);
    }
    Some(worst)
}

/// `GET /queues/{queue_id}/consumers`: the queue's consumers, for an id that [`is_queue_id`].
///
/// #4601: a queue a Worker consumes cannot be deleted (400 `11005`), and the Worker cannot be
/// deleted while it consumes the queue (403 `10064`), as the 1D.4 sandbox teardown found
/// (#4056). Removing the consumer first breaks the cycle, so a queue is deleted after its
/// consumers.
pub(crate) fn list_consumers(queue_id: &str) -> Request {
    Request {
        method: Method::Get,
        path: format!("{QUEUES}/{queue_id}/consumers"),
        body: None,
        header: None,
        idempotent: Idempotent::Yes,
    }
}

/// One of a queue's consumers: its id, the Worker it runs when it names one, and whether it is
/// an HTTP pull consumer (`"type": "http_pull"`), which runs no Worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Consumer {
    pub(crate) id: String,
    pub(crate) script: Option<String>,
    pub(crate) pull: bool,
}

impl Consumer {
    /// Whether this is a Worker consumer running one of `own` (the project's scripts).
    pub(crate) fn is_own(&self, own: &std::collections::BTreeSet<String>) -> bool {
        !self.pull && self.script.as_ref().is_some_and(|s| own.contains(s))
    }

    /// The consumer as a refusal names it, with the command that detaches it from `queue`.
    fn foreign(&self, queue: &str) -> (String, String) {
        match (&self.script, self.pull) {
            (Some(script), false) => (
                format!("the Worker `{script}` (not one of this project's Workers)"),
                format!("wrangler queues consumer remove {queue} {script}"),
            ),
            (_, true) => (
                format!("the HTTP pull consumer `{}`", self.id),
                format!("wrangler queues consumer http remove {queue}"),
            ),
            (None, false) => (
                format!("the consumer `{}`, which names no Worker", self.id),
                format!("DELETE /queues/{{queue_id}}/consumers/{}", self.id),
            ),
        }
    }
}

/// #4601: why the queue `queue` is not deleted while `foreign` consume it: each named, with the
/// command that detaches it. Bynk detaches only its own Workers; a foreign Worker or an HTTP pull
/// consumer is someone else's reader, so the queue is left for a person to decide.
pub(crate) fn foreign_consumers(queue: &str, foreign: &[&Consumer]) -> String {
    let (names, commands): (Vec<String>, Vec<String>) =
        foreign.iter().map(|c| c.foreign(queue)).unzip();
    format!(
        "the queue `{queue}` is consumed by {}, so nothing was deleted for it: detach {} by hand \
         (`{}`) or keep the queue",
        names.join(" and "),
        if foreign.len() == 1 { "it" } else { "them" },
        commands.join("`, `"),
    )
}

/// The consumers in a [`list_consumers`] answer; `None` when it has no `result` list or an entry
/// has no `consumer_id`.
pub(crate) fn consumers(body: &serde_json::Value) -> Option<Vec<Consumer>> {
    body["result"]
        .as_array()?
        .iter()
        .map(|c| {
            Some(Consumer {
                id: c["consumer_id"].as_str()?.to_string(),
                script: c["script"]
                    .as_str()
                    .or_else(|| c["script_name"].as_str())
                    .map(str::to_string),
                pull: c["type"].as_str() == Some("http_pull"),
            })
        })
        .collect()
}

/// `DELETE /queues/{queue_id}/consumers/{consumer_id}`, for ids that [`is_queue_id`].
pub(crate) fn delete_consumer(queue_id: &str, consumer_id: &str) -> Request {
    Request {
        method: Method::Delete,
        path: format!("{QUEUES}/{queue_id}/consumers/{consumer_id}"),
        body: None,
        header: None,
        idempotent: Idempotent::Yes,
    }
}

/// `DELETE /queues/{queue_id}`, for an id that [`is_queue_id`].
pub(crate) fn delete(id: &str) -> Request {
    Request {
        method: Method::Delete,
        path: format!("{QUEUES}/{id}"),
        body: None,
        header: None,
        idempotent: Idempotent::Yes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_operation_is_the_documented_request() {
        assert_eq!(list_page(3).path, "/queues?per_page=100&page=3");
        let create = create("jobs");
        assert_eq!(
            (create.method, create.idempotent),
            (Method::Post, Idempotent::No)
        );
        assert_eq!(create.body.unwrap().to_string(), r#"{"queue_name":"jobs"}"#);
        let delete = delete("0a1b2c");
        assert_eq!(
            (delete.method, delete.path.as_str()),
            (Method::Delete, "/queues/0a1b2c")
        );
        let listed = list_consumers("0a1b2c");
        assert_eq!(
            (listed.method, listed.path.as_str()),
            (Method::Get, "/queues/0a1b2c/consumers")
        );
        let removed = delete_consumer("0a1b2c", "9f8e7d");
        assert_eq!(
            (removed.method, removed.path.as_str()),
            (Method::Delete, "/queues/0a1b2c/consumers/9f8e7d")
        );
    }

    #[test]
    fn a_queues_consumers_are_read_with_the_worker_they_run() {
        let body = serde_json::json!({"result": [
            {"consumer_id": "9f8e7d", "script": "shop-jobs", "type": "worker"},
            {"consumer_id": "1a2b3c", "script_name": "older-shape"},
            {"consumer_id": "4d5e6f", "type": "http_pull"},
        ]});
        assert_eq!(
            consumers(&body).unwrap(),
            [
                Consumer {
                    id: "9f8e7d".into(),
                    script: Some("shop-jobs".into()),
                    pull: false,
                },
                Consumer {
                    id: "1a2b3c".into(),
                    script: Some("older-shape".into()),
                    pull: false,
                },
                Consumer {
                    id: "4d5e6f".into(),
                    script: None,
                    pull: true,
                },
            ]
        );
        assert_eq!(consumers(&serde_json::json!({"result": []})).unwrap(), []);
        assert_eq!(consumers(&serde_json::json!({})), None);
        assert_eq!(
            consumers(&serde_json::json!({"result": [{"script": "x"}]})),
            None
        );
    }

    #[test]
    fn a_queue_is_found_by_its_exact_name() {
        let page = serde_json::json!({"result": [
            {"queue_id": "q1", "queue_name": "jobs-dlq"},
            {"queue_id": "q2", "queue_name": "jobs"}
        ]});
        assert_eq!(found(&page, "jobs"), Some((Some("q2".to_string()), 2)));
        assert_eq!(found(&page, "job"), Some((None, 2)));
        assert_eq!(found(&serde_json::json!({"result": null}), "jobs"), None);
    }

    /// #4680: the window's worst minute, over the shape L6.3 recorded; no rows is nothing
    /// waiting, and an answer without the shape is `None` (the caller fails closed).
    #[test]
    fn the_backlog_is_the_worst_minute_of_the_window() {
        let rows = |groups: serde_json::Value| {
            serde_json::json!({"data": {"viewer": {"accounts": [
                {"queueBacklogAdaptiveGroups": groups}
            ]}}})
        };
        let body = rows(serde_json::json!([
            {"dimensions": {"datetimeMinute": "t1"}, "avg": {"messages": 0.5, "bytes": 3.0}},
            {"dimensions": {"datetimeMinute": "t2"}, "avg": {"messages": 3.0, "bytes": 21.0}},
        ]));
        let backlog = backlog(&body).unwrap();
        assert_eq!((backlog.messages, backlog.bytes), (3.0, 21.0));
        assert_eq!(backlog.shown(), "~3 messages, 21 bytes");
        assert!(backlog.any());
        let idle = super::backlog(&rows(serde_json::json!([]))).unwrap();
        assert!(!idle.any());
        let fraction = super::backlog(&rows(serde_json::json!([
            {"avg": {"messages": 0.25, "bytes": 2.0}}
        ])))
        .unwrap();
        assert!(fraction.any(), "a fraction is still a backlog");
        assert_eq!(fraction.shown(), "~1 message, 2 bytes");
        for bad in [
            serde_json::json!({}),
            serde_json::json!({"data": {"viewer": {"accounts": []}}}),
            rows(serde_json::json!([{"avg": {"messages": "x"}}])),
        ] {
            assert!(super::backlog(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn only_a_plain_id_is_a_queue_id() {
        assert!(is_queue_id("0123456789abcdef0123456789abcdef"));
        for bad in ["", "a/b", "../x", "a?b"] {
            assert!(!is_queue_id(bad), "{bad:?}");
        }
        assert!(!is_queue_id(&"a".repeat(33)));
    }
}
