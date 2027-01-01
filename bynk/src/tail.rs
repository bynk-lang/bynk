//! `bynk tail` (#2546): a deployed Worker's logs, with the stack frames that
//! name generated TypeScript rewritten to the `.bynk` line they came from.
//!
//! The second slice of ADR 0622. `wrangler tail` does the streaming; the
//! driver compiles the project (nothing is deployed or provisioned) so the
//! emitter's source maps are on disk, and pipes the tail through the same
//! `Rewriter` `bynk dev` uses. Frames that name the
//! deployed bundle rather than a module, or a module the build has no map for,
//! pass through unchanged. Wrangler's pretty printer may print an uncaught
//! exception's name and message without its stack, in which case the frames
//! that can be mapped are those a handler's own `console.*` output carries.

use bynk_driver::emsg;
use std::path::Path;
use std::process::{ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::dev::forward_lines;
use crate::logs::{Classifier, Rewriter};
use crate::probe::{self, DetectOpts, Provenance, Toolbox};
use crate::workers;

/// Parsed `bynk tail` flags.
#[derive(Debug, Clone, Default)]
pub struct TailOptions {
    /// `--context NAME[,NAME…]` (#5048); empty when the project has a single context.
    pub context: Vec<String>,
    /// `--all` (#5048): every context's Worker.
    pub all: bool,
    /// `--env NAME` (default `"default"`): the `bynk deploy --env` environment.
    pub environment: String,
    /// Whether stdout is human text or one structured event per line.
    pub format: TailFormat,
    /// #5050: which events are written, and whether with their free text.
    pub shape: TailShape,
    /// Arguments after `--`, forwarded to `wrangler tail`.
    pub wrangler_args: Vec<String>,
}

/// #5050: `--events` and `--omit-text`.
#[derive(Debug, Clone, Default)]
pub struct TailShape {
    /// The kinds to write; empty writes all. `tail_started` is always written.
    pub events: Vec<TailEventKind>,
    /// Write no free text.
    pub omit_text: bool,
}

impl TailShape {
    /// `--events` and `--omit-text` shape the JSON events, so they need `--format json`.
    pub fn check(&self, format: TailFormat) -> Result<(), String> {
        if format == TailFormat::Human && (!self.events.is_empty() || self.omit_text) {
            return Err(
                "`--events` and `--omit-text` shape the JSON events: add `--format json`".into(),
            );
        }
        Ok(())
    }
}

/// #5050: an event kind `--events` chooses between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailEventKind {
    Log,
    Exception,
    Request,
    TailInfo,
    /// #5392: one per invocation Wrangler reports.
    Invocation,
}

/// A request's fault as `bynk tail` writes it: [`crate::trace::TraceFault`] whose `message` can be
/// left out by `--omit-text` (the serialisation is the same when present).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TailFault {
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    frames: Vec<String>,
}

/// `bynk tail --format` output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TailFormat {
    #[default]
    Human,
    Json,
}

/// #5049: whether this run's own build is the build of the last deploy recorded in the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mapping {
    /// The recorded build identity is this build's: the frames map through the same sources.
    Same,
    /// The lock records another build: the checkout is not what that deploy was built from.
    Differs,
    /// The lock, or this build, has no identity to compare: nothing is claimed.
    Unknown,
}

impl Mapping {
    /// The comparison of the lock's recorded build identity with this run's own.
    fn of(recorded: Option<&str>, own: Option<&str>) -> Mapping {
        match (recorded, own) {
            (Some(recorded), Some(own)) if recorded == own => Mapping::Same,
            (Some(_), Some(_)) => Mapping::Differs,
            _ => Mapping::Unknown,
        }
    }
}

/// What `bynk.deploy.lock` records of a Worker's last deploy, as `tail_started` reports it.
#[derive(Debug, Clone, PartialEq)]
struct Recorded {
    mapping: Mapping,
    trace_sample: Option<f64>,
}

impl Recorded {
    /// `recorded`: the lock's build identity and sampling rate (parts per million) for the Worker;
    /// `own`: the identity of the build this run maps through.
    fn of(recorded: (Option<String>, Option<u32>), own: Option<&str>) -> Recorded {
        Recorded {
            mapping: Mapping::of(recorded.0.as_deref(), own),
            trace_sample: recorded
                .1
                .map(|ppm| f64::from(ppm) / f64::from(bynk_project::trace_sample::ALWAYS)),
        }
    }
}

/// A line-delimited `bynk tail --format json` event.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum TailEvent {
    /// The tail started. Filter flags passed through to Wrangler are reported.
    TailStarted {
        worker: String,
        context: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        sampling_rate: Option<f64>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        status: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        method: Vec<String>,
        /// #5047: the `--env` value the tail was asked for.
        environment: String,
        /// #5047: the deployed script name passed to `wrangler tail`.
        script: String,
        /// #5047: the Cloudflare account, only when it is known without reading a credential:
        /// the `CLOUDFLARE_ACCOUNT_ID` environment variable, when set. Wrangler otherwise
        /// resolves the account from its own login, which `bynk tail` does not read.
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<String>,
        /// #5049: whether the frames this run maps are read from a build of the same sources as
        /// the last deploy `bynk.deploy.lock` records for this Worker and environment.
        mapping: Mapping,
        /// #5052: the sampling rate that last recorded deploy built the Worker with, as the
        /// fraction of requests it records (`0.01` is 1%); absent when it records none or the
        /// lock does not say.
        #[serde(skip_serializing_if = "Option::is_none")]
        trace_sample: Option<f64>,
    },
    /// #5048: a Worker's `wrangler tail` ended, in a run that tails several Workers (a run of one
    /// ends with the process, as it always did). `code` is wrangler's exit code.
    TailEnded { worker: String, code: u8 },
    /// One Worker log line.
    Log {
        worker: String,
        context: String,
        outcome: Option<String>,
        method: Option<String>,
        route: Option<String>,
        status: Option<u16>,
        level: crate::logs::LogLevel,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// #5045: when the line was logged, epoch milliseconds: the entry's own `timestamp`,
        /// else the message's `eventTimestamp`; `null` when Wrangler gave neither.
        at: Option<i64>,
        /// #5049: the deployed version that produced it (`scriptVersion.id`), when Wrangler
        /// reports one; absent otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        version: Option<String>,
    },
    /// #3790: one request a deployed Worker recorded a trace for (`trace_sample`), in the shape
    /// of `bynk dev --trace-events`'s `request` event plus `at`, which dev's has not: steps carry no argument values, the
    /// `route` is `<METHOD> <declared pattern>` (never the raw path) and the fault's frames are
    /// mapped to `.bynk` locations.
    Request {
        /// The Worker's directory name. Kept as it is for existing readers; read `worker` and
        /// `member_context` instead (#5051).
        context: String,
        /// #5051: the Worker's directory name (the same value as `context`), as `log` and
        /// `exception` events name it.
        worker: String,
        /// #5051: the dotted context of the member that served the request, from the trace line
        /// (so a Worker group says which member), else the context the run resolved.
        member_context: String,
        id: String,
        parent: Option<String>,
        route: String,
        status: u16,
        duration_ms: f64,
        steps: Vec<crate::trace::TraceStep>,
        truncated: bool,
        fault: Option<TailFault>,
        /// #5045: epoch milliseconds: the `timestamp` of the log line that carried the trace,
        /// else the message's `eventTimestamp`; `null` when Wrangler gave neither.
        at: Option<i64>,
        /// #5049: the deployed version that produced it (`scriptVersion.id`), when Wrangler
        /// reports one; absent otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        version: Option<String>,
    },
    /// #5046: a tail-info message Wrangler sent about the tail itself, passed through: `overload`
    /// when Cloudflare starts dropping messages (so counts from then on are lower bounds),
    /// `overload-stop` when it stops, or any type a later Wrangler adds.
    TailInfo {
        /// The `event.type` as Wrangler gave it.
        #[serde(rename = "type")]
        kind: String,
        /// The Worker whose tail sent it, so that an `overload` in a run of several Workers says
        /// which one's counts are lower bounds.
        worker: String,
        /// The `event.message`, when Wrangler gave one. Not written under `--omit-text`, nor
        /// when Wrangler gave none (so the key is absent, not `null`): `type` is what to read.
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        /// The message's `eventTimestamp`, epoch milliseconds; `null` when absent.
        at: Option<i64>,
    },
    /// #5392: one invocation Wrangler reported (a request, a queue batch, a cron firing), written
    /// for every one whether or not it logged or threw, so that counting requests per `version`
    /// does not depend on whether a handler logged. Its `log` and `exception` events follow it.
    Invocation {
        worker: String,
        context: String,
        outcome: Option<String>,
        method: Option<String>,
        route: Option<String>,
        status: Option<u16>,
        /// The message's `eventTimestamp`, epoch milliseconds; `null` when absent.
        at: Option<i64>,
        /// #5049: the deployed version that served it (`scriptVersion.id`), when Wrangler
        /// reports one; absent otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        version: Option<String>,
    },
    /// One uncaught or reported exception.
    Exception {
        worker: String,
        context: String,
        outcome: Option<String>,
        method: Option<String>,
        route: Option<String>,
        status: Option<u16>,
        name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        frames: Vec<String>,
        /// #5045: when it was thrown, epoch milliseconds: the exception's own `timestamp`, else
        /// the message's `eventTimestamp`; `null` when Wrangler gave neither.
        at: Option<i64>,
        /// #5049: the deployed version that produced it (`scriptVersion.id`), when Wrangler
        /// reports one; absent otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        version: Option<String>,
    },
}

/// A stack frame line (V8's `at …`), as opposed to a further line of the error's message: a stack
/// repeats the whole multi-line message before its first frame, and `--omit-text` keeps no part of it.
fn is_frame(line: &str) -> bool {
    line.trim_start().starts_with("at ")
}

/// An error's name (`Error`, `TypeError`, `my.pkg.Error`), not free text.
fn is_error_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.'))
}

impl TailEvent {
    /// #5050: this event as `opts` lets it be written: `None` when `--events` leaves its kind
    /// out, else with `--omit-text`'s free text removed. `tail_started` is always written.
    fn shaped(mut self, opts: &TailShape) -> Option<TailEvent> {
        let kind = match &self {
            TailEvent::Log { .. } => Some(TailEventKind::Log),
            TailEvent::Exception { .. } => Some(TailEventKind::Exception),
            TailEvent::Request { .. } => Some(TailEventKind::Request),
            TailEvent::TailInfo { .. } => Some(TailEventKind::TailInfo),
            TailEvent::Invocation { .. } => Some(TailEventKind::Invocation),
            TailEvent::TailStarted { .. } | TailEvent::TailEnded { .. } => None,
        };
        if kind.is_some_and(|k| !opts.events.is_empty() && !opts.events.contains(&k)) {
            return None;
        }
        if opts.omit_text {
            match &mut self {
                TailEvent::Log { text, .. } => *text = None,
                TailEvent::TailInfo { message, .. } => *message = None,
                TailEvent::Exception {
                    name,
                    message,
                    frames,
                    ..
                } => {
                    *message = None;
                    // The name may have been cut from the text before its first `: `; keep it
                    // only when it looks like an error name, never a sentence.
                    if name.as_deref().is_some_and(|n| !is_error_name(n)) {
                        *name = None;
                    }
                    frames.retain(|f| is_frame(f));
                }
                TailEvent::Request {
                    fault: Some(fault), ..
                } => {
                    fault.message = None;
                    fault.frames.retain(|f| is_frame(f));
                }
                TailEvent::TailStarted { .. }
                | TailEvent::TailEnded { .. }
                | TailEvent::Request { .. }
                | TailEvent::Invocation { .. } => {}
            }
        }
        Some(self)
    }
}

/// A Wrangler timestamp (epoch milliseconds, a JSON number) as an integer.
fn epoch_ms(value: Option<&serde_json::Value>) -> Option<i64> {
    let value = value?;
    value
        .as_i64()
        .or_else(|| value.as_f64().filter(|f| f.is_finite()).map(|f| f as i64))
}

