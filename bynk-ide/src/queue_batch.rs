//! The editor surfaces of a queue consumer's `on batch` handler (queue-batch-handler track,
//! #3882, slice 6): the hover on `batch` and on the names it brings (`retry`, an element's
//! `message`/`delivery`/`handle`, a test's `svc.batch` and the `acked`/`retried`/`skipped` of its
//! outcome), the keyword's semantic token, `batch` after `on` where a queue service has one, the
//! test address's completion and its signature.
//!
//! `batch` is a contextual word, lexed as an identifier, so everything here is lexical or reads a
//! parse, like [`crate::queue_delivery`]. Hovers answer only in the shape that makes the name mean
//! something, so a field called `message` or a method called `batch` elsewhere keeps its own.

use std::collections::HashMap;
use std::path::PathBuf;

use bynk_syntax::ast::{CommonsItem, HandlerKind, ServiceProtocol, SourceUnit};
use bynk_syntax::lexer::{Token, TokenKind, tokenize};
use bynk_syntax::span::Span;

use crate::completion::{Completion, CompletionKind, for_each_unit, innermost_open_brace};

/// What the `batch` of `on batch` hovers as.
pub const BATCH_HANDLER_DOC: &str = "```bynk\non batch(items: List[Queued[T]]) -> Effect[BatchResult] by <actor> { … }\n```\n\nA queue consumer that takes its whole batch at once, rather than one message per call (`on message`). The handler runs once per delivered batch, over the messages that were decoded and admitted, from 1 to the consumer's `batchSize` of them (10 unless `delivery { batchSize }` says otherwise). Each element is a `Queued[T]`: its `message`, its `delivery` metadata and the `handle` to retry it by. Return `BatchResult { retry: [...] }` naming the handles to retry; every message not named is acknowledged, so `BatchResult {}` acknowledges the batch. A handler that faults retries the whole batch. A queue has `on message` or `on batch`, never both, and `on batch` takes no `by` sum (`bynk.queue.batch_by_sum`).";

/// What a test's `svc.batch(…)` hovers as.
pub const BATCH_ADDRESS_DOC: &str = "```bynk\nsvc.batch(messages: List[T], deliveries: List[QueueDelivery]?) -> Effect[BatchOutcome]\n```\n\nDelivers `messages` to the consumer's `on batch` handler as one batch and yields a `BatchOutcome`: the positions of the messages in `messages` that were `acked`, `retried` and `skipped` (settled before the handler ran: a body that did not decode, or one a signed consumer refused). `deliveries`, when given, has one `QueueDelivery` per message (`bynk.test.queue_address_mismatch` otherwise); without it each is a first attempt. A handler that faults has every message it was given retried. At `system` the batch goes through the Worker's own `queue` entry.";

/// The `retry` field of a `BatchResult` literal.
const RETRY_FIELD_DOC: &str = "```bynk\nretry: List[Handle]\n```\n\nThe messages of the batch to retry, named by the `handle` of their `Queued` element. A message not named is acknowledged. A handle that is not from this batch faults the handler, and the whole batch is retried. A message named twice is retried once; the consumer's `retryDelay` applies.";

/// The fields of a batch element, `Queued[T]`.
const QUEUED_FIELDS: &[(&str, &str)] = &[
    (
        "message",
        "```bynk\nmessage: T\n```\n\nThe decoded body of this message of the batch.",
    ),
    (
        "delivery",
        "```bynk\ndelivery: QueueDelivery\n```\n\nThis message's delivery metadata: its attempt count (`attempts`) and when it was sent (`sentAt`), as an `on message` handler's `QueueDelivery` parameter.",
    ),
    (
        "handle",
        "```bynk\nhandle: Handle\n```\n\nNames this message in the `retry` list of the `BatchResult` the handler returns. A `Handle` cannot be built, stored, sent or put on the wire (`bynk.queue.handle_escapes`), and means nothing outside this batch.",
    ),
];

