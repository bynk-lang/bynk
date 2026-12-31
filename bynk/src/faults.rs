//! `bynk faults`: the faults a project's copy of Bynk Faults has collected.
//!
//! A client of its read-only API (`/api/v1`, bynk-lang/faults). The API's text comes from what
//! deployed Workers threw, so `clean` takes control characters out of all of it before it
//! reaches a terminal.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bynk_driver::emsg;
use bynk_project::faults::{faults_origin, try_read_faults_url};
use serde::Deserialize;
use serde_json::Value;

const KEY: &str = "BYNK_FAULTS_KEY";

/// List the faults of the project's deployed Workers.
///
/// Reads them from the project's copy of Bynk Faults
/// (github.com/bynk-lang/faults), each at its `.bynk` line. Set its
/// address as `[faults] url` in `bynk.toml`, and its read key as
/// `BYNK_FAULTS_KEY` in the environment. Give a fault's number to see its
/// stack and its latest sightings.
///
/// It only reads: mark a fault as fixed on its page. Experimental: the command
/// and its output may change in any release.
#[derive(clap::Args, Debug)]
pub struct FaultsArgs {
    /// The number of one fault to show. Lists the open faults without it.
    pub id: Option<u64>,
    /// Project directory (or any path inside it). Defaults to the current
    /// directory.
    #[arg(long, value_name = "PATH", default_value = ".")]
    pub project: PathBuf,
    /// Read this copy of Bynk Faults instead of the one `bynk.toml` names.
    #[arg(long, value_name = "URL")]
    pub url: Option<String>,
    /// List only this Worker's faults.
    #[arg(long, value_name = "NAME", conflicts_with = "id")]
    pub worker: Option<String>,
    /// List faults marked as fixed or ignored too.
    #[arg(long, conflicts_with = "id")]
    pub all: bool,
    /// Show the fault's message too. It can hold your users' data.
    #[arg(long, requires = "id")]
    pub message: bool,
    /// Output format. `json` is Bynk Faults' own answer, with nothing taken out of its text.
    #[arg(long, value_enum, default_value_t = FormatArg::Text)]
    pub format: FormatArg,
}

/// `bynk faults --format`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum FormatArg {
    Text,
    Json,
}

/// `bynk faults` in the project at `root`, if there is one.
pub fn run(root: Option<&Path>, args: &FaultsArgs) -> ExitCode {
    match report(root, args) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            emsg!("bynk: error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn report(root: Option<&Path>, args: &FaultsArgs) -> Result<String, String> {
    let origin = match &args.url {
        Some(url) => faults_origin(url).map_err(|e| format!("`--url` {e}"))?,
        None => origin_of(root, &args.project)?,
    };
    let key = std::env::var(KEY)
        .ok()
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "set `{KEY}` to the read key of {origin}; `./deploy.sh <folder> --new-read-key` in Bynk Faults makes one"
            )
        })?;
    let mut query: Vec<(&str, &str)> = Vec::new();
    if let Some(worker) = &args.worker {
        query.push(("worker", worker));
    }
    if args.all {
        query.push(("all", "true"));
    }
    if args.message {
        query.push(("message", "true"));
    }
    let path = match args.id {
        Some(id) => format!("/api/v1/faults/{id}"),
        None => "/api/v1/faults".to_string(),
    };
    let answer = get(&origin, &path, &query, key.trim(), args.id)?;
    if args.format == FormatArg::Json {
        return Ok(format!("{answer:#}\n"));
    }
    let unread = |e| format!("{origin} answered in a form this `bynk` can't read: {e}");
    let now = millis(SystemTime::now());
    if args.id.is_some() {
        let detail: Detail = serde_json::from_value(answer).map_err(unread)?;
        Ok(detail_text(&detail, now))
    } else {
        let list: List = serde_json::from_value(answer).map_err(unread)?;
        Ok(list_text(&list, args, now))
    }
}

