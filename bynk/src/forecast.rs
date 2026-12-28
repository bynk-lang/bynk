//! `bynk forecast` (#5683): what the project will cost on Cloudflare in a month.
//!
//! The files and the report. The cost model, the assumptions, the prices and the calculation are
//! [`bynk_ide::forecast`]'s, which does no I/O.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use bynk_driver::emsg;
use bynk_ide::forecast::calc::{EntryLine, Missing};
use bynk_ide::forecast::model::Section;
use bynk_ide::forecast::price::STALE_AFTER_DAYS;
use bynk_ide::forecast::{
    Assumptions, CostModel, Forecast, PriceTable, Range, cost_model, forecast,
};
use serde_json::json;

use crate::cli::LockArgs;
use crate::openapi::{analyse, errors_of};

const FILE: &str = "forecast.toml";
/// How many entries, and missing values, the report lists without `--all`.
const LISTED: usize = 10;

/// Forecast what the project will cost on Cloudflare in a month.
///
/// Reads the routes, schedules and calls from the code, and what the code
/// can't say (how often a route is called, how long a list is, CPU time) from
/// `forecast.toml` beside `bynk.toml`. Start with `--init`, which writes that
/// file with every value to fill in. A value left out is listed as missing,
/// never guessed, and the total then reads "at least".
///
/// Covers Workers, agents, D1, KV, email and logs at Cloudflare's list prices
/// on the Workers Paid plan, and names any other paid product the project
/// uses. It reads no account and makes no request to Cloudflare. The project
/// must check clean.
#[derive(clap::Args, Debug)]
pub struct ForecastArgs {
    /// Project directory (or any path inside it). Defaults to the current
    /// directory.
    #[arg(default_value = ".")]
    pub input: PathBuf,
    /// Forecast this scenario of `forecast.toml` instead of the file as
    /// written.
    #[arg(long, value_name = "NAME")]
    pub scenario: Option<String>,
    /// Write a `forecast.toml` with a place for each value the project needs,
    /// and stop. An existing file is left alone.
    #[arg(long, conflicts_with_all = ["scenario", "all", "format", "prices"])]
    pub init: bool,
    /// List every route, schedule and missing value, not only the first ten.
    #[arg(long)]
    pub all: bool,
    /// Output format. `json` holds the cost model, the assumptions and the
    /// prices with the result, so another tool can work it out again.
    #[arg(long, value_enum, default_value_t = FormatArg::Text)]
    pub format: FormatArg,
    /// Use this price table instead of the one shipped with `bynk`.
    #[arg(long, value_name = "FILE")]
    pub prices: Option<PathBuf>,
    #[command(flatten)]
    pub lock: LockArgs,
}

/// `bynk forecast --format`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum FormatArg {
    Text,
    Json,
}