/// The fields of a test's `BatchOutcome`.
const OUTCOME_FIELDS: &[(&str, &str)] = &[
    (
        "acked",
        "```bynk\nacked: List[Int]\n```\n\nThe positions (in the list the case gave) of the messages the handler's verdict acknowledged: every message it did not retry.",
    ),
    (
        "retried",
        "```bynk\nretried: List[Int]\n```\n\nThe positions of the messages the handler retried, or every message it was given when it faulted.",
    ),
    (
        "skipped",
        "```bynk\nskipped: List[Int]\n```\n\nThe positions of the messages settled before the handler ran, which it never saw: a body that did not decode, or one a signed consumer refused (a replay of an earlier batch's message, an unsigned message).",
    ),
];

fn word<'s>(source: &'s str, tokens: &[Token], i: usize) -> Option<&'s str> {
    source.get(tokens.get(i)?.span.start..tokens.get(i)?.span.end)
}

/// Whether the token at `idx` is the `batch` of `on batch`.
fn is_batch_keyword(source: &str, tokens: &[Token], idx: usize) -> bool {
    tokens[idx].kind == TokenKind::Ident
        && word(source, tokens, idx) == Some("batch")
        && idx > 0
        && tokens[idx - 1].kind == TokenKind::On
}

/// The spans of each `batch` of an `on batch` handler, for the `keyword` semantic token (as the
/// grammar highlights `message`).
pub fn batch_keyword_spans(source: &str) -> Vec<Span> {
    let Ok(tokens) = tokenize(source) else {
        return Vec::new();
    };
    (0..tokens.len())
        .filter(|&i| is_batch_keyword(source, &tokens, i))
        .map(|i| tokens[i].span)
        .collect()
}

/// The name of the `from queue` service whose `{ … }` body holds `offset`. Read from the token
/// stream, so spacing and comments do not matter. `None` in any other service (HTTP, cron, email,
/// event, WebSocket), in an agent, or outside one.
fn enclosing_queue_service(text: &str, offset: usize) -> Option<String> {
    let tokens = tokenize(text).ok()?;
    let mut from = offset;
    // Climb out of nested braces to the one that opens the service body.
    loop {
        let open = innermost_open_brace(text, from)?;
        let idx = tokens.iter().position(|t| t.span.start == open)?;
        let service = (0..idx)
            .rev()
            .take_while(|&i| !matches!(tokens[i].kind, TokenKind::LBrace | TokenKind::RBrace))
            .find(|&i| word(text, &tokens, i) == Some("service"));
        if let Some(s) = service {
            let name = word(text, &tokens, s + 1)?.to_string();
            let queue = (s + 2..idx).any(|i| {
                word(text, &tokens, i) == Some("from")
                    && word(text, &tokens, i + 1) == Some("queue")
            });
            return queue.then_some(name);
        }
        from = open;
    }
}

/// Whether `batch` is offered after `on` at `offset`: inside a `from queue` service that has no
/// `on message` (a queue has one of the two). `false` in an HTTP, cron, email, event or
/// WebSocket service, an agent, or outside any service.
pub fn offers_batch_handler(text: &str, offset: usize) -> bool {
    let (Some(name), Ok(tokens)) = (enclosing_queue_service(text, offset), tokenize(text)) else {
        return false;
    };
    !tokens.iter().enumerate().any(|(i, t)| {
        t.kind == TokenKind::Ident
            && word(text, &tokens, i) == Some("message")
            && i > 0
            && tokens[i - 1].kind == TokenKind::On
            && service_of(text, &tokens, i).as_deref() == Some(name.as_str())
    })
}

/// The name of the service whose header most recently precedes token `i`.
fn service_of(text: &str, tokens: &[Token], i: usize) -> Option<String> {
    let s = (0..i)
        .rev()
        .find(|&k| word(text, tokens, k) == Some("service"))?;
    word(text, tokens, s + 1).map(str::to_string)
}