fn origin_of(root: Option<&Path>, project: &Path) -> Result<String, String> {
    let root = root.ok_or_else(|| {
        format!(
            "no `bynk.toml` found in `{}` or above; run from a project, or pass `--url`",
            project.display()
        )
    })?;
    try_read_faults_url(root)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            "`bynk.toml` doesn't say where the project's Bynk Faults is; add it, or pass `--url`:\n\n  [faults]\n  url = \"https://faults.example.com\"".to_string()
        })
}

fn get(
    origin: &str,
    path: &str,
    query: &[(&str, &str)],
    key: &str,
    id: Option<u64>,
) -> Result<Value, String> {
    let mut response = crate::cloudflare::rest::agent()?
        .get(format!("{origin}{path}"))
        .query_pairs(query.iter().copied())
        .header("Authorization", format!("Bearer {key}"))
        .config()
        // The key is for this address only, and a redirect is a sign-in page.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .call()
        .map_err(|e| format!("could not reach {origin}: {e}"))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("could not read the answer from {origin}: {e}"))?;
    match status {
        200 => serde_json::from_str(&body)
            .map_err(|_| format!("{origin} answered with something other than Bynk Faults' JSON; is that its address?")),
        401 => Err(format!("{origin} refused the key in `{KEY}`")),
        404 => Err(match id {
            Some(id) => format!(
                "{origin} has no fault {id}, or its read-only API is off (`./deploy.sh <folder> --new-read-key` turns it on)"
            ),
            None => format!(
                "the read-only API is off at {origin}: it needs a Bynk Faults later than 0.1.0, and `./deploy.sh <folder> --new-read-key` turns it on"
            ),
        }),
        300..=399 | 403 => Err(format!(
            "{origin} is behind a sign-in page, such as Cloudflare Access, which this command can't pass (HTTP {status})"
        )),
        503 => Err(format!("the database of {origin} did not answer; try again in a minute")),
        _ => Err(format!("{origin} answered HTTP {status}")),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fault {
    id: u64,
    url: String,
    state: String,
    worker: String,
    context: String,
    handler: String,
    kind: String,
    place: Option<Place>,
    sightings: u64,
    first_seen: String,
    last_seen: String,
    version: Option<String>,
    built_from: Option<String>,
}

#[derive(Deserialize)]
struct Place {
    file: String,
    line: u64,
    #[serde(rename = "fn")]
    function: String,
    url: Option<String>,
}

#[derive(Deserialize)]
struct List {
    site: String,
    faults: Vec<Fault>,
    more: bool,
    workers: Vec<Worker>,
    troubles: Vec<Trouble>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Worker {
    name: String,
    last_heard: String,
}

#[derive(Deserialize)]
struct Trouble {
    detail: String,
    latest: String,
}

#[derive(Deserialize)]
struct Detail {
    fault: Fault,
    places: Vec<Place>,
    latest: Vec<Sighting>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct Sighting {
    at: String,
    version: Option<String>,
    trace: Option<String>,
}

fn list_text(list: &List, args: &FaultsArgs, now: i128) -> String {
    let mut out = String::new();
    // First, because the list may be missing a fault.
    for t in &list.troubles {
        let _ = writeln!(
            out,
            "Bynk Faults itself had trouble {}: {}",
            ago(&t.latest, now),
            clean(&t.detail)
        );
    }
    if !list.troubles.is_empty() {
        out.push('\n');
    }
    let what = if args.all { "fault" } else { "open fault" };
    let count = match list.faults.len() {
        0 => format!("No {what}s"),
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    };
    let only = args
        .worker
        .as_ref()
        .map_or(String::new(), |w| format!(" of {w}"));
    let _ = writeln!(out, "{count}{only} at {}", clean(&list.site));
    for f in &list.faults {
        let state = if f.state == "Open" {
            String::new()
        } else {
            format!(" ({})", clean(&f.state).to_lowercase())
        };
        let _ = writeln!(out, "\n  {}  {}{state}{}", f.id, clean(&f.kind), handler(f));
        let _ = writeln!(
            out,
            "     {}, {}, latest {}",
            place(f),
            times(f.sightings),
            ago(&f.last_seen, now)
        );
    }
    if list.more {
        let _ = writeln!(out, "\nThere may be more: these are the latest.");
    }
    if list.workers.is_empty() {
        let so = if list.faults.is_empty() {
            ", so this doesn't mean that all is well"
        } else {
            ""
        };
        let _ = writeln!(out, "\nNo Worker has been heard from yet{so}.");
    } else {
        let heard: Vec<String> = list
            .workers
            .iter()
            .map(|w| format!("{} {}", clean(&w.name), ago(&w.last_heard, now)))
            .collect();
        let _ = writeln!(out, "\nHeard from: {}", heard.join(", "));
    }
    if !list.faults.is_empty() {
        let _ = writeln!(out, "`bynk faults <number>` shows one.");
    }
    out
}

fn detail_text(d: &Detail, now: i128) -> String {
    let f = &d.fault;
    let mut out = String::new();
    let _ = writeln!(out, "{}{}", clean(&f.kind), handler(f));
    let _ = writeln!(
        out,
        "{}, {} since {}, latest {}",
        clean(&f.state),
        times(f.sightings),
        clean(&f.first_seen),
        ago(&f.last_seen, now)
    );
    if let Some(message) = &d.message {
        out.push('\n');
        for line in message.lines() {
            let _ = writeln!(out, "  {}", clean(line));
        }
    }
    out.push('\n');
    if d.places.is_empty() {
        let _ = writeln!(out, "No `.bynk` line is known for it.");
    }
    for p in &d.places {
        let _ = writeln!(
            out,
            "  {}:{} {}",
            clean(&p.file),
            p.line,
            clean(&p.function)
        );
        if let Some(url) = &p.url {
            let _ = writeln!(out, "    {}", clean(url));
        }
    }
    out.push('\n');
    let _ = writeln!(out, "Worker:  {}", clean(&f.worker));
    if let Some(version) = &f.version {
        let _ = writeln!(out, "Version: {}", clean(version));
    }
    if let Some(commit) = &f.built_from {
        let _ = writeln!(out, "Commit:  {}", clean(commit));
    }
    let _ = writeln!(out, "Page:    {}", clean(&f.url));
    if !d.latest.is_empty() {
        let _ = writeln!(out, "\nLatest sightings:");
        for s in &d.latest {
            let mut line = clean(&s.at);
            if let Some(version) = &s.version {
                let _ = write!(line, "  version {}", clean(version));
            }
            if let Some(trace) = &s.trace {
                let _ = write!(line, "  trace {}", clean(trace));
            }
            let _ = writeln!(out, "  {line}");
        }
    }
    out
}

/// ` in shop.api GET /orders/:id`, or nothing when it isn't known.
fn handler(f: &Fault) -> String {
    let name = clean(format!("{} {}", f.context, f.handler).trim());
    if name.is_empty() {
        name
    } else {
        format!(" in {name}")
    }
}

/// Its `.bynk` line, or the Worker when it has none.
fn place(f: &Fault) -> String {
    match &f.place {
        Some(p) => format!("{}:{}", clean(&p.file), p.line),
        None => clean(&f.worker),
    }
}

fn times(n: u64) -> String {
    if n == 1 {
        "once".to_string()
    } else {
        format!("{n} times")
    }
}

/// `text` with each control character, and each that changes the direction of text, as a space:
/// nothing in it can drive the terminal or reorder a line.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if drives_terminal(c) { ' ' } else { c })
        .collect()
}

fn drives_terminal(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn millis(at: SystemTime) -> i128 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |d| i128::try_from(d.as_millis()).unwrap_or(0))
}

/// How long before `now` an RFC 3339 time was, in words; the time itself when it isn't one.
fn ago(at: &str, now: i128) -> String {
    use time::format_description::well_known::Rfc3339;
    let Ok(then) = time::OffsetDateTime::parse(at, &Rfc3339) else {
        return clean(at);
    };
    match (now - then.unix_timestamp_nanos() / 1_000_000) / 60_000 {
        i128::MIN..=0 => "just now".to_string(),
        m @ 1..=59 => format!("{m} min ago"),
        m @ 60..=2879 => format!("{} h ago", m / 60),
        m => format!("{} days ago", m / 1440),
    }
}