/// The Workers to tail: the requested contexts (`--context a,b`), every one built (`--all`), or the
/// only one built. Several Workers need `--format json`, whose events say which Worker each is from.
fn pick_workers(
    available: &[String],
    requested: &[String],
    all: bool,
    format: TailFormat,
) -> Result<Vec<String>, String> {
    let chosen = if all {
        workers::select_contexts(available, &[])
    } else {
        workers::select_contexts(available, requested)
    }
    .map_err(|e| e.to_string())?;
    if !all && requested.is_empty() && chosen.len() > 1 {
        return Err(format!(
            "this project has several contexts — pick with `--context NAME[,NAME]` or tail them all with `--all` (available: {})",
            available.join(", ")
        ));
    }
    if chosen.len() > 1 && format == TailFormat::Human {
        return Err(
            "tailing several Workers needs `--format json`: human output would interleave them"
                .into(),
        );
    }
    Ok(chosen)
}

/// The arguments after `wrangler tail`: the Worker, then the caller's own.
/// Wrangler defaults `--format` to `json` when stdout is not a terminal, and
/// ours is a pipe, so one JSON object per event would pass through with its
/// stack on a single escaped line, never matching a frame. `pretty` is asked
/// for unless the caller chose a format.
fn tail_args(deployed: &str, format: TailFormat, extra: &[String]) -> Vec<String> {
    let mut args = vec![deployed.to_string()];
    args.extend(extra.iter().cloned());
    if !extra
        .iter()
        .any(|a| a == "--format" || a.starts_with("--format="))
    {
        args.extend([
            "--format".into(),
            match format {
                TailFormat::Human => "pretty",
                TailFormat::Json => "json",
            }
            .into(),
        ]);
    }
    args
}

/// The `tail_started` event for a tail of `deployed`. `account_id` is `CLOUDFLARE_ACCOUNT_ID`,
/// passed in so it is tested without the process environment; an empty one counts as unset.
fn tail_started(
    worker: &str,
    context: &str,
    deployed: &str,
    opts: &TailOptions,
    (account_id, recorded): (Option<&str>, &Recorded),
) -> TailEvent {
    TailEvent::TailStarted {
        worker: worker.to_string(),
        context: context.to_string(),
        sampling_rate: passthrough_sampling_rate(&opts.wrangler_args),
        status: passthrough_values(&opts.wrangler_args, "--status"),
        method: passthrough_values(&opts.wrangler_args, "--method"),
        environment: opts.environment.clone(),
        script: deployed.to_string(),
        account: account_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
        mapping: recorded.mapping,
        trace_sample: recorded.trace_sample,
    }
}

fn tail_event_line(event: &TailEvent) -> String {
    serde_json::to_string(event).expect("a tail event serialises")
}

fn emit_tail_event(event: &TailEvent) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", tail_event_line(event));
    let _ = out.flush();
}

fn passthrough_values(args: &[String], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            if let Some(value) = args.get(i + 1) {
                out.push(value.clone());
                i += 1;
            }
        } else if let Some(value) = args[i].strip_prefix(&format!("{name}=")) {
            out.push(value.to_string());
        }
        i += 1;
    }
    out
}

fn passthrough_sampling_rate(args: &[String]) -> Option<f64> {
    args.iter().enumerate().find_map(|(i, arg)| {
        if arg == "--sampling-rate" {
            args.get(i + 1).and_then(|v| v.parse().ok())
        } else {
            arg.strip_prefix("--sampling-rate=")
                .and_then(|v| v.parse().ok())
        }
    })
}

fn resolved_context(
    worker: &str,
    opts_context: Option<&str>,
    build_dir: &std::path::Path,
) -> String {
    if let Some(context) = opts_context {
        return context.replace('-', ".");
    }
    let members = crate::dev_inspect::inspect_members(&build_dir.join("workers").join(worker));
    if let [only] = members.as_slice() {
        only.context.clone()
    } else {
        worker.replace('-', ".")
    }
}

/// The `from http` routes the project declares, as `(METHOD, pattern)` (`/orders/:id`,
/// `/files/*key`): what a request's path is reported as, so an id never reaches the output.
#[derive(Debug, Clone, Default)]
pub(crate) struct RouteShapes(Vec<(String, String)>);

/// What a request that matches no declared route is reported as (never its raw path).
const UNMATCHED_ROUTE: &str = "(unmatched)";

impl RouteShapes {
    /// The routes of the project at `root`, read from the same analysis `bynk openapi` uses
    /// (keys are `<context> <service> <METHOD> <path>`).
    pub(crate) fn of_project(root: &Path) -> Self {
        Self::from_keys(
            crate::openapi::declared_statuses(root)
                .keys()
                .map(String::as_str),
        )
    }

    fn from_keys<'k>(keys: impl Iterator<Item = &'k str>) -> Self {
        let mut routes: Vec<(String, String)> = keys
            .filter_map(|key| {
                let mut words = key.rsplitn(3, ' ');
                let path = words.next()?;
                let method = words.next()?;
                Some((method.to_string(), path.to_string()))
            })
            .collect();
        routes.sort();
        routes.dedup();
        RouteShapes(routes)
    }

    /// The declared pattern `method` `path` matches, the most specific when several do (static
    /// segments before `:param` before `*rest`), else [`UNMATCHED_ROUTE`].
    fn shape(&self, method: &str, path: &str) -> String {
        let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let mut best: Option<(Vec<u8>, &str)> = None;
        for (m, pattern) in &self.0 {
            if !m.eq_ignore_ascii_case(method) {
                continue;
            }
            let Some(rank) = match_rank(pattern, &segments) else {
                continue;
            };
            if best.as_ref().is_none_or(|(r, _)| rank > *r) {
                best = Some((rank, pattern));
            }
        }
        best.map_or_else(|| UNMATCHED_ROUTE.to_string(), |(_, p)| p.to_string())
    }
}

/// Whether `pattern` matches `segments`; the rank orders matches (a static segment 2, a `:param`
/// 1, a `*rest` 0, compared segment by segment).
fn match_rank(pattern: &str, segments: &[&str]) -> Option<Vec<u8>> {
    let mut rank = Vec::new();
    let mut rest = segments.iter();
    for pat in pattern.trim_start_matches('/').split('/') {
        if pat.starts_with('*') {
            rank.push(0);
            return Some(rank);
        }
        let seg = rest.next()?;
        if pat.starts_with(':') {
            rank.push(1);
        } else if pat == *seg {
            rank.push(2);
        } else {
            return None;
        }
    }
    rest.next().is_none().then_some(rank)
}

fn request_parts(
    raw: &serde_json::Value,
    routes: &RouteShapes,
) -> (Option<String>, Option<String>, Option<u16>) {
    let event = raw.get("event");
    let request = event
        .and_then(|e| e.get("request"))
        .or_else(|| raw.get("request"));
    let method = request
        .and_then(|r| r.get("method"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let url = request.and_then(|r| r.get("url")).and_then(|v| v.as_str());
    let path = url.map(|url| {
        let rest = url
            .split_once("://")
            .map_or(url, |(_, rest)| rest)
            .split_once('/')
            .map_or("/", |(_, rest)| {
                rest.split_once('?').map_or(rest, |(path, _)| path)
            });
        format!("/{rest}")
    });
    let route = match (&method, path) {
        (Some(method), Some(path)) => Some(routes.shape(method, &path)),
        _ => None,
    };
    let status = raw
        .get("status")
        .and_then(|v| v.as_u64())
        .or_else(|| {
            raw.get("event")
                .and_then(|e| e.get("response"))
                .and_then(|r| r.get("status"))
                .and_then(|v| v.as_u64())
        })
        .and_then(|v| u16::try_from(v).ok());
    (method, route, status)
}

/// A trace's `<METHOD> <path>` with the path as the declared route it matches (never the raw
/// path, which can carry an id), or [`UNMATCHED_ROUTE`].
fn trace_route(route: &str, routes: &RouteShapes) -> String {
    let (method, path) = route.split_once(' ').unwrap_or(("", route));
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    // An internal call's path names the service it calls (`/_bynk/call/<service>`), not an id,
    // so it is reported as it is: a joined callee says which service it served.
    if path.starts_with("/_bynk/call/") {
        return format!("{method} {path}");
    }
    format!("{method} {}", routes.shape(method, path))
}

fn trace_context(text: &str) -> Option<String> {
    let at = text.find("__bynk_trace:")?;
    let raw = text.get(at + "__bynk_trace:".len()..)?.trim();
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()?
        .get("context")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn message_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(items) => {
            items.iter().map(message_text).collect::<Vec<_>>().join(" ")
        }
        serde_json::Value::Object(_) => serde_json::to_string(value).unwrap_or_default(),
        other @ (serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)) => other.as_str().unwrap_or(&other.to_string()).to_string(),
    }
}

/// #4781: `wrangler tail --format json` writes each message with `JSON.stringify(data, null, 4)`:
/// one value across many lines, not one per line. This reads a stream of concatenated JSON values,
/// pretty-printed or compact, from chunks of any size: a value split across reads waits for the
/// rest of it, and what cannot be parsed is returned as a message, never dropped silently.
#[derive(Debug, Default)]
struct TailStream {
    buf: Vec<u8>,
    /// Skipping unreadable output until a value parses again, so one bad run is one report.
    skipping: bool,
}

impl TailStream {
    /// Feed `chunk`; every value now complete, or the report of output that is not JSON.
    fn push(&mut self, chunk: &[u8]) -> Vec<Result<serde_json::Value, String>> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        loop {
            if self.skipping && !self.resync() {
                return out;
            }
            let start = self
                .buf
                .iter()
                .position(|b| !b.is_ascii_whitespace())
                .unwrap_or(self.buf.len());
            self.buf.drain(..start);
            if self.buf.is_empty() {
                return out;
            }
            let mut values =
                serde_json::Deserializer::from_slice(&self.buf).into_iter::<serde_json::Value>();
            match values.next() {
                Some(Ok(value)) => {
                    let used = values.byte_offset();
                    self.buf.drain(..used);
                    self.skipping = false;
                    out.push(Ok(value));
                }
                // The rest of the value has not arrived.
                Some(Err(e)) if e.is_eof() => return out,
                Some(Err(e)) => {
                    // Drop the line it failed on; `resync` then finds where the next message
                    // starts, so the rest of a broken pretty-printed message is not read as
                    // values of its own.
                    let end = self
                        .buf
                        .iter()
                        .position(|b| *b == b'\n')
                        .map_or(self.buf.len(), |at| at + 1);
                    let skipped: Vec<u8> = self.buf.drain(..end).collect();
                    if !self.skipping {
                        out.push(Err(format!("{e}, skipping `{}`", shown(&skipped))));
                    }
                    self.skipping = true;
                }
                None => return out,
            }
        }
    }

    /// While skipping: drop everything before the next line that starts with `{` (where wrangler
    /// starts a message, pretty-printed or compact). `false` when there is none yet, keeping only
    /// the last, unfinished line, which may be that start.
    fn resync(&mut self) -> bool {
        let at = (0..self.buf.len())
            .find(|&i| self.buf[i] == b'{' && (i == 0 || self.buf[i - 1] == b'\n'));
        match at {
            Some(i) => {
                self.buf.drain(..i);
                true
            }
            None => {
                let keep = self
                    .buf
                    .iter()
                    .rposition(|b| *b == b'\n')
                    .map_or(0, |i| i + 1);
                self.buf.drain(..keep);
                false
            }
        }
    }

    /// The input ended: what is left is a value that never completed, as a report, or `None`.
    fn finish(self) -> Option<String> {
        let left = shown(&self.buf);
        (!left.is_empty()).then(|| format!("the output ended inside a value, dropping `{left}`"))
    }
}

/// `bytes` as one trimmed line of at most 80 characters, for a report.
fn shown(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim()
        .chars()
        .take(80)
        .collect()
}