/// The completion for `batch` after `on`, as the handler kinds are offered.
pub fn batch_handler_candidate() -> Completion {
    Completion::item(
        "batch",
        CompletionKind::Keyword,
        Some("handler kind".to_string()),
    )
}

/// Whether the queue service `service` (found in `doc_text` or the project's `files`) consumes
/// its queue with `on batch` (`Some(true)`), `on message` (`Some(false)`), or is not a queue
/// consumer (`None`).
fn consumes_in_batches(
    service: &str,
    doc_text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> Option<bool> {
    let mut found = None;
    for_each_unit(doc_text, files, |unit| {
        let SourceUnit::Context(c) = unit else {
            return;
        };
        for item in &c.items {
            let CommonsItem::Service(s) = item else {
                continue;
            };
            if s.name.name != service || !matches!(s.protocol, ServiceProtocol::Queue { .. }) {
                continue;
            }
            if s.handlers
                .iter()
                .any(|h| matches!(h.kind, HandlerKind::Batch))
            {
                found = Some(true);
            } else if s
                .handlers
                .iter()
                .any(|h| matches!(h.kind, HandlerKind::Message))
            {
                found = Some(false);
            }
        }
    });
    found
}

/// Whether `text` is a suite: its first token that is not a comment is `suite`. The test
/// addresses exist only in a case, and a lexical cell must not answer in a handler, where the same
/// name is a parameter or a local whose own members the typed completion offers.
fn in_suite(text: &str) -> bool {
    tokenize(text).ok().is_some_and(|toks| {
        toks.iter()
            .find(|t| !matches!(t.kind, TokenKind::Comment))
            .is_some_and(|t| t.kind == TokenKind::Suite)
    })
}

/// Whether `name` is bound as a local of the case in `text`: `let name =`, `let name <-`, a
/// lambda parameter `(name) =>` or `name =>`. Such a name is a value, not the service.
fn bound_as_local(text: &str, name: &str) -> bool {
    [
        format!("let {name} ="),
        format!("let {name} <-"),
        format!("({name}) =>"),
        format!("{name} =>"),
    ]
    .iter()
    .any(|pat| text.contains(pat.as_str()))
}

/// `svc.<cursor>` where `svc` is a queue consumer of the project: the test address its handler
/// kind gives, `batch` for an `on batch` consumer and `message` for an `on message` one, never
/// the other. `None` when the receiver is not a queue service.
pub fn address_candidates(
    line_prefix: &str,
    doc_text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> Option<Vec<Completion>> {
    let head = line_prefix
        .trim_end_matches(|c: char| c.is_alphanumeric() || c == '_')
        .strip_suffix('.')?;
    let start = head
        .char_indices()
        .rfind(|&(_, c)| !(c.is_alphanumeric() || c == '_'))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let receiver = &head[start..];
    if receiver.is_empty() || head[..start].ends_with('.') {
        return None;
    }
    if !in_suite(doc_text) || bound_as_local(doc_text, receiver) {
        return None;
    }
    let batch = consumes_in_batches(receiver, doc_text, files)?;
    let (label, detail) = if batch {
        (
            "batch",
            "svc.batch(messages, deliveries?) — one batch to the `on batch` handler, yielding a `BatchOutcome`",
        )
    } else {
        (
            "message",
            "svc.message(message, delivery?) — one message to the `on message` handler",
        )
    };
    Some(vec![Completion::item(
        label,
        CompletionKind::Member,
        Some(detail.to_string()),
    )])
}

/// `r.<cursor>` where `r` was bound as `let r <- svc.batch(…)` in the buffer, `svc` an `on batch`
/// consumer of the project: the fields of the `BatchOutcome` it yields. A suite's expressions carry
/// no recorded types, so this reads the binding from the text, as the hover does. `None` for any
/// other receiver.
pub fn outcome_member_candidates(
    line_prefix: &str,
    doc_text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> Option<Vec<Completion>> {
    let head = line_prefix
        .trim_end_matches(|c: char| c.is_alphanumeric() || c == '_')
        .strip_suffix('.')?;
    if !in_suite(doc_text) {
        return None;
    }
    let dotted = format!("{head}.");
    let receiver = receiver_before_dot(&dotted)?;
    let service = batch_binding_service(doc_text, receiver)?;
    (consumes_in_batches(&service, doc_text, files) == Some(true)).then(|| {
        OUTCOME_FIELDS
            .iter()
            .map(|(name, doc)| {
                let mut item = Completion::item(
                    *name,
                    CompletionKind::Field,
                    Some("List[Int] — positions in the batch the case gave".to_string()),
                );
                item.documentation = Some((*doc).to_string());
                item
            })
            .collect()
    })
}

/// The signature label of a queue service's `svc.batch(…)` test address: the messages, and the
/// optional deliveries that pair with them. `None` when `service` is not an `on batch` consumer.
pub fn batch_address_label(
    service: &str,
    doc_text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> Option<String> {
    let mut label = None;
    for_each_unit(doc_text, files, |unit| {
        let SourceUnit::Context(c) = unit else {
            return;
        };
        for item in &c.items {
            let CommonsItem::Service(s) = item else {
                continue;
            };
            if s.name.name != service || !matches!(s.protocol, ServiceProtocol::Queue { .. }) {
                continue;
            }
            let Some(h) = s
                .handlers
                .iter()
                .find(|h| matches!(h.kind, HandlerKind::Batch))
            else {
                continue;
            };
            let Some(items_param) = h.params.first() else {
                continue;
            };
            let element = match crate::symbols::type_ref_str(&items_param.type_ref).as_str() {
                list if list.starts_with("List[Queued[") && list.ends_with("]]") => {
                    list["List[Queued[".len()..list.len() - 2].to_string()
                }
                _ => "T".to_string(),
            };
            label = Some(format!(
                "{service}.batch(messages: List[{element}], deliveries: List[QueueDelivery]?)"
            ));
        }
    });
    label
}

/// The text of the identifier run around `offset`, and its start.
fn ident_run(source: &str, offset: usize) -> Option<(usize, &str)> {
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let offset = offset.min(source.len());
    let start = source[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_ident(*c))
        .last()
        .map_or(offset, |(i, _)| i);
    let end = source[start..]
        .char_indices()
        .find(|(_, c)| !is_ident(*c))
        .map_or(source.len(), |(i, _)| start + i);
    (start < end).then(|| (start, &source[start..end]))
}

/// The identifier right before the `.` that ends `before`.
fn receiver_before_dot(before: &str) -> Option<&str> {
    let head = before.strip_suffix('.')?;
    let start = head
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '_')
        .last()
        .map(|(i, _)| i)?;
    let run = &head[start..];
    // `a.b.c`: the receiver is itself a field, which is not a local this reads.
    (!head[..start].ends_with('.')).then_some(run)
}

/// Whether `offset` is inside an `on batch` handler's body or header.
fn in_batch_handler(source: &str, offset: usize) -> bool {
    let Ok(tokens) = tokenize(source) else {
        return false;
    };
    let Some(idx) = tokens.iter().position(|t| t.span.start >= offset) else {
        return false;
    };
    // The nearest `on` before the cursor decides the handler it is in.
    (0..idx)
        .rev()
        .find(|&i| tokens[i].kind == TokenKind::On)
        .is_some_and(|on| is_batch_keyword(source, &tokens, on + 1))
}

/// Hover on a word of the `on batch` surface, `None` anywhere that word means something else:
///
/// - `batch` after `on`: the handler form;
/// - `<service>.batch`: the test address, when `service` is an `on batch` consumer;
/// - `retry` in a `BatchResult { … }` literal;
/// - `message` / `delivery` / `handle` after a `.` in an `on batch` handler;
/// - `acked` / `retried` / `skipped` after a `.` on a binding of `<service>.batch(…)`'s result.
pub fn describe_batch_at(
    source: &str,
    offset: usize,
    files: Option<&HashMap<PathBuf, String>>,
) -> Option<String> {
    let tokens = tokenize(source).ok()?;
    let idx = tokens
        .iter()
        .position(|t| t.span.start <= offset && offset < t.span.end)?;
    if tokens[idx].kind != TokenKind::Ident {
        return None;
    }
    if is_batch_keyword(source, &tokens, idx) {
        return Some(BATCH_HANDLER_DOC.to_string());
    }
    let (start, name) = ident_run(source, offset)?;
    let before = &source[..start];
    // `retry:` as the first field of `BatchResult { … }`.
    if name == "retry"
        && tokens.get(idx + 1).map(|t| t.kind) == Some(TokenKind::Colon)
        && let Some(open) = innermost_open_brace(source, start)
        && crate::completion::word_before_brace(source, open) == "BatchResult"
    {
        return Some(RETRY_FIELD_DOC.to_string());
    }
    let receiver = receiver_before_dot(before)?;
    // `<service>.batch(`: the test address.
    if name == "batch" && tokens.get(idx + 1).map(|t| t.kind) == Some(TokenKind::LParen) {
        return consumes_in_batches(receiver, source, files)
            .filter(|b| *b)
            .map(|_| BATCH_ADDRESS_DOC.to_string());
    }
    // An element's field, in a batch handler.
    if let Some((_, doc)) = QUEUED_FIELDS.iter().find(|(f, _)| *f == name)
        && in_batch_handler(source, start)
    {
        return Some((*doc).to_string());
    }
    // The outcome of a test's `svc.batch(…)`: `let r <- svc.batch(…)` binds `r`.
    if let Some((_, doc)) = OUTCOME_FIELDS.iter().find(|(f, _)| *f == name)
        && let Some(service) = batch_binding_service(before, receiver)
        && consumes_in_batches(&service, source, files) == Some(true)
    {
        return Some((*doc).to_string());
    }
    None
}

/// The service a local `receiver` was bound from, when `let receiver <- <service>.batch(` is the
/// nearest binding of it before the cursor.
fn batch_binding_service(before: &str, receiver: &str) -> Option<String> {
    let needle = format!("let {receiver} <- ");
    let at = before.rfind(&needle)?;
    let rest = &before[at + needle.len()..];
    let (service, tail) = rest.split_once('.')?;
    (service
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !service.is_empty()
        && tail.starts_with("batch("))
    .then(|| service.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "context ops.jobs\n\nconsumes bynk.cloudflare { Queued, BatchResult }\n\ntype Job = { id: String }\n\nservice sweep from queue(\"jobs\") {\n  delivery { deadLetter: None }\n  on batch(items: List[Queued[Job]]) -> Effect[BatchResult] by Producer {\n    BatchResult { retry: items.map((i) => i.handle) }\n  }\n}\n\nservice single from queue(\"single\") {\n  on message(job: Job) -> Effect[QueueResult] by Producer { Ack }\n}\n\nservice web from http {\n  on GET(\"/x\") () -> Effect[HttpResult[String]] by Visitor { Ok(\"x\") }\n}\n";

    fn at(text: &str, needle: &str, within: usize) -> usize {
        text.find(needle).expect("needle in text") + within
    }

    #[test]
    fn the_keyword_hovers_and_highlights_only_after_on() {
        let spans = batch_keyword_spans(SRC);
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(&SRC[spans[0].start..spans[0].end], "batch");
        let hover = describe_batch_at(SRC, at(SRC, "batch(items", 1), None).unwrap();
        assert!(
            hover.contains("whole batch") && hover.contains("batchSize"),
            "{hover}"
        );
        // An ordinary name `batch` keeps its own hover and token.
        let other = "context a.b\n\nfn f(batch: Int) -> Int { batch }\n";
        assert!(batch_keyword_spans(other).is_empty());
        assert_eq!(
            describe_batch_at(other, at(other, "batch }", 1), None),
            None
        );
    }

    #[test]
    fn batch_is_offered_after_on_only_in_a_queue_service_without_on_message() {
        let fresh = format!("{SRC}\nservice fresh from queue(\"f\") {{\n  on \n}}\n");
        assert!(offers_batch_handler(&fresh, at(&fresh, "  on \n}", 5)));
        // Not in an HTTP service, nor beside an `on message`.
        let web = SRC.replace("on GET(\"/x\")", "on ");
        assert!(!offers_batch_handler(&web, at(&web, "on  (", 3)), "http");
        let single = "service single from queue(\"s\") {\n  on message(job: Job) -> Effect[QueueResult] by Producer { Ack }\n  on \n}\n";
        assert!(
            !offers_batch_handler(single, at(single, "  on \n}", 5)),
            "message"
        );
        assert!(
            !offers_batch_handler("context a.b\n\non ", 15),
            "no service"
        );
    }

    /// The project's other file, holding the services a suite addresses.
    fn project() -> HashMap<PathBuf, String> {
        HashMap::from([(PathBuf::from("ops/jobs.bynk"), SRC.to_string())])
    }

    const CASE: &str = "suite ops.jobs {\n  case \"c\" {\n    let r <- sweep.batch([Job { id: \"a\" }])\n    expect r. == [0]\n  }\n}\n";

    #[test]
    fn the_address_completes_by_the_consumers_handler_kind() {
        let files = project();
        let labels = |prefix: &str| {
            address_candidates(prefix, CASE, Some(&files))
                .map(|v| v.into_iter().map(|c| c.label).collect::<Vec<_>>())
        };
        assert_eq!(
            labels("    let r <- sweep."),
            Some(vec!["batch".to_string()])
        );
        assert_eq!(
            labels("    let r <- single."),
            Some(vec!["message".to_string()])
        );
        assert_eq!(labels("    let r <- web."), None);
        assert_eq!(
            labels("    let r <- sweep.ba"),
            Some(vec!["batch".to_string()])
        );
        assert_eq!(labels("    let r <- order.total."), None);
    }

    #[test]
    fn the_outcome_completes_its_fields_after_a_batch_binding() {
        let files = project();
        let labels = |prefix: &str| {
            outcome_member_candidates(prefix, CASE, Some(&files))
                .map(|v| v.into_iter().map(|c| c.label).collect::<Vec<_>>())
        };
        assert_eq!(
            labels("    expect r."),
            Some(vec!["acked".into(), "retried".into(), "skipped".into()])
        );
        // And through the whole completion entry.
        let all: Vec<String> = crate::completion::complete("    expect r.", CASE, Some(&files))
            .into_iter()
            .map(|c| c.label)
            .collect();
        assert_eq!(all, vec!["acked", "retried", "skipped"], "{all:?}");
        // Not a batch binding, not a queue service's, or not a plain local.
        assert_eq!(labels("    expect n."), None);
        assert_eq!(labels("    expect r.retried."), None);
        assert_eq!(labels("    expect sweep."), None);
    }

    /// The cells answer in a case only. In a handler, a parameter named like a queue service
    /// keeps its own (typed) members, and so does a local of a case.
    #[test]
    fn the_cells_leave_a_handler_parameter_and_a_case_local_alone() {
        let handler = "context ops.jobs\n\nconsumes bynk.cloudflare { Queued, BatchResult }\n\ntype Job = { id: String }\n\nservice jobs from queue(\"jobs\") {\n  on batch(jobs: List[Queued[Job]]) -> Effect[BatchResult] by Producer {\n    BatchResult { retry: jobs.map((j) => j.handle) }\n  }\n}\n";
        // In a handler (a context file), `jobs.` is the list parameter's.
        assert!(address_candidates("    BatchResult { retry: jobs.", handler, None).is_none());
        assert!(outcome_member_candidates("    expect r.", handler, None).is_none());
        // Through the whole entry, `jobs.` is not answered as the address either.
        let all: Vec<String> = crate::completion::complete("    jobs.", handler, None)
            .into_iter()
            .map(|c| c.label)
            .collect();
        assert!(!all.contains(&"batch".to_string()), "{all:?}");
        // In a case, a local named like the service is a value.
        let suite = "suite ops.jobs {\n  case \"c\" {\n    let jobs = [Job { id: \"a\" }]\n    expect jobs.\n  }\n}\n";
        let files = project();
        assert!(address_candidates("    expect jobs.", suite, Some(&files)).is_none());
        // And the same name as the service, unbound, is still the address.
        let plain = "suite ops.jobs {\n  case \"c\" {\n    let r <- sweep.\n  }\n}\n";
        assert!(address_candidates("    let r <- sweep.", plain, Some(&files)).is_some());
    }

    #[test]
    fn the_consumes_list_offers_the_batch_types() {
        let labels: Vec<String> = crate::completion::complete(
            "consumes bynk.cloudflare { ",
            "context ops.jobs\n\nconsumes bynk.cloudflare { \n",
            None,
        )
        .into_iter()
        .map(|c| c.label)
        .collect();
        for name in ["Queued", "BatchResult", "Handle", "BatchOutcome"] {
            assert!(labels.contains(&name.to_string()), "{name}: {labels:?}");
        }
    }

    #[test]
    fn signature_help_resolves_the_address_label() {
        assert_eq!(
            crate::signature_help::resolve_label("sweep.batch", SRC, None).as_deref(),
            Some("sweep.batch(messages: List[Job], deliveries: List[QueueDelivery]?)")
        );
        // `message` is the other consumer's address; `batch` is not an `on message` one's.
        assert_eq!(
            crate::signature_help::resolve_label("single.batch", SRC, None),
            None
        );
        assert!(
            crate::signature_help::resolve_label("single.message", SRC, None)
                .is_some_and(|l| l.starts_with("single.message("))
        );
    }

    #[test]
    fn the_address_has_a_signature_with_the_optional_deliveries() {
        assert_eq!(
            batch_address_label("sweep", SRC, None).as_deref(),
            Some("sweep.batch(messages: List[Job], deliveries: List[QueueDelivery]?)")
        );
        assert_eq!(batch_address_label("single", SRC, None), None);
        assert_eq!(batch_address_label("web", SRC, None), None);
    }

    #[test]
    fn the_names_of_the_surface_hover_in_their_own_shapes() {
        let suite = "suite ops.jobs {\n  case \"c\" {\n    let r <- sweep.batch([Job { id: \"a\" }])\n    expect r.retried == [0]\n  }\n}\n";
        let both = format!("{SRC}\n{suite}");
        // The element's fields, in the handler only.
        let handle = describe_batch_at(&both, at(&both, "i.handle", 3), None).unwrap();
        assert!(handle.contains("handle: Handle"), "{handle}");
        // `retry` of a `BatchResult` literal.
        let retry = describe_batch_at(&both, at(&both, "retry:", 1), None).unwrap();
        assert!(retry.contains("retry: List[Handle]"), "{retry}");
        // The test address and the outcome's field.
        let address = describe_batch_at(&both, at(&both, "sweep.batch", 8), None).unwrap();
        assert!(address.contains("BatchOutcome"), "{address}");
        let retried = describe_batch_at(&both, at(&both, "r.retried", 3), None).unwrap();
        assert!(retried.contains("positions"), "{retried}");
        // The same words elsewhere are not this surface's.
        let plain = "context a.b\n\ntype Note = { message: String, handle: String }\n\nfn f(n: Note) -> String { n.message }\n";
        assert_eq!(
            describe_batch_at(plain, at(plain, "n.message", 3), None),
            None
        );
        let suite_other = "suite ops.jobs {\n  case \"c\" {\n    let r = Counts { retried: 1 }\n    expect r.retried == 1\n  }\n}\n";
        assert_eq!(
            describe_batch_at(suite_other, at(suite_other, "r.retried", 3), None),
            None
        );
    }
}