/// `bynk forecast` on the project at `root`: the month's forecast, or the file to fill in.
pub fn run(root: &Path, args: &ForecastArgs) -> ExitCode {
    if args.init {
        return init(root);
    }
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

fn report(root: &Path, args: &ForecastArgs) -> Result<String, String> {
    let path = root.join(FILE);
    if !path.exists() {
        return Err(format!(
            "no `{FILE}` in `{}`; `bynk forecast --init` writes one to fill in",
            root.display()
        ));
    }
    let assumed = Assumptions::parse(&read(&path)?, args.scenario.as_deref())
        .map_err(|e| format!("`{FILE}`: {e}"))?;
    let prices = match &args.prices {
        Some(path) => {
            PriceTable::parse(&read(path)?).map_err(|e| format!("`{}`: {e}", path.display()))?
        }
        None => PriceTable::shipped(),
    };
    let model = model_of(root)?;
    let forecast = forecast(&model, &assumed, &prices).map_err(|e| format!("`{FILE}`: {e}"))?;
    let age = prices.age_in_days(now());
    if age > STALE_AFTER_DAYS {
        emsg!(
            "bynk: warning: these prices were read {age} days ago; update `bynk`, or pass `--prices`"
        );
    }
    for name in &forecast.unknown {
        emsg!("bynk: warning: `{FILE}` has `{name}`, which this project doesn't");
    }
    if args.format == FormatArg::Json {
        let document = json!({
            "scenario": args.scenario,
            "currency": "USD",
            "forecast": forecast,
            "model": model,
            "assumptions": assumed,
            "prices": prices,
        });
        return Ok(format!("{document:#}\n"));
    }
    Ok(text(&forecast, &assumed, &prices, args))
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read `{}`: {e}", path.display()))
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

fn model_of(root: &Path) -> Result<CostModel, String> {
    let analysis = analyse(root);
    let errors = errors_of(&analysis);
    if !errors.is_empty() {
        return Err(format!(
            "the project has errors; fix them first (`bynk check`):\n  {}",
            errors.join("\n  ")
        ));
    }
    let model = cost_model(&analysis);
    if model.entries.is_empty() {
        return Err(
            "the project has no route, schedule or other handler that something outside it starts"
                .to_string(),
        );
    }
    Ok(model)
}

// ---------------------------------------------------------------------
// The report
// ---------------------------------------------------------------------

fn text(f: &Forecast, assumed: &Assumptions, prices: &PriceTable, args: &ForecastArgs) -> String {
    let mut out = String::new();
    let least = match f.missing.is_empty() {
        true => "",
        false => "at least ",
    };
    let _ = writeln!(
        out,
        "Cloudflare, a month{}: {least}{}",
        match &args.scenario {
            Some(name) => format!(", scenario `{name}`"),
            None => String::new(),
        },
        dollars(f.total)
    );
    let _ = writeln!(
        out,
        "US dollars before tax, Workers Paid plan (${:.2} of it), prices read {}.",
        f.subscription, prices.checked
    );

    let used: Vec<_> = f.meters.iter().filter(|m| m.quantity.high > 0.0).collect();
    if !used.is_empty() {
        let mut rows = vec![row(["Product", "Use", "Of allowance", "Cost"])];
        for m in &used {
            rows.push(row([
                &m.label,
                &amount(m.quantity),
                &percent(m.share_of_included()),
                &dollars(m.cost),
            ]));
        }
        table(&mut out, &rows);
        let next = used
            .iter()
            .filter(|m| m.room() > 1.0 && m.included > 0.0)
            .min_by(|a, b| a.room().total_cmp(&b.room()));
        if let Some(m) = next {
            let _ = writeln!(
                out,
                "Next allowance to run out: {}, at {} times this use.",
                m.label,
                number(m.room())
            );
        }
    }

    let listed = if args.all { usize::MAX } else { LISTED };
    let running: Vec<&EntryLine> = f.entries.iter().filter(|e| e.runs.is_some()).collect();
    if !running.is_empty() {
        let mut rows = vec![row(["Started by", "Runs", "List price", "Cost"])];
        for e in running.iter().take(listed) {
            rows.push(row([
                &started_by(e),
                &e.runs.map_or(String::new(), amount),
                &dollars(e.list_price),
                &dollars(e.cost),
            ]));
        }
        table(&mut out, &rows);
        out.push_str("\"List price\" is what its use would cost with nothing included.\n");
        more(&mut out, running.len(), listed);
    }

    if !f.missing.is_empty() {
        let _ = writeln!(out, "\nMissing from `{FILE}`, so left out of the total:");
        for m in f.missing.iter().take(listed) {
            let _ = writeln!(out, "  {}", missing(m));
        }
        more(&mut out, f.missing.len(), listed);
    }
    if !f.not_priced.is_empty() {
        out.push_str("\nUsed and not priced here:\n");
        for (product, by) in &f.not_priced {
            let by: Vec<&str> = by.iter().map(String::as_str).collect();
            let rest = match by.len() {
                0..=3 => String::new(),
                n => format!(" and {} more", n - 3),
            };
            let _ = writeln!(
                out,
                "  {product}: {}{rest}",
                by[..by.len().min(3)].join(", ")
            );
        }
    }
    assumptions(&mut out, assumed);
    if !f.notes.is_empty() {
        out.push_str("\nNot counted:\n");
        for note in &f.notes {
            let _ = writeln!(out, "  {note}");
        }
    }
    out
}

/// The values the figures rest on, and what the calculation takes for granted.
fn assumptions(out: &mut String, a: &Assumptions) {
    out.push_str("\nAssumed:\n");
    for (name, value) in &a.usage {
        let _ = writeln!(out, "  {name}: {value}");
    }
    let defaults = [
        ("CPU time a run, ms", &a.defaults.cpu_ms),
        ("time an agent is active a call, ms", &a.defaults.agent_ms),
        ("logs a run, bytes", &a.defaults.log_bytes),
        ("runs of a route not listed", &a.defaults.per_month),
        ("items in a list not listed", &a.defaults.list_size),
    ];
    for (name, value) in defaults {
        if let Some(value) = value {
            let _ = writeln!(out, "  {name}: {value}");
        }
    }
    if a.defaults.service_binding == Some(true) {
        out.push_str("  no request charge (service binding): routes, unless listed here\n");
    }
    for (route, entry) in &a.routes {
        let charge = match entry.service_binding {
            Some(true) => "no request charge (service binding)",
            Some(false) => "request charge",
            None => continue,
        };
        let _ = writeln!(out, "  {charge}: {route}");
    }
    for (name, value) in &a.account {
        let _ = writeln!(out, "  used elsewhere on the account, {name}: {value}");
    }
    out.push_str("  a range covers every branch the code could take, and each `?` succeeds\n");
}

fn missing(m: &Missing) -> String {
    match (m.section.as_str(), m.key.as_str()) {
        (section, "") => format!("[{section}] {}", m.value),
        (section, key) => format!("[{section}.{}] {}", toml_key(key), m.value),
    }
}

fn started_by(e: &EntryLine) -> String {
    match e.section {
        Section::Routes => e.key.clone(),
        Section::Schedules => format!("schedule {}", e.key),
        Section::Handlers => format!("handler {}", e.key),
        Section::Capabilities => format!("{}, all calls", e.key),
    }
}

fn more(out: &mut String, all: usize, listed: usize) {
    if all > listed {
        let _ = writeln!(out, "  and {} more (`--all` lists them)", all - listed);
    }
}

fn row(cells: [&str; 4]) -> [String; 4] {
    cells.map(str::to_string)
}

/// Aligned columns: the first to the left, the numbers to the right.
fn table(out: &mut String, rows: &[[String; 4]]) {
    let width = |i: usize| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let widths = [width(0), width(1), width(2), width(3)];
    out.push('\n');
    for r in rows {
        let _ = write!(out, "  {:<1$}", r[0], widths[0]);
        for i in 1..4 {
            let _ = write!(out, "  {:>1$}", r[i], widths[i]);
        }
        out.push('\n');
    }
}

/// `$5.00`, or `$5.00 to $7.50` for a range that shows as one.
fn dollars(r: Range) -> String {
    let one = |n: f64| match n > 0.0 && n < 0.005 {
        true => "<$0.01".to_string(),
        false => {
            let text = format!("{n:.2}");
            let (whole, cents) = text.split_at(text.len() - 3);
            format!("${}{cents}", thousands(whole))
        }
    };
    between(one(r.low), one(r.high))
}

fn amount(r: Range) -> String {
    between(number(r.low), number(r.high))
}

fn between(low: String, high: String) -> String {
    if low == high {
        high
    } else {
        format!("{low} to {high}")
    }
}

fn percent(share: f64) -> String {
    match share < 0.01 {
        true => "<1%".to_string(),
        false if share < 10.0 => format!("{:.0}%", share * 100.0),
        false => format!("{} times", number(share)),
    }
}

/// Digits with a comma between each three.
fn thousands(digits: &str) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Three significant figures: `1,240`, `3.2 million`.
fn number(n: f64) -> String {
    let short = |n: f64| {
        let text = match n {
            n if n >= 100.0 => format!("{n:.0}"),
            n if n >= 10.0 => format!("{n:.1}"),
            n => format!("{n:.2}"),
        };
        match text.contains('.') {
            true => text.trim_end_matches('0').trim_end_matches('.').to_string(),
            false => text,
        }
    };
    match n {
        n if n >= 999.5e6 => format!("{} billion", short(n / 1e9)),
        n if n >= 999_500.0 => format!("{} million", short(n / 1e6)),
        n if n >= 999.5 => thousands(&format!("{n:.0}")),
        n if n > 0.0 && n < 0.005 => "<0.01".to_string(),
        n => short(n),
    }
}

// ---------------------------------------------------------------------
// `--init`
// ---------------------------------------------------------------------

/// `bynk forecast --init`: write a `forecast.toml` with a place for each value.
fn init(root: &Path) -> ExitCode {
    let path = root.join(FILE);
    let written = model_of(root).and_then(|model| {
        // `create_new`: never over a file someone has filled in.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    format!("`{}` is already there; it is left as it is", path.display())
                } else {
                    format!("cannot write `{}`: {e}", path.display())
                }
            })?;
        std::io::Write::write_all(&mut file, starter(&model)?.as_bytes())
            .map_err(|e| format!("cannot write `{}`: {e}", path.display()))
    });
    match written {
        Ok(()) => {
            println!(
                "Wrote {}. Fill in the values, then run `bynk forecast`.",
                path.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            emsg!("bynk: error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The sections with a value for each name, and what the starter file says of each.
const STARTER_SECTIONS: [(&str, &str); 4] = [
    ("routes", "How often each route is called."),
    ("handlers", "How often each of these runs."),
    (
        "loops",
        "How many items each list has, on average. Its calls run once for each.",
    ),
    (
        "capabilities",
        "The rows an average D1 statement reads and writes. For any platform capability,\n\
         # `per_month` replaces the calls counted from the code: a month's emails, say.",
    ),
];

/// The starter file: every value an empty one is missing, as a comment to fill in.
fn starter(model: &CostModel) -> Result<String, String> {
    let empty = forecast(model, &Assumptions::default(), &PriceTable::shipped())?;
    let mut out = String::from(
        "# What `bynk forecast` can't read from the code. Uncomment a line and give it a value: a\n\
         # number, a range such as [5, 15], or an expression over [usage] such as \"20 * users\".\n\
         # A line left as a comment is reported as missing.\n\
         \n\
         [usage]\n\
         # users = 1000\n\
         \n\
         # For each run of a route, schedule or other handler, unless it has its own `cpu_ms` or\n\
         # `log_bytes` below. `agent_ms` is how long an agent is active for one call. `per_month`\n\
         # and `list_size` stand in for every route and list below that is left as a comment.\n\
         [defaults]\n\
         # per_month =\n\
         # list_size =\n\
         # When only another Worker of yours calls the routes, through a service binding, Cloudflare\n\
         # doesn't bill those calls as requests.\n\
         # service_binding = true\n",
    );
    let of = |section: &str| -> Vec<&Missing> {
        let matching = empty.missing.iter().filter(|m| m.section == section);
        matching.collect()
    };
    for m in of("defaults") {
        let _ = writeln!(out, "# {} =", m.value);
    }
    for (section, about) in STARTER_SECTIONS {
        let wanted = of(section);
        if wanted.is_empty() {
            continue;
        }
        let _ = writeln!(out, "\n# {about}");
        let mut keys = BTreeSet::new();
        for m in &wanted {
            if keys.insert(&m.key) {
                let _ = writeln!(out, "[{section}.{}]", toml_key(&m.key));
            }
            let _ = writeln!(out, "# {} =", m.value);
        }
    }
    let stored = of("storage");
    if !stored.is_empty() {
        out.push_str("\n# Gigabytes stored, on average over the month.\n[storage]\n");
        for m in stored {
            let _ = writeln!(out, "# {} =", m.value);
        }
    }
    out.push_str(
        "\n# What the account's other projects use in a month: they share the allowances.\n\
         [account]\n\
         # workers_requests =\n\
         \n\
         # `bynk forecast --scenario growth` changes the values it names.\n\
         # [scenarios.growth]\n\
         # users = 10_000\n",
    );
    Ok(out)
}

/// A key as TOML writes it: bare when it can be.
fn toml_key(key: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    match !key.is_empty() && key.chars().all(bare) {
        true => key.to_string(),
        false => toml::Value::String(key.to_string()).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_three_figures() {
        for (n, text) in [
            (0.0, "0"),
            (0.001, "<0.01"),
            (0.5, "0.5"),
            (12.34, "12.3"),
            (100.0, "100"),
            (999.0, "999"),
            (1240.4, "1,240"),
            (87_660.0, "87,660"),
            (999_999.0, "1 million"),
            (3_210_000.0, "3.21 million"),
            (25e9, "25 billion"),
        ] {
            assert_eq!(number(n), text);
        }
    }

    #[test]
    fn a_range_that_shows_as_one_figure_is_one_figure() {
        let range = |low, high| Range { low, high };
        assert_eq!(dollars(range(5.0, 5.001)), "$5.00");
        assert_eq!(dollars(Range::exact(1_234_567.891)), "$1,234,567.89");
        assert_eq!(dollars(range(0.0, 0.001)), "$0.00 to <$0.01");
        assert_eq!(amount(range(2.0, 3.0)), "2 to 3");
    }

    #[test]
    fn a_key_is_quoted_only_when_toml_needs_it() {
        assert_eq!(toml_key("nightly"), "nightly");
        assert_eq!(toml_key("GET /me"), "\"GET /me\"");
        let odd = "f.xs.filter((x) => x != \"a\")";
        let parsed: toml::Table = format!("{} = 1", toml_key(odd)).parse().unwrap();
        assert!(parsed.contains_key(odd));
    }
}