fn parse_tail_json(
    raw: &serde_json::Value,
    worker: &str,
    fallback_context: &str,
    rewriter: &Rewriter,
    routes: &RouteShapes,
) -> Vec<TailEvent> {
    let outcome = raw
        .get("outcome")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let (method, route, status) = request_parts(raw, routes);
    let event_time = epoch_ms(raw.get("eventTimestamp"));
    // #5049: the deployed version, when the message carries one (`scriptVersion.id`). Nothing in
    // Wrangler's own printing reads it, so a message without it is the ordinary case.
    let version = raw
        .get("scriptVersion")
        .and_then(|v| v.get("id"))
        .and_then(|v| v.as_str())
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let mut events = Vec::new();

    // #5392: one `invocation` for every invocation Wrangler reports, whether or not it logged or
    // threw: a count of requests per `version` must not depend on whether a handler logged. A
    // tail-info message is about the tail, not an invocation.
    let is_tail_info = raw
        .get("event")
        .and_then(|e| e.get("type"))
        .and_then(|v| v.as_str())
        .is_some();
    if raw.get("outcome").is_some() && !is_tail_info {
        events.push(TailEvent::Invocation {
            worker: worker.to_string(),
            context: fallback_context.to_string(),
            outcome: outcome.clone(),
            method: method.clone(),
            route: route.clone(),
            status,
            at: event_time,
            version: version.clone(),
        });
    }

    // #5046: a tail-info message (`{"type": "overload", "message": ...}`) is about the tail, not a
    // request: it has no logs or exceptions, and says where Cloudflare dropped messages.
    if let Some(kind) = raw
        .get("event")
        .and_then(|e| e.get("type"))
        .and_then(|v| v.as_str())
    {
        events.push(TailEvent::TailInfo {
            kind: kind.to_string(),
            worker: worker.to_string(),
            message: raw
                .get("event")
                .and_then(|e| e.get("message"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
            at: event_time,
        });
    }

    if let Some(logs) = raw.get("logs").and_then(|v| v.as_array()) {
        for log in logs {
            let text = log
                .get("message")
                .map(message_text)
                .unwrap_or_else(|| message_text(log));
            // #3790: a sampled request's trace line is its `request` event, not a log line.
            if let Some(trace) = crate::trace::parse(&text) {
                let fault = trace
                    .fault
                    .as_deref()
                    .map(|stack| crate::trace::fault(stack, |l| rewriter.rewrite(worker, l)))
                    .map(|f| TailFault {
                        message: Some(f.message),
                        frames: f.frames,
                    });
                events.push(TailEvent::Request {
                    context: worker.to_string(),
                    worker: worker.to_string(),
                    member_context: trace
                        .context
                        .unwrap_or_else(|| fallback_context.to_string()),
                    id: trace.id,
                    parent: trace.parent,
                    route: trace_route(&trace.route, routes),
                    status: trace.status,
                    duration_ms: trace.duration_ms,
                    steps: trace.steps,
                    truncated: trace.truncated,
                    fault,
                    at: epoch_ms(log.get("timestamp")).or(event_time),
                    version: version.clone(),
                });
                continue;
            }
            let level = match log.get("level").and_then(|v| v.as_str()).unwrap_or("log") {
                "warn" | "warning" => crate::logs::LogLevel::Warn,
                "error" => crate::logs::LogLevel::Error,
                _ => crate::logs::LogLevel::Info,
            };
            let context = trace_context(&text).unwrap_or_else(|| fallback_context.to_string());
            events.push(TailEvent::Log {
                worker: worker.to_string(),
                context,
                outcome: outcome.clone(),
                method: method.clone(),
                route: route.clone(),
                status,
                level,
                text: Some(text),
                at: epoch_ms(log.get("timestamp")).or(event_time),
                version: version.clone(),
            });
        }
    }

    if let Some(exceptions) = raw.get("exceptions").and_then(|v| v.as_array()) {
        for exception in exceptions {
            let text = if let Some(stack) = exception.get("stack").and_then(|v| v.as_str()) {
                stack.to_string()
            } else if let Some(text) = exception.get("text").and_then(|v| v.as_str()) {
                text.to_string()
            } else if let Some(message) = exception.get("message").and_then(|v| v.as_str()) {
                message.to_string()
            } else {
                message_text(exception)
            };
            let mut lines = text.lines().peekable();
            let named = exception
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            // #5185: the Workers tail's `stack` can be frames only, with no `Name: message`
            // header line. Its first line is then a frame, not the error's text: the name and
            // message are the exception's own (`name`, `message`), and every line is a frame.
            let (name, message) = if lines.peek().is_some_and(|line| is_frame(line)) {
                let message = exception
                    .get("message")
                    .and_then(|v| v.as_str())
                    .or_else(|| exception.get("text").and_then(|v| v.as_str()));
                (named.clone(), message.map(str::to_string))
            } else {
                let headline = lines.next().unwrap_or("").to_string();
                headline.split_once(": ").map_or(
                    (named.clone(), Some(headline.clone())),
                    |(name, message)| {
                        (
                            named.clone().or_else(|| Some(name.to_string())),
                            Some(message.to_string()),
                        )
                    },
                )
            };
            let frames = lines
                .map(|line| rewriter.rewrite(worker, line).trim().to_string())
                .collect();
            let context = trace_context(&text).unwrap_or_else(|| fallback_context.to_string());
            events.push(TailEvent::Exception {
                worker: worker.to_string(),
                context,
                outcome: outcome.clone(),
                method: method.clone(),
                route: route.clone(),
                status,
                name,
                message,
                frames,
                at: epoch_ms(exception.get("timestamp")).or(event_time),
                version: version.clone(),
            });
        }
    }
    events
}

/// Compile, resolve the Worker's deployed name, and stream `wrangler tail`.
/// Returns wrangler's exit code.
pub fn run(tb: &dyn Toolbox, project_root: &Path, opts: &TailOptions) -> ExitCode {
    let probe = probe::detect(
        tb,
        "wrangler",
        DetectOpts {
            project_root: Some(project_root),
            allow_npx: true,
            manager: Some(bynk_driver::npm_install::manager_in(project_root, tb)),
        },
    );
    if matches!(probe.provenance, Provenance::Missing) {
        emsg!("bynk: error: wrangler not found (run `bynk doctor --only deploy`)");
        return ExitCode::FAILURE;
    }

    // #5084: this run's own directory, removed when `run` returns (a stop signal returns too).
    let run_dir = match crate::tail_dir::RunDir::create(project_root) {
        Ok(d) => d,
        Err(e) => {
            emsg!("bynk: error: could not prepare build directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    let build_dir = run_dir.path().to_path_buf();
    if let Err(e) = workers::prepare_build_dir(project_root, &build_dir, &[]) {
        emsg!("bynk: error: could not prepare build directory: {e}");
        return ExitCode::FAILURE;
    }
    // `schema_registry` off: tailing must not touch `bynk.schema.lock`.
    if !workers::compile_for_tail(project_root, &build_dir, false) {
        return ExitCode::FAILURE;
    }
    let workers_dir = build_dir.join("workers");
    let available = workers::discover_workers(&workers_dir);
    let chosen = match pick_workers(&available, &opts.context, opts.all, opts.format) {
        Ok(w) => w,
        Err(e) => {
            emsg!("bynk: error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let several = chosen.len() > 1;
    // A lone `--context` names the Worker's context as the caller spelt it; several name their own.
    let requested_one = match opts.context.as_slice() {
        [one] if !opts.all => Some(one.as_str()),
        _ => None,
    };

    let rewriter = Arc::new(Rewriter::new_for_project(&build_dir, project_root));
    // Only the JSON output reports routes, so only it pays for the analysis.
    let routes = Arc::new(if opts.format == TailFormat::Json {
        RouteShapes::of_project(project_root)
    } else {
        RouteShapes::default()
    });
    let classifier = Arc::new(Mutex::new(Classifier::default()));
    let shared = Shared {
        rewriter,
        routes,
        classifier,
        label_stderr: several,
    };
    crate::stop::install();

    let mut running: Vec<(String, TailProcess)> = Vec::new();
    let mut pumps = Vec::new();
    for worker in &chosen {
        let deployed = crate::deploy::deployed_worker_name(&opts.environment, worker);
        let Some(mut cmd) = crate::cloudflare::spawn_command(&probe.provenance, "tail") else {
            emsg!("bynk: error: wrangler not found (run `bynk doctor --only deploy`)");
            stop_all(&mut running);
            return ExitCode::FAILURE;
        };
        cmd.current_dir(workers_dir.join(worker))
            .args(tail_args(&deployed, opts.format, &opts.wrangler_args))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Piped, wrangler can't see our terminal: it colours as `--color` says.
        bynk_driver::colour::apply_to_child(&mut cmd, true);
        let mut child = match spawn_tail_child(&mut cmd) {
            Ok(c) => c,
            Err(e) => {
                emsg!("bynk: error: could not run wrangler tail: {e}");
                stop_all(&mut running);
                return ExitCode::FAILURE;
            }
        };
        emsg!(
            "bynk tail: tailing `{deployed}` (frames are mapped to .bynk where the build has a map)."
        );
        let context = resolved_context(worker, requested_one, &build_dir);
        if opts.format == TailFormat::Json {
            let recorded = Recorded::of(
                crate::deploy::recorded_build(project_root, &opts.environment, worker),
                crate::build_id::of_worker(&workers_dir.join(worker), project_root).as_deref(),
            );
            emit_tail_event(&tail_started(
                worker,
                &context,
                &deployed,
                opts,
                (
                    std::env::var("CLOUDFLARE_ACCOUNT_ID").ok().as_deref(),
                    &recorded,
                ),
            ));
        }
        pumps.extend(start_pumps(&mut child, worker, &context, opts, &shared));
        running.push((worker.clone(), child));
    }

    let code = supervise(
        running,
        || crate::stop::received().map(crate::stop::exit_byte),
        || std::thread::sleep(Duration::from_millis(100)),
        |worker, code| {
            if several && opts.format == TailFormat::Json {
                emit_tail_event(&TailEvent::TailEnded {
                    worker: worker.to_string(),
                    code,
                });
            }
        },
    );
    // Bounded drain, as `dev`: the last lines usually say why it ended.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < deadline && !pumps.iter().all(|p| p.is_finished()) {
        std::thread::sleep(Duration::from_millis(10));
    }
    ExitCode::from(code)
}

/// One running `wrangler tail`, and what ties its lifetime to `bynk tail`'s. It derefs to the
/// [`std::process::Child`], whose pipes the pumps read and which a caller may wait on.
pub struct TailProcess {
    child: std::process::Child,
    /// #5207, Windows: the job object that holds the child's whole process tree and ends it when
    /// `bynk tail` ends, however it ends. `wrangler` there is a `.cmd` shim, so the child is
    /// `cmd.exe` and the `wrangler tail` is several processes below it. `None` when the child
    /// could not be put in a job; it is then stopped with `Child::kill` alone, which leaves its
    /// descendants running.
    #[cfg(windows)]
    job: Option<crate::job::Job>,
}

impl std::ops::Deref for TailProcess {
    type Target = std::process::Child;
    fn deref(&self) -> &std::process::Child {
        &self.child
    }
}

impl std::ops::DerefMut for TailProcess {
    fn deref_mut(&mut self) -> &mut std::process::Child {
        &mut self.child
    }
}

/// Start one `wrangler tail`. #5186: it must not outlive `bynk tail`, because each one holds one
/// of Cloudflare's live-log slots until it ends; `die_with_parent` makes it end with `bynk tail`
/// (on Windows, #5207, the job object the [`TailProcess`] owns does).
pub fn spawn_tail_child(cmd: &mut std::process::Command) -> std::io::Result<TailProcess> {
    die_with_parent(cmd);
    let child = cmd.spawn()?;
    #[cfg(windows)]
    {
        // As `bynk dev` does (#1762): assign the child to a kill-on-close job right after it
        // starts, so the processes it creates from then on, `wrangler`'s own, are in the job too.
        let job = match crate::job::Job::assign(&child) {
            Ok(job) => Some(job),
            Err(e) => {
                emsg!(
                    "bynk tail: warning: could not put wrangler in a job object ({e}); \
                     killing `bynk tail` may leave its `wrangler tail` running."
                );
                None
            }
        };
        Ok(TailProcess { child, job })
    }
    #[cfg(not(windows))]
    Ok(TailProcess { child })
}

/// Make `cmd`'s process end when `bynk tail` does, even when `bynk tail` is killed with SIGKILL and
/// runs no clean-up (#5186). Without it each `wrangler tail` is reparented to init and keeps its
/// Cloudflare live-log slot until it is killed by hand.
///
/// Linux: `PR_SET_PDEATHSIG` with SIGTERM, so wrangler can still close its tail on the way out. The
/// kernel sends it when the *thread* that started the child ends, which here is the thread `bynk`
/// runs its command on (`main` spawns it): it ends with the process (SIGKILL ends every thread), or
/// if `bynk tail` panics, when the children should stop too. Where wrangler is started through
/// `npx`, `npx` passes the signal on to its own child.
///
/// Windows has no such call, and uses a job object instead (#5207, `TailProcess`). macOS has neither,
/// so a SIGKILLed `bynk tail` still leaves its `wrangler tail` running there; the SIGTERM and Ctrl-C
/// paths clean up as before (`stop_all`), and the reference says so.
#[cfg(target_os = "linux")]
fn die_with_parent(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs between fork and exec, so it makes only async-signal-safe calls
    // (`prctl`, `getppid`, `_exit`) and allocates nothing.
    unsafe {
        let parent = libc::getpid();
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // The parent may have died between the fork and the `prctl`, which would have
            // left this process with no parent to watch.
            if libc::getppid() != parent {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn die_with_parent(_cmd: &mut std::process::Command) {}

/// A line of a `wrangler tail`'s stderr as it is forwarded: with its Worker's name in front when
/// several Workers share stderr.
fn stderr_line(worker: &str, label: bool, line: &str) -> String {
    if label {
        format!("[{worker}] {line}")
    } else {
        line.to_string()
    }
}

/// What every Worker's pumps share.
struct Shared {
    rewriter: Arc<Rewriter>,
    routes: Arc<RouteShapes>,
    classifier: Arc<Mutex<Classifier>>,
    /// Several Workers share stderr, so each forwarded line says whose it is (`[shop-orders] …`).
    label_stderr: bool,
}

/// The threads that read one `wrangler tail`'s stdout (events or forwarded lines) and stderr.
fn start_pumps(
    child: &mut std::process::Child,
    worker: &str,
    context: &str,
    opts: &TailOptions,
    shared: &Shared,
) -> Vec<std::thread::JoinHandle<()>> {
    let (rewriter, routes, classifier) = (&shared.rewriter, &shared.routes, &shared.classifier);
    let mut pumps = Vec::new();
    if let Some(out) = child.stdout.take() {
        let (rw, cl, w, ctx, format, routes, shape) = (
            rewriter.clone(),
            classifier.clone(),
            worker.to_string(),
            context.to_string(),
            opts.format,
            routes.clone(),
            opts.shape.clone(),
        );
        pumps.push(std::thread::spawn(move || {
            use std::io::Write;
            if format == TailFormat::Json {
                use std::io::Read;
                let mut reader = std::io::BufReader::new(out);
                let mut stream = TailStream::default();
                let mut chunk = [0u8; 8192];
                loop {
                    let read = match reader.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => read,
                    };
                    for item in stream.push(&chunk[..read]) {
                        match item {
                            Ok(raw) => {
                                for event in parse_tail_json(&raw, &w, &ctx, &rw, &routes)
                                    .into_iter()
                                    .filter_map(|event| event.shaped(&shape))
                                {
                                    let mut out = std::io::stdout().lock();
                                    let _ = writeln!(out, "{}", tail_event_line(&event));
                                    let _ = out.flush();
                                }
                            }
                            Err(why) => {
                                emsg!("bynk: warning: unreadable `wrangler tail` output: {why}");
                            }
                        }
                    }
                }
                if let Some(why) = stream.finish() {
                    emsg!("bynk: warning: unreadable `wrangler tail` output: {why}");
                }
            } else {
                forward_lines(out, &w, &rw, &cl, |line, _| {
                    let _ = writeln!(std::io::stdout().lock(), "{line}");
                });
            }
        }));
    }
    if let Some(err) = child.stderr.take() {
        let (rw, cl, w) = (rewriter.clone(), classifier.clone(), worker.to_string());
        let label = shared.label_stderr;
        pumps.push(std::thread::spawn(move || {
            use std::io::Write;
            forward_lines(err, &w, &rw, &cl, |line, _| {
                let _ = writeln!(std::io::stderr().lock(), "{}", stderr_line(&w, label, line));
            });
        }));
    }
    pumps
}

/// A running `wrangler tail`, as [`supervise`] sees it (a stub stands in for it in tests).
trait TailChild {
    /// `Some(exit code)` once it has ended.
    fn poll(&mut self) -> Result<Option<u8>, String>;
    /// Kill it and wait for it.
    fn stop(&mut self);
}

impl TailChild for std::process::Child {
    fn poll(&mut self) -> Result<Option<u8>, String> {
        self.try_wait()
            .map(|done| done.map(|status| crate::shell::exit_status_byte(&status)))
            .map_err(|e| e.to_string())
    }

    fn stop(&mut self) {
        let _ = self.kill();
        let _ = self.wait();
    }
}

impl TailChild for TailProcess {
    fn poll(&mut self) -> Result<Option<u8>, String> {
        self.child.poll()
    }

    fn stop(&mut self) {
        self.child.stop();
        // #5207, Windows: that stopped the shim, and a Ctrl-C has already reached wrangler itself,
        // which closes its tail session at Cloudflare on the way out, so the tree is given a bounded
        // time to end by itself before the job ends what is left (as the `TailProcess` drops).
        // Only a stop waits: when `bynk tail` itself dies, the job ends the tree at once.
        #[cfg(windows)]
        if let Some(job) = &self.job {
            await_tree_end(
                || job.active(),
                std::time::Instant::now() + TREE_GRACE,
                || std::thread::sleep(Duration::from_millis(50)),
            );
        }
    }
}

/// How long a stopped `wrangler tail`'s process tree may take to end by itself (#5207): time for
/// wrangler to delete its tail session at Cloudflare, which releases the live-log slot, before the
/// tree is ended outright.
#[cfg(windows)]
const TREE_GRACE: Duration = Duration::from_secs(5);

/// Wait until `active` reports no process left (`Some(0)`) or `deadline` passes, `pause`-ing between
/// looks, and say whether the tree ended by itself. A count that cannot be read (`None`) is not
/// waited on: there is nothing to wait for that this could see. #5207: the Windows stop uses it
/// with the job's process count; it is platform-independent so that its three outcomes are
/// tested everywhere.
#[cfg_attr(not(windows), allow(dead_code))]
fn await_tree_end(
    mut active: impl FnMut() -> Option<u32>,
    deadline: std::time::Instant,
    mut pause: impl FnMut(),
) -> bool {
    loop {
        match active() {
            Some(0) => return true,
            None => return false,
            Some(_) => {}
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        pause();
    }
}

fn stop_all(running: &mut [(String, TailProcess)]) {
    for (_, child) in running.iter_mut() {
        child.stop();
    }
}

/// #5048: wait for every tail to end, telling `ended` as each does, and return the exit code: a
/// stop signal's (after stopping all of them), else the first non-zero code of those that ended,
/// else 0. One tail ending (its script was never deployed, say) does not end the others.
fn supervise<C: TailChild>(
    mut running: Vec<(String, C)>,
    stopped: impl Fn() -> Option<u8>,
    pause: impl Fn(),
    mut ended: impl FnMut(&str, u8),
) -> u8 {
    let mut first_failure = 0;
    while !running.is_empty() {
        if let Some(code) = stopped() {
            for (_, child) in running.iter_mut() {
                child.stop();
            }
            return code;
        }
        let mut still = Vec::new();
        for (worker, mut child) in running {
            let code = match child.poll() {
                Ok(None) => {
                    still.push((worker, child));
                    continue;
                }
                Ok(Some(code)) => code,
                Err(e) => {
                    emsg!("bynk: error: could not poll wrangler: {e}");
                    // It is not supervised any more, so it must not be left running.
                    child.stop();
                    1
                }
            };
            if first_failure == 0 {
                first_failure = code;
            }
            ended(&worker, code);
        }
        running = still;
        if !running.is_empty() {
            pause();
        }
    }
    first_failure
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    // #5207: the wait for a stopped tail's process tree to end by itself.
    #[test]
    fn a_tree_that_empties_before_the_deadline_has_ended_by_itself() {
        let mut counts = [3u32, 1, 0].into_iter();
        let mut pauses = 0;
        let ended = await_tree_end(
            || counts.next(),
            std::time::Instant::now() + Duration::from_secs(60),
            || pauses += 1,
        );
        assert!(ended);
        // It looked three times and paused between the looks, not after the last.
        assert_eq!(pauses, 2);
    }

    #[test]
    fn a_tree_still_running_at_the_deadline_has_not_ended() {
        let mut looks = 0;
        let started = std::time::Instant::now();
        let ended = await_tree_end(
            || {
                looks += 1;
                Some(1)
            },
            started + Duration::from_millis(40),
            || std::thread::sleep(Duration::from_millis(5)),
        );
        assert!(!ended);
        assert!(looks > 1, "it kept looking until the deadline");
        assert!(started.elapsed() >= Duration::from_millis(40));
    }

    #[test]
    fn a_tree_whose_count_cannot_be_read_is_not_waited_on() {
        let mut looks = 0;
        let ended = await_tree_end(
            || {
                looks += 1;
                None
            },
            std::time::Instant::now() + Duration::from_secs(60),
            || panic!("it must not pause when there is nothing it could see"),
        );
        assert!(!ended);
        assert_eq!(looks, 1);
    }

    #[test]
    fn a_tree_already_gone_ends_at_the_first_look() {
        let mut looks = 0;
        assert!(await_tree_end(
            || {
                looks += 1;
                Some(0)
            },
            std::time::Instant::now(),
            || panic!("it must not pause"),
        ));
        assert_eq!(looks, 1);
    }

    #[test]
    fn pretty_is_asked_for_unless_a_format_is_given() {
        assert_eq!(
            tail_args("w", TailFormat::Human, &[]),
            ["w", "--format", "pretty"]
        );
        let json = names(&["--format", "json"]);
        assert_eq!(
            tail_args("w", TailFormat::Human, &json),
            ["w", "--format", "json"]
        );
        let eq = names(&["--format=json"]);
        assert_eq!(
            tail_args("w", TailFormat::Human, &eq),
            ["w", "--format=json"]
        );
        assert_eq!(
            tail_args("w", TailFormat::Json, &[]),
            ["w", "--format", "json"]
        );
    }

    fn pick(available: &[&str], requested: &[&str], all: bool) -> Result<Vec<String>, String> {
        pick_workers(&names(available), &names(requested), all, TailFormat::Json)
    }

    #[test]
    fn a_lone_context_needs_no_flag() {
        assert_eq!(pick(&["shop-cart"], &[], false), Ok(names(&["shop-cart"])));
    }

    #[test]
    fn several_contexts_need_a_choice() {
        let err = pick(&["a", "b"], &[], false).unwrap_err();
        assert!(
            err.contains("--context") && err.contains("--all") && err.contains("a, b"),
            "{err}"
        );
    }

    #[test]
    fn a_dotted_name_resolves_to_its_worker_dir() {
        assert_eq!(
            pick(&["shop-cart", "shop-pay"], &["shop.cart"], false),
            Ok(names(&["shop-cart"]))
        );
    }

    #[test]
    fn an_unknown_context_is_named() {
        let err = pick(&["a"], &["zzz"], false).unwrap_err();
        assert!(err.contains("zzz"), "{err}");
    }

    /// #5048: a list of contexts, or `--all`, names several Workers; they need `--format json`.
    #[test]
    fn several_workers_can_be_named_or_all_taken_in_json_only() {
        let available = ["shop-cart", "shop-pay", "shop-ship"];
        assert_eq!(
            pick(&available, &["shop.ship", "shop-cart"], false),
            Ok(names(&["shop-cart", "shop-ship"]))
        );
        assert_eq!(pick(&available, &[], true), Ok(names(&available)));
        let human = pick_workers(
            &names(&available),
            &names(&["shop.cart", "shop.pay"]),
            false,
            TailFormat::Human,
        )
        .unwrap_err();
        assert!(human.contains("--format json"), "{human}");
        // One Worker is fine in either format.
        assert!(
            pick_workers(
                &names(&available),
                &names(&["shop.pay"]),
                false,
                TailFormat::Human
            )
            .is_ok()
        );
    }

    /// A tail that ends is told as it does and the others carry on; the exit code is the first
    /// failure, once all have ended. No real `wrangler` is involved.
    struct Stub {
        polls_left: u32,
        code: u8,
        stopped: Stopped,
        name: &'static str,
    }

    impl TailChild for Stub {
        fn poll(&mut self) -> Result<Option<u8>, String> {
            if self.polls_left == 0 {
                return Ok(Some(self.code));
            }
            self.polls_left -= 1;
            Ok(None)
        }
        fn stop(&mut self) {
            self.stopped.borrow_mut().push(self.name);
        }
    }

    type Stopped = std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>;

    fn stubs(specs: &[(&'static str, u32, u8)]) -> (Vec<(String, Stub)>, Stopped) {
        let stopped = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let children = specs
            .iter()
            .map(|&(name, polls_left, code)| {
                (
                    name.to_string(),
                    Stub {
                        polls_left,
                        code,
                        stopped: stopped.clone(),
                        name,
                    },
                )
            })
            .collect();
        (children, stopped)
    }

    #[test]
    fn one_tail_ending_does_not_end_the_others() {
        let (children, _) = stubs(&[("a", 1, 0), ("b", 4, 3), ("c", 0, 7)]);
        let mut ended = Vec::new();
        let code = supervise(
            children,
            || None,
            || {},
            |w, c| ended.push((w.to_string(), c)),
        );
        // `c` was already over at the first poll, `a` after one more, `b` last.
        assert_eq!(
            ended,
            [("c".into(), 7), ("a".into(), 0), ("b".into(), 3)],
            "each is told as it ends"
        );
        assert_eq!(code, 7, "the first failure to end is the exit code");
        let (children, _) = stubs(&[("a", 1, 0), ("b", 2, 0)]);
        assert_eq!(supervise(children, || None, || {}, |_, _| {}), 0);
    }

    /// A tail that cannot be polled is reported as ended and stopped, not left running unseen.
    struct Unpollable(std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>);

    impl TailChild for Unpollable {
        fn poll(&mut self) -> Result<Option<u8>, String> {
            Err("gone".into())
        }
        fn stop(&mut self) {
            self.0.borrow_mut().push("unpollable");
        }
    }

    #[test]
    fn a_tail_that_cannot_be_polled_is_stopped_and_reported() {
        let stopped = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut ended = Vec::new();
        let code = supervise(
            vec![("a".to_string(), Unpollable(stopped.clone()))],
            || None,
            || {},
            |w, c| ended.push((w.to_string(), c)),
        );
        assert_eq!(ended, [("a".to_string(), 1)]);
        assert_eq!(code, 1);
        assert_eq!(*stopped.borrow(), ["unpollable"]);
    }

    #[test]
    fn forwarded_stderr_says_whose_it_is_only_when_several_share_it() {
        assert_eq!(
            stderr_line("shop-orders", true, "boom"),
            "[shop-orders] boom"
        );
        assert_eq!(stderr_line("shop-orders", false, "boom"), "boom");
    }

    #[test]
    fn a_stop_signal_stops_every_tail() {
        let (children, stopped) = stubs(&[("a", 100, 0), ("b", 100, 0)]);
        let polls = std::cell::Cell::new(0);
        let code = supervise(
            children,
            || {
                polls.set(polls.get() + 1);
                (polls.get() > 2).then_some(130)
            },
            || {},
            |_, _| panic!("a stopped tail is not an ended one"),
        );
        assert_eq!(code, 130);
        assert_eq!(*stopped.borrow(), ["a", "b"]);
    }

    #[test]
    fn a_tail_ended_event_is_a_tagged_line() {
        assert_eq!(
            tail_event_line(&TailEvent::TailEnded {
                worker: "shop-orders".into(),
                code: 1
            }),
            r#"{"event":"tail_ended","worker":"shop-orders","code":1}"#
        );
        // `--events` never hides the lifecycle events.
        let only_logs = TailShape {
            events: vec![TailEventKind::Log],
            ..TailShape::default()
        };
        assert!(
            TailEvent::TailEnded {
                worker: "w".into(),
                code: 0
            }
            .shaped(&only_logs)
            .is_some()
        );
    }

    #[test]
    fn wrangler_filters_are_reported() {
        let args = names(&[
            "--sampling-rate",
            "0.25",
            "--status",
            "error",
            "--method=POST",
        ]);
        assert_eq!(passthrough_sampling_rate(&args), Some(0.25));
        assert_eq!(passthrough_values(&args, "--status"), ["error"]);
        assert_eq!(passthrough_values(&args, "--method"), ["POST"]);
    }

    /// `fixtures/wrangler_tail.jsonl`: `wrangler tail --format json` messages, compact and one per
    /// line (the pretty-printed form wrangler writes is `WRANGLER_TAIL_PRETTY`).
    /// There is no live capture; the shapes come from (#3788):
    /// - `@cloudflare/workers-types` 5.20261129.1, `TraceItem` (`outcome`, `eventTimestamp`,
    ///   `scriptName`, `logs: TraceLog[]` with `level` and an array `message`,
    ///   `exceptions: TraceException[]` with `name`, `message`, `stack`), and
    ///   `TraceItemFetchEventInfo` (`request.url/method/headers/cf`, an optional `response.status`),
    ///   `TraceItemQueueEventInfo` (`queue`, `batchSize`);
    /// - wrangler 4.169.1 `src/tail/printing.ts`: `jsonPrintLogs` prints each message as it
    ///   arrived, `prettyPrintLogs` reads `event.request`, `logs[].message` (an array) and
    ///   `exceptions[].name/message/stack`; the tail-info message `{type: "overload", message}`;
    ///   (`overload-stop`, which `prettyPrintLogs` prints in yellow, is exercised by a synthetic
    ///   message in `a_tail_info_type_is_passed_through_as_given`, not by this file);
    ///   a SYNTHETIC final message (line 8) carries `scriptVersion {id, tag, message}`, the shape of
    ///   workerd's `TraceItem.scriptVersion`: no live capture is known to carry it (#5049), so it
    ///   is not recorded Wrangler output;
    ///   `outcome` values `ok`, `exception`, `exceededCpu`, `unknown` (`prettifyOutcome`).
    const WRANGLER_TAIL: &str = include_str!("fixtures/wrangler_tail.jsonl");

    /// Every value of `bytes` read through [`TailStream`] in one push, panicking on a report.
    fn stream_values(bytes: &[u8]) -> Vec<serde_json::Value> {
        TailStream::default()
            .push(bytes)
            .into_iter()
            .map(|item| item.expect("the fixture is JSON"))
            .collect()
    }

    /// `fixtures/wrangler_tail_pretty.json`: the same messages as `wrangler_tail.jsonl`, written the
    /// way wrangler 4.169.1 writes them: its `logger.json` is
    /// `console.log(JSON.stringify(data, null, 4))` (`jsonPrintLogs` passes each message to it),
    /// so each message spans many lines. The Scratch run of #4775 saw 604 lines for 4 requests.
    const WRANGLER_TAIL_PRETTY: &str = include_str!("fixtures/wrangler_tail_pretty.json");

    #[test]
    fn pretty_printed_and_compact_messages_are_the_same_values() {
        let compact = stream_values(WRANGLER_TAIL.as_bytes());
        let pretty = stream_values(WRANGLER_TAIL_PRETTY.as_bytes());
        assert!(
            WRANGLER_TAIL_PRETTY.lines().count() > 10 * compact.len(),
            "it spans lines"
        );
        assert_eq!(compact, pretty);
        assert!(compact.len() >= 5);
    }

    /// A value split across reads waits for the rest of it, wherever the split falls.
    #[test]
    fn a_message_split_across_reads_is_read_once_it_is_whole() {
        let whole = stream_values(WRANGLER_TAIL_PRETTY.as_bytes());
        let bytes = WRANGLER_TAIL_PRETTY.as_bytes();
        for chunk in [1usize, 2, 3, 7, 64, 1000] {
            let mut stream = TailStream::default();
            let mut seen = Vec::new();
            for piece in bytes.chunks(chunk) {
                for item in stream.push(piece) {
                    seen.push(item.expect("no report for a clean stream"));
                }
            }
            assert_eq!(seen, whole, "chunks of {chunk} bytes");
        }
    }

    /// Output that is not JSON is reported (once for a run of it), and reading resumes at the
    /// next message.
    #[test]
    fn unreadable_output_is_reported_and_reading_resumes() {
        let mut stream = TailStream::default();
        let mixed = format!("Tail is starting up\nstill not json\n{WRANGLER_TAIL_PRETTY}");
        let items = stream.push(mixed.as_bytes());
        let reports: Vec<&String> = items.iter().filter_map(|i| i.as_ref().err()).collect();
        assert_eq!(reports.len(), 1, "one report for the run: {reports:?}");
        assert!(reports[0].contains("Tail is starting up"), "{reports:?}");
        let values = items.iter().filter(|i| i.is_ok()).count();
        assert_eq!(values, stream_values(WRANGLER_TAIL.as_bytes()).len());
        // A message cut off mid-value is not a report yet: it is waiting for the rest.
        let mut waiting = TailStream::default();
        assert!(waiting.push(br#"{"outcome":"ok","logs":["#).is_empty());
        // But if the output ends there, it is reported rather than dropped.
        let why = waiting
            .finish()
            .expect("a value that never completed is reported");
        assert!(why.contains(r#"{"outcome":"ok""#), "{why}");
        assert_eq!(
            TailStream::default().finish(),
            None,
            "a clean end reports nothing"
        );
    }

    /// An error inside a pretty-printed message skips the whole message: one report, and none of
    /// its remaining lines are read as values; the next message still parses.
    #[test]
    fn a_broken_pretty_message_is_skipped_whole_and_reported_once() {
        let bad = "{\n    \"outcome\": oops,\n    \"logs\": [\n        {\"message\": [\"x\"]}\n    ]\n}\n";
        let mut stream = TailStream::default();
        let mut items = stream.push(bad.as_bytes());
        items.extend(stream.push(WRANGLER_TAIL_PRETTY.as_bytes()));
        let reports = items.iter().filter(|i| i.is_err()).count();
        assert_eq!(reports, 1, "{items:?}");
        let values: Vec<_> = items.into_iter().filter_map(Result::ok).collect();
        assert_eq!(values, stream_values(WRANGLER_TAIL_PRETTY.as_bytes()));
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bynk-tail-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("workers").join("shop-orders")).unwrap();
        dir
    }

    fn shapes() -> RouteShapes {
        RouteShapes::from_keys(
            [
                "shop.orders Orders POST /orders/:id",
                "shop.orders Orders GET /orders/:id",
                "shop.orders Orders GET /orders/recent",
                "shop.orders Orders GET /files/*key",
            ]
            .into_iter(),
        )
    }

    /// The recorded messages as events, without their `invocation` (#5392): most tests read the log,
    /// exception and request events of a message by position.
    fn fixture_events(dir: &std::path::Path, context: &str) -> Vec<Vec<TailEvent>> {
        fixture_events_with_invocations(dir, context)
            .into_iter()
            .map(|events| {
                events
                    .into_iter()
                    .filter(|e| !matches!(e, TailEvent::Invocation { .. }))
                    .collect()
            })
            .collect()
    }

    fn fixture_events_with_invocations(
        dir: &std::path::Path,
        context: &str,
    ) -> Vec<Vec<TailEvent>> {
        std::fs::write(
            dir.join("workers/shop-orders/handlers.ts.map"),
            r#"{"version":3,"file":"h.ts","sources":["/p/src/a.bynk"],"mappings":";AASA"}"#,
        )
        .unwrap();
        let rewriter = Rewriter::new(dir);
        stream_values(WRANGLER_TAIL.as_bytes())
            .iter()
            .map(|raw| parse_tail_json(raw, "shop-orders", context, &rewriter, &shapes()))
            .collect()
    }

    #[test]
    fn recorded_wrangler_json_becomes_log_and_exception_events() {
        let dir = scratch("fixture");
        let events = fixture_events(&dir, "shop.orders");
        let _ = std::fs::remove_dir_all(&dir);
        let lines = |i: usize| events[i].iter().map(tail_event_line).collect::<Vec<_>>();
        // A thrown handler: two logs, then the exception whose top frame is the `.bynk` line;
        // the query and the id never appear, only the declared pattern.
        assert_eq!(
            lines(0),
            [
                r#"{"event":"log","worker":"shop-orders","context":"shop.orders","outcome":"exception","method":"POST","route":"/orders/:id","status":500,"level":"info","text":"saved","at":1788000000001}"#,
                r#"{"event":"log","worker":"shop-orders","context":"shop.orders","outcome":"exception","method":"POST","route":"/orders/:id","status":500,"level":"error","text":"failed {\"id\":42}","at":1788000000002}"#,
                r#"{"event":"exception","worker":"shop-orders","context":"shop.orders","outcome":"exception","method":"POST","route":"/orders/:id","status":500,"name":"Error","message":"boom","frames":["at http_POST (/p/src/a.bynk:10:1)","at index.js:9:9"],"at":1788000000003}"#,
            ]
        );
        // `exceededCpu` with no response: a log without a status.
        assert_eq!(
            lines(1),
            [
                r#"{"event":"log","worker":"shop-orders","context":"shop.orders","outcome":"exceededCpu","method":"GET","route":"/orders/:id","status":null,"level":"warn","text":"slow","at":1788000001001}"#
            ]
        );
        // A path no route declares is a fixed placeholder, never the raw path.
        let unmatched = &lines(2)[0];
        assert!(
            unmatched.contains(r#""route":"(unmatched)""#),
            "{unmatched}"
        );
        assert!(!unmatched.contains("abc123"), "{unmatched}");
        // A queue event has no request, so no method or route.
        let queue = &lines(3)[0];
        assert!(queue.contains(r#""method":null,"route":null"#), "{queue}");
        // #5046: a tail-info message is reported as a `tail_info` event, not dropped.
        assert_eq!(
            lines(4),
            [
                r#"{"event":"tail_info","type":"overload","worker":"shop-orders","message":"Tail is overloaded","at":1788000004000}"#
            ]
        );
        // #3790: a sampled request's trace line is its `request` event, in `bynk dev`'s shape,
        // with the declared route for the path and the fault's top frame at the `.bynk` line.
        assert_eq!(
            lines(5),
            [
                r#"{"event":"request","context":"shop-orders","worker":"shop-orders","member_context":"shop.orders","id":"5d5e","parent":null,"route":"POST /orders/:id","status":500,"duration_ms":12.5,"steps":[{"kind":"call","target":"shop.payment.authorise","span":{"file":"src/shop/orders.bynk","line":23,"col":14},"start_ms":1.0,"ms":3.1,"outcome":"fault","request":"9a41"}],"truncated":false,"fault":{"message":"Error: boom","frames":["at http_POST (/p/src/a.bynk:10:1)"]},"at":1788000005001}"#
            ]
        );
    }

    /// #5050: the flags are refused under `--format human`, which they do not apply to.
    #[test]
    fn shaping_flags_need_json_format() {
        let on = TailShape {
            omit_text: true,
            ..TailShape::default()
        };
        assert!(on.check(TailFormat::Json).is_ok());
        assert!(
            on.check(TailFormat::Human)
                .unwrap_err()
                .contains("--format json")
        );
        let some = TailShape {
            events: vec![TailEventKind::Log],
            ..TailShape::default()
        };
        assert!(some.check(TailFormat::Human).is_err());
        assert!(TailShape::default().check(TailFormat::Human).is_ok());
    }

    /// #5287: a deployed Worker's runtime has already mapped a handler frame to its `.bynk` line, naming
    /// it relative to the directory the Worker was uploaded from. In an `exception` event and in a
    /// `request` event's `fault.frames` it is given relative to the project root; one that climbs out
    /// of the project is left as it was reported.
    #[test]
    fn a_relative_bynk_frame_is_given_relative_to_the_project_in_both_events() {
        let root = scratch("relative-bynk-frame");
        std::fs::create_dir_all(root.join(".bynk/tail/run-1-0/workers/shop-orders")).unwrap();
        let rewriter = Rewriter::new_for_project(&root.join(".bynk/tail/run-1-0"), &root);
        let raw: serde_json::Value = serde_json::from_str(
            r#"{"eventTimestamp":1,"logs":[{"message":["__bynk_trace:{\"context\":\"shop.orders\",\"id\":\"r\",\"parent\":null,\"route\":\"GET /\",\"status\":500,\"duration_ms\":1,\"steps\":[],\"truncated\":false,\"fault\":\"Error: alpha\\n    at fault (../../__bynk_runtime/errors.ts:123:13)\\n    at Object.http_GET_fault (../../../../src/faultprobe.bynk:15:3)\\n    at f (../../../../../outside/x.bynk:1:1)\"}"]}],
               "exceptions":[{"name":"Error","message":"alpha","stack":"Error: alpha\n    at fault (../../__bynk_runtime/errors.ts:123:13)\n    at Object.http_GET_fault (../../../../src/faultprobe.bynk:15:3)\n    at f (../../../../../outside/x.bynk:1:1)"}]}"#,
        )
        .unwrap();
        let lines: Vec<String> =
            parse_tail_json(&raw, "shop-orders", "shop.orders", &rewriter, &shapes())
                .iter()
                .map(tail_event_line)
                .collect();
        let _ = std::fs::remove_dir_all(&root);
        let text = lines.join("\n");
        let exception = lines
            .iter()
            .find(|l| l.contains(r#""event":"exception""#))
            .expect(&text);
        let request = lines
            .iter()
            .find(|l| l.contains(r#""event":"request""#))
            .expect(&text);
        for line in [exception, request] {
            assert!(
                line.contains("at Object.http_GET_fault (src/faultprobe.bynk:15:3)"),
                "{line}"
            );
            // A frame in generated code with no map, and a `.bynk` one outside the project, stay as reported.
            assert!(
                line.contains("at fault (../../__bynk_runtime/errors.ts:123:13)"),
                "{line}"
            );
            assert!(
                line.contains("at f (../../../../../outside/x.bynk:1:1)"),
                "{line}"
            );
            assert!(!line.contains("../../../../src/faultprobe.bynk"), "{line}");
        }
    }

    /// #5050: a multi-line error message (a stack repeats all of it before its first frame) and an
    /// exception with no `name` leave no free text behind under `--omit-text`.
    #[test]
    fn omit_text_leaks_nothing_from_a_multiline_message_or_a_missing_name() {
        let dir = scratch("omit-multiline");
        let rewriter = Rewriter::new(&dir);
        let opts = TailShape {
            omit_text: true,
            ..TailShape::default()
        };
        let raw: serde_json::Value = serde_json::from_str(
            r#"{"eventTimestamp":1,"logs":[{"message":["__bynk_trace:{\"context\":\"shop.orders\",\"id\":\"r\",\"parent\":null,\"route\":\"GET /\",\"status\":500,\"duration_ms\":1,\"steps\":[],\"truncated\":false,\"fault\":\"Error: bad input:\\nSECRET-BODY-2\\n    at f (index.js:1:2)\"}"]}],
               "exceptions":[
                 {"stack":"Error: bad input:\nSECRET-BODY-1\n    at f (index.js:1:2)"},
                 {"stack":"the card 4111 was declined: SECRET-NAME\n    at g (index.js:3:4)"}]}"#,
        )
        .unwrap();
        let written: Vec<String> =
            parse_tail_json(&raw, "shop-orders", "shop.orders", &rewriter, &shapes())
                .into_iter()
                .filter_map(|e| e.shaped(&opts))
                .map(|e| tail_event_line(&e))
                .collect();
        let _ = std::fs::remove_dir_all(&dir);
        let text = written.join("\n");
        assert_eq!(written.len(), 3, "{text}");
        for secret in ["SECRET", "bad input", "4111", "declined"] {
            assert!(!text.contains(secret), "`{secret}` leaked: {text}");
        }
        // A real error name and the frames survive; the sentence-shaped "name" does not.
        assert!(
            text.contains(r#""name":"Error""#) && text.contains("at f (index.js:1:2)"),
            "{text}"
        );
        assert!(written[2].contains(r#""name":null"#), "{}", written[2]);
        // Without the flag the same input is written whole (the leak is only closed under it).
        let plain: Vec<String> = parse_tail_json(
            &raw,
            "shop-orders",
            "shop.orders",
            &Rewriter::new(&scratch("omit-plain")),
            &shapes(),
        )
        .iter()
        .map(tail_event_line)
        .collect();
        assert!(plain.join("\n").contains("SECRET-BODY-1"));
    }

    /// The `(name, message, frames)` of each exception in a Workers tail event whose `exceptions`
    /// array is `exceptions` (JSON), as `opts` lets them be written.
    fn exception_fields(
        exceptions: &str,
        opts: &TailShape,
    ) -> Vec<(Option<String>, Option<String>, Vec<String>)> {
        let dir = scratch("exception-fields");
        let rewriter = Rewriter::new(&dir);
        let raw: serde_json::Value = serde_json::from_str(&format!(
            r#"{{"eventTimestamp":1,"exceptions":{exceptions}}}"#
        ))
        .unwrap();
        let got = parse_tail_json(&raw, "shop-orders", "shop.orders", &rewriter, &shapes())
            .into_iter()
            .filter_map(|e| e.shaped(opts))
            .filter_map(|e| match e {
                TailEvent::Exception {
                    name,
                    message,
                    frames,
                    ..
                } => Some((name, message, frames)),
                TailEvent::TailStarted { .. }
                | TailEvent::TailEnded { .. }
                | TailEvent::Log { .. }
                | TailEvent::Request { .. }
                | TailEvent::TailInfo { .. }
                | TailEvent::Invocation { .. } => None,
            })
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        got
    }

    /// #5185: a stack that opens with its `Name: message` header gives the name and message from
    /// the header and the frames from the lines after it (as before).
    #[test]
    fn a_stack_with_a_header_gives_the_name_and_message_from_it() {
        let got = exception_fields(
            r#"[{"name":"Error","message":"IGNORED","stack":"Error: Unreachable: alpha boom (src/a.bynk:13:21)\n    at fault (../../__bynk_runtime/errors.ts:123:13)\n    at handler (index.js:9:3)"}]"#,
            &TailShape::default(),
        );
        assert_eq!(
            got,
            vec![(
                Some("Error".to_string()),
                Some("Unreachable: alpha boom (src/a.bynk:13:21)".to_string()),
                vec![
                    "at fault (../../__bynk_runtime/errors.ts:123:13)".to_string(),
                    "at handler (index.js:9:3)".to_string()
                ]
            )]
        );
    }

    /// #5185: a stack of frames only (the Workers tail sends no header line) names the error from
    /// `exception.name` and `exception.message`, and keeps every frame, the first included.
    #[test]
    fn a_stack_of_frames_only_takes_the_name_and_message_from_the_exception() {
        let got = exception_fields(
            r#"[{"name":"Error","message":"Unreachable: alpha boom (src/a.bynk:13:21)","stack":"    at fault (../../__bynk_runtime/errors.ts:123:13)\n    at handler (index.js:9:3)"}]"#,
            &TailShape::default(),
        );
        assert_eq!(
            got,
            vec![(
                Some("Error".to_string()),
                Some("Unreachable: alpha boom (src/a.bynk:13:21)".to_string()),
                vec![
                    "at fault (../../__bynk_runtime/errors.ts:123:13)".to_string(),
                    "at handler (index.js:9:3)".to_string()
                ]
            )],
            "the message is the error's, never a frame"
        );
    }

    /// #5185: with no stack the text is the exception's `message`, as before.
    #[test]
    fn an_exception_with_no_stack_is_named_by_its_name_and_message() {
        let got = exception_fields(
            r#"[{"name":"TypeError","message":"x is not a function"}]"#,
            &TailShape::default(),
        );
        assert_eq!(
            got,
            vec![(
                Some("TypeError".to_string()),
                Some("x is not a function".to_string()),
                vec![]
            )]
        );
    }

    /// #5185: on a frames-only stack, a `message` that is missing or not a string falls back to
    /// the exception's `text`; with neither the message is absent (`null`), not an empty string
    /// that would group every such exception together.
    #[test]
    fn a_frames_only_stack_falls_back_to_text_and_then_to_no_message() {
        let frame = "    at fault (../../__bynk_runtime/errors.ts:123:13)";
        let message = |json: &str| {
            let got = exception_fields(json, &TailShape::default());
            assert_eq!(got.len(), 1, "{json}");
            assert_eq!(got[0].2.len(), 1, "the one frame is kept: {json}");
            got[0].1.clone()
        };
        assert_eq!(
            message(&format!(
                r#"[{{"name":"Error","text":"from text","stack":"{frame}"}}]"#
            )),
            Some("from text".to_string()),
            "no message key"
        );
        assert_eq!(
            message(&format!(
                r#"[{{"name":"Error","message":null,"text":"from text","stack":"{frame}"}}]"#
            )),
            Some("from text".to_string()),
            "a null message"
        );
        assert_eq!(
            message(&format!(r#"[{{"name":"Error","stack":"{frame}"}}]"#)),
            None,
            "neither"
        );
    }

    /// #5185: `--omit-text` still drops the message of a frames-only stack, and with it every
    /// word of the error's text; the name and the frames stay.
    #[test]
    fn omit_text_drops_the_message_of_a_frames_only_stack() {
        let opts = TailShape {
            omit_text: true,
            ..TailShape::default()
        };
        let got = exception_fields(
            r#"[{"name":"Error","message":"SECRET card 4111 declined","stack":"    at fault (../../__bynk_runtime/errors.ts:123:13)"}]"#,
            &opts,
        );
        assert_eq!(
            got,
            vec![(
                Some("Error".to_string()),
                None,
                vec!["at fault (../../__bynk_runtime/errors.ts:123:13)".to_string()]
            )]
        );
    }

    fn shaped_lines(opts: &TailShape, context: &str, name: &str) -> Vec<String> {
        let dir = scratch(name);
        let lines = fixture_events(&dir, context)
            .into_iter()
            .flatten()
            .filter_map(|event| event.shaped(opts))
            .map(|event| tail_event_line(&event))
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        lines
    }

    /// #5050: `--events` writes only the kinds named; no `--events` writes all of them.
    #[test]
    fn events_selects_the_kinds_written() {
        let all = shaped_lines(&TailShape::default(), "shop.orders", "shaped-all");
        let kind = |lines: &[String], k: &str| {
            lines
                .iter()
                .filter(|l| l.starts_with(&format!(r#"{{"event":"{k}""#)))
                .count()
        };
        assert!(kind(&all, "log") > 0 && kind(&all, "exception") > 0 && kind(&all, "request") > 0);
        let opts = TailShape {
            events: vec![TailEventKind::Exception, TailEventKind::Request],
            ..TailShape::default()
        };
        let some = shaped_lines(&opts, "shop.orders", "shaped-some");
        assert_eq!(kind(&some, "tail_info"), 0, "{some:?}");
        // #5046: `tail_info` is a kind of its own, and the only one asked for here.
        let info = shaped_lines(
            &TailShape {
                events: vec![TailEventKind::TailInfo],
                ..TailShape::default()
            },
            "shop.orders",
            "shaped-info",
        );
        assert_eq!(kind(&info, "tail_info"), 1, "{info:?}");
        assert_eq!(info.len(), 1, "{info:?}");
        assert_eq!(kind(&some, "log"), 0, "{some:?}");
        assert_eq!(kind(&some, "exception"), kind(&all, "exception"));
        assert_eq!(kind(&some, "request"), kind(&all, "request"));
    }

    /// #5050: `--omit-text` drops a log's `text`, an exception's `message` and a request fault's
    /// `message`, and keeps everything else.
    #[test]
    fn omit_text_drops_free_text_and_keeps_the_rest() {
        let opts = TailShape {
            omit_text: true,
            ..TailShape::default()
        };
        let lines = shaped_lines(&opts, "shop.orders", "shaped-omit");
        let text = lines.join("\n");
        for secret in ["saved", "failed", "boom", "slow", "drained"] {
            assert!(!text.contains(secret), "`{secret}` leaked: {text}");
        }
        assert!(
            !text.contains(r#""text""#) && !text.contains(r#""message""#),
            "{text}"
        );
        assert!(
            lines.contains(&r#"{"event":"exception","worker":"shop-orders","context":"shop.orders","outcome":"exception","method":"POST","route":"/orders/:id","status":500,"name":"Error","frames":["at http_POST (/p/src/a.bynk:10:1)","at index.js:9:9"],"at":1788000000003}"#.to_string()),
            "{lines:#?}"
        );
        assert!(
            text.contains(r#""fault":{"frames":["at http_POST (/p/src/a.bynk:10:1)"]"#),
            "{text}"
        );
    }

    /// #5047: `tail_started` names the environment, the deployed script and, only when it is set,
    /// the account from `CLOUDFLARE_ACCOUNT_ID`; an unset or empty one is omitted.
    #[test]
    fn tail_started_names_the_environment_script_and_known_account() {
        let opts = TailOptions {
            environment: "staging".into(),
            wrangler_args: names(&["--status", "error"]),
            ..TailOptions::default()
        };
        let line = |account| {
            tail_event_line(&tail_started(
                "shop-orders",
                "shop.orders",
                "staging-shop-orders",
                &opts,
                (account, &Recorded::of((None, None), None)),
            ))
        };
        assert_eq!(
            line(Some("0123abcd")),
            r#"{"event":"tail_started","worker":"shop-orders","context":"shop.orders","status":["error"],"environment":"staging","script":"staging-shop-orders","account":"0123abcd","mapping":"unknown"}"#
        );
        let bare = r#"{"event":"tail_started","worker":"shop-orders","context":"shop.orders","status":["error"],"environment":"staging","script":"staging-shop-orders","mapping":"unknown"}"#;
        assert_eq!(line(None), bare);
        assert_eq!(line(Some("  ")), bare, "an empty id is not an account");
    }

    /// #5045: an entry's own `timestamp` wins, the message's `eventTimestamp` is the fallback,
    /// and a message with neither says `null` rather than inventing a time.
    #[test]
    fn events_carry_their_time_with_fallbacks() {
        let dir = scratch("event-time");
        let rewriter = Rewriter::new(&dir);
        let parse = |json: &str| {
            let raw: serde_json::Value = serde_json::from_str(json).unwrap();
            parse_tail_json(&raw, "shop-orders", "shop.orders", &rewriter, &shapes())
                .iter()
                .map(tail_event_line)
                .collect::<Vec<_>>()
        };
        // Neither the entries' nor the message's time: `null`.
        let none =
            parse(r#"{"logs":[{"message":["a"]}],"exceptions":[{"name":"E","message":"m"}]}"#);
        assert!(
            none.iter().all(|l| l.ends_with(r#""at":null}"#)),
            "{none:?}"
        );
        // The message's time stands in for an entry without its own.
        let fallback = parse(
            r#"{"eventTimestamp":50,"logs":[{"message":["a"]},{"timestamp":7,"message":["b"]}],"exceptions":[{"name":"E","message":"m"}]}"#,
        );
        assert!(fallback[0].ends_with(r#""at":50}"#), "{fallback:?}");
        assert!(fallback[1].ends_with(r#""at":7}"#), "{fallback:?}");
        assert!(fallback[2].ends_with(r#""at":50}"#), "{fallback:?}");
        // A trace line with no timestamp of its own takes the message's for its `request`.
        let trace = r#"__bynk_trace:{\"context\":\"shop.orders\",\"id\":\"r\",\"parent\":null,\"route\":\"GET /\",\"status\":200,\"duration_ms\":1,\"steps\":[],\"truncated\":false,\"fault\":null}"#;
        let request = parse(&format!(
            r#"{{"eventTimestamp":50,"logs":[{{"message":["{trace}"]}}]}}"#
        ));
        assert!(request[0].contains(r#""event":"request""#), "{request:?}");
        assert!(request[0].ends_with(r#""at":50}"#), "{request:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #5046: the `type` is passed through as given (`overload-stop`, or a type a later Wrangler
    /// adds); a missing message leaves the `message` key out and a missing `eventTimestamp` is
    /// `null`; a message that also carries logs still reports them.
    #[test]
    fn a_tail_info_type_is_passed_through_as_given() {
        let dir = scratch("tail-info");
        let rewriter = Rewriter::new(&dir);
        let parse = |json: &str| {
            let raw: serde_json::Value = serde_json::from_str(json).unwrap();
            parse_tail_json(&raw, "shop-orders", "shop.orders", &rewriter, &shapes())
                .iter()
                .map(tail_event_line)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            parse(
                r#"{"eventTimestamp":9,"event":{"type":"overload-stop","worker":"shop-orders","message":"Tail is no longer overloaded"},"logs":[],"exceptions":[]}"#
            ),
            [
                r#"{"event":"tail_info","type":"overload-stop","worker":"shop-orders","message":"Tail is no longer overloaded","at":9}"#
            ]
        );
        assert_eq!(
            parse(r#"{"event":{"type":"something-new"}}"#),
            [r#"{"event":"tail_info","type":"something-new","worker":"shop-orders","at":null}"#]
        );
        let both = parse(
            r#"{"event":{"type":"overload"},"logs":[{"timestamp":3,"message":["still here"]}]}"#,
        );
        assert_eq!(both.len(), 2, "{both:?}");
        assert!(both[0].starts_with(r#"{"event":"tail_info""#), "{both:?}");
        assert!(both[1].contains(r#""text":"still here""#), "{both:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #5049, #5052: `tail_started` says whether this run's build is the build of the last deploy
    /// the lock records, and what sampling rate that deploy was built with (as a fraction).
    #[test]
    fn tail_started_reports_whether_the_mapping_matches_the_recorded_deploy() {
        let opts = TailOptions {
            environment: "staging".into(),
            ..TailOptions::default()
        };
        let line = |recorded: (Option<&str>, Option<u32>), own: Option<&str>| {
            let recorded = (recorded.0.map(str::to_string), recorded.1);
            tail_event_line(&tail_started(
                "shop-orders",
                "shop.orders",
                "staging-shop-orders",
                &opts,
                (None, &Recorded::of(recorded, own)),
            ))
        };
        let suffix = |l: &str| {
            l.split(r#""script":"staging-shop-orders","#)
                .nth(1)
                .unwrap()
                .to_string()
        };
        assert_eq!(
            suffix(&line((Some("a1"), Some(10_000)), Some("a1"))),
            r#""mapping":"same","trace_sample":0.01}"#
        );
        assert_eq!(
            suffix(&line((Some("a1"), None), Some("b2"))),
            r#""mapping":"differs"}"#
        );
        // Either side without an identity claims nothing; a lock that says nothing says no rate.
        for (recorded, own) in [(None, Some("a1")), (Some("a1"), None), (None, None)] {
            assert_eq!(
                suffix(&line((recorded, None), own)),
                r#""mapping":"unknown"}"#
            );
        }
        assert_eq!(
            suffix(&line((None, Some(1_000_000)), None)),
            r#""mapping":"unknown","trace_sample":1.0}"#
        );
    }

    /// #5087's nit: an empty `scriptVersion.id` is no version, not an empty string.
    #[test]
    fn an_empty_script_version_id_is_no_version() {
        let dir = scratch("empty-version");
        let rewriter = Rewriter::new(&dir);
        let raw: serde_json::Value = serde_json::from_str(
            r#"{"scriptVersion":{"id":""},"logs":[{"message":["x"]}],"exceptions":[]}"#,
        )
        .unwrap();
        let events = parse_tail_json(&raw, "shop-orders", "shop.orders", &rewriter, &shapes());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!tail_event_line(&events[0]).contains("version"));
    }

    /// A joined callee's `request` event keeps its parent and names the service it served.
    #[test]
    fn a_joined_callees_request_names_its_parent_and_the_service() {
        let dir = scratch("joined");
        let events = fixture_events(&dir, "shop.payment");
        let _ = std::fs::remove_dir_all(&dir);
        let line = tail_event_line(&events[6][0]);
        assert!(line.contains(r#""parent":"5d5e""#), "{line}");
        assert!(
            line.contains(r#""route":"POST /_bynk/call/payment""#),
            "{line}"
        );
    }

    /// #5051: a `request` names its Worker and the dotted context the trace line names, so a Worker
    /// group says which member served it; `context` stays the directory name. A trace from an
    /// older runtime, with no `context`, takes the context the run resolved.
    #[test]
    fn a_request_names_its_worker_and_the_member_that_served_it() {
        let dir = scratch("request-member");
        let events = fixture_events(&dir, "shop.orders");
        // Fixture line 6 is the payment member's trace, tailed through the `shop-orders` Worker.
        let joined = tail_event_line(&events[6][0]);
        assert!(
            joined.starts_with(
                r#"{"event":"request","context":"shop-orders","worker":"shop-orders","member_context":"shop.payment","#
            ),
            "{joined}"
        );
        let rewriter = Rewriter::new(&dir);
        let raw: serde_json::Value = serde_json::from_str(
            r#"{"logs":[{"message":["__bynk_trace:{\"id\":\"o\",\"parent\":null,\"route\":\"GET /\",\"status\":200,\"duration_ms\":1,\"steps\":[],\"truncated\":false,\"fault\":null}"]}]}"#,
        )
        .unwrap();
        let old = tail_event_line(
            &parse_tail_json(&raw, "shop-orders", "shop.orders", &rewriter, &shapes())[0],
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            old.contains(r#""worker":"shop-orders","member_context":"shop.orders""#),
            "{old}"
        );
    }

    /// #5392: a message with no log, no exception and no tail-info (a healthy request from a Worker
    /// that logs nothing) used to produce no event at all, so a split's traffic was invisible to
    /// `bynk tail --format json`. Every invocation is now an `invocation` event, carrying the
    /// version that served it. This parses one recorded-shape message into its JSON lines.
    fn invocation_lines(raw: &str, tag: &str) -> Vec<String> {
        let dir = scratch(tag);
        let value: serde_json::Value = serde_json::from_str(raw).unwrap();
        let events = parse_tail_json(
            &value,
            "shop-orders",
            "shop.orders",
            &Rewriter::new(&dir),
            &shapes(),
        );
        let _ = std::fs::remove_dir_all(&dir);
        events.iter().map(tail_event_line).collect()
    }

    #[test]
    fn a_request_with_no_logs_or_exceptions_is_an_invocation_event() {
        let lines = invocation_lines(
            r#"{"outcome":"ok","scriptName":"shop-orders","scriptVersion":{"id":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"},"eventTimestamp":1788000009000,"event":{"request":{"url":"https://shop.example.com/orders/42?private=1","method":"POST","headers":{}},"response":{"status":201}},"logs":[],"exceptions":[],"diagnosticsChannelEvents":[]}"#,
            "bare-request",
        );
        assert_eq!(
            lines,
            [
                r#"{"event":"invocation","worker":"shop-orders","context":"shop.orders","outcome":"ok","method":"POST","route":"/orders/:id","status":201,"at":1788000009000,"version":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"}"#
            ]
        );
    }

    #[test]
    fn a_non_http_invocation_with_nothing_logged_is_an_invocation_event() {
        let lines = invocation_lines(
            r#"{"outcome":"ok","scriptName":"shop-orders","eventTimestamp":1788000010000,"event":{"queue":"shop-intake","batchSize":3},"logs":[],"exceptions":[]}"#,
            "bare-queue",
        );
        assert_eq!(
            lines,
            [
                r#"{"event":"invocation","worker":"shop-orders","context":"shop.orders","outcome":"ok","method":null,"route":null,"status":null,"at":1788000010000}"#
            ]
        );
    }

    #[test]
    fn an_invocation_with_logs_or_exceptions_yields_the_invocation_and_those_events() {
        for (raw, tag, kinds) in [
            (
                r#"{"outcome":"ok","eventTimestamp":1,"event":{"request":{"url":"https://x/","method":"GET"},"response":{"status":200}},"logs":[{"timestamp":2,"level":"info","message":["hi"]}],"exceptions":[]}"#,
                "with-log",
                vec!["invocation", "log"],
            ),
            (
                r#"{"outcome":"exception","eventTimestamp":1,"event":{"request":{"url":"https://x/","method":"GET"}},"logs":[],"exceptions":[{"name":"Error","message":"boom","timestamp":2}]}"#,
                "with-exception",
                vec!["invocation", "exception"],
            ),
            (
                r#"{"outcome":"unknown","eventTimestamp":1,"event":{"type":"overload","message":"Tail is overloaded"},"logs":[],"exceptions":[]}"#,
                "tail-info",
                vec!["tail_info"],
            ),
        ] {
            let lines = invocation_lines(raw, tag);
            let found: Vec<&str> = lines
                .iter()
                .map(|l| l.split('"').nth(3).unwrap_or(""))
                .collect();
            assert_eq!(found, kinds, "{tag}: {lines:?}");
        }
    }

    /// #5392: every recorded message that is an invocation yields exactly one `invocation`, first;
    /// the tail-info message, which is about the tail, yields none.
    #[test]
    fn every_recorded_invocation_yields_exactly_one_invocation_event() {
        let dir = scratch("every-invocation");
        let events = fixture_events_with_invocations(&dir, "shop.orders");
        let _ = std::fs::remove_dir_all(&dir);
        for (i, message) in events.iter().enumerate() {
            let count = message
                .iter()
                .filter(|e| matches!(e, TailEvent::Invocation { .. }))
                .count();
            let tail_info = message
                .iter()
                .any(|e| matches!(e, TailEvent::TailInfo { .. }));
            assert_eq!(count, usize::from(!tail_info), "message {i}: {message:?}");
            if count == 1 {
                assert!(matches!(message[0], TailEvent::Invocation { .. }), "{i}");
            }
        }
    }

    #[test]
    fn events_can_select_the_invocation_kind() {
        let only = TailShape {
            events: vec![TailEventKind::Invocation],
            ..TailShape::default()
        };
        let bare = TailEvent::Invocation {
            worker: "w".into(),
            context: "c".into(),
            outcome: None,
            method: None,
            route: None,
            status: None,
            at: None,
            version: None,
        };
        assert!(bare.clone().shaped(&only).is_some());
        let log_only = TailShape {
            events: vec![TailEventKind::Log],
            ..TailShape::default()
        };
        assert!(bare.shaped(&log_only).is_none());
    }

    /// #5049: the deployed version, when the message carries `scriptVersion`, is on its log,
    /// request and exception events; with none the key is absent (every recorded-shape message).
    /// The message with it is the fixture's SYNTHETIC last one.
    #[test]
    fn events_carry_the_deployed_version_when_wrangler_reports_one() {
        let dir = scratch("version");
        let events = fixture_events(&dir, "shop.orders");
        let _ = std::fs::remove_dir_all(&dir);
        let lines: Vec<String> = events[7].iter().map(tail_event_line).collect();
        assert_eq!(lines.len(), 3, "{lines:?}");
        for (line, kind) in lines.iter().zip(["log", "request", "exception"]) {
            assert!(
                line.starts_with(&format!(r#"{{"event":"{kind}""#)),
                "{line}"
            );
            assert!(
                line.ends_with(r#""version":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"}"#),
                "{line}"
            );
        }
        for earlier in &events[..7] {
            for event in earlier {
                assert!(
                    !tail_event_line(event).contains(r#""version""#),
                    "no scriptVersion, no version key"
                );
            }
        }
    }

    #[test]
    fn a_trace_marker_names_the_member_context_of_a_group() {
        let dir = scratch("group-marker");
        let events = fixture_events(&dir, "shop.orders");
        let _ = std::fs::remove_dir_all(&dir);
        let TailEvent::Log { context, .. } = &events[2][0] else {
            panic!("a log event");
        };
        assert_eq!(context, "shop.billing", "the marker names the member");
        let TailEvent::Log { context, .. } = &events[0][0] else {
            panic!("a log event");
        };
        assert_eq!(context, "shop.orders", "no marker keeps the run's context");
    }

    #[test]
    fn without_a_requested_context_a_group_is_named_by_its_worker() {
        let dir = scratch("group-context");
        let worker = dir.join("workers").join("shop-orders");
        std::fs::write(
            worker.join(bynk_emit::INSPECT_MEMBERS_FILE),
            r#"{"members":[{"context":"shop.orders","classes":["Cart"]},{"context":"shop.billing","classes":["Ledger"]}]}"#,
        )
        .unwrap();
        // Two members and no `--context`: the Worker's own name, not one member's.
        assert_eq!(resolved_context("shop-orders", None, &dir), "shop.orders");
        std::fs::write(
            worker.join(bynk_emit::INSPECT_MEMBERS_FILE),
            r#"{"members":[{"context":"shop.billing","classes":["Ledger"]}]}"#,
        )
        .unwrap();
        // A lone member names the context; a requested one always wins.
        assert_eq!(resolved_context("shop-orders", None, &dir), "shop.billing");
        assert_eq!(
            resolved_context("shop-orders", Some("shop-orders"), &dir),
            "shop.orders"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_route_is_reported_as_its_most_specific_declared_pattern() {
        let routes = shapes();
        assert_eq!(routes.shape("GET", "/orders/recent"), "/orders/recent");
        assert_eq!(routes.shape("get", "/orders/9"), "/orders/:id");
        assert_eq!(routes.shape("GET", "/files/a/b/c"), "/files/*key");
        assert_eq!(routes.shape("GET", "/files"), "/files/*key");
        assert_eq!(routes.shape("DELETE", "/orders/9"), UNMATCHED_ROUTE);
        assert_eq!(routes.shape("GET", "/orders/9/extra"), UNMATCHED_ROUTE);
    }

    #[test]
    fn tailed_lines_get_bynk_frames() {
        let dir = std::env::temp_dir().join(format!("bynk-tail-{}", std::process::id()));
        let worker = dir.join("workers").join("shop");
        std::fs::create_dir_all(&worker).unwrap();
        std::fs::write(
            worker.join("handlers.ts.map"),
            r#"{"version":3,"file":"h.ts","sources":["/p/src/a.bynk"],"mappings":";AASA"}"#,
        )
        .unwrap();
        let rewriter = Rewriter::new(&dir);
        let classifier = Mutex::new(Classifier::default());
        let input = "Error: boom\n    at http_GET (handlers.ts:2:1)\nplain\n";
        let mut got = Vec::new();
        forward_lines(input.as_bytes(), "shop", &rewriter, &classifier, |l, _| {
            got.push(l.to_string())
        });
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            got,
            [
                "Error: boom",
                "    at http_GET (/p/src/a.bynk:10:1)",
                "plain"
            ]
        );
    }
}
