//! The calculation: a cost model, the assumptions and the prices, to a monthly forecast.

use std::collections::{BTreeMap, BTreeSet};

use bynk_syntax::cron::fires_per_month;
use serde::{Deserialize, Serialize};

use super::assume::{Assumptions, Range, Value};
use super::meter;
use super::model::{CostModel, EntryPoint, Section, Step};
use super::price::PriceTable;

/// The memory an agent is billed for while it is active, in GB: 128 MB.
const AGENT_GB: f64 = 0.128;
/// How much of a month's logs are held at once: they are kept for seven days.
const LOG_MONTHS_KEPT: f64 = 7.0 / 30.0;

/// Quantities by meter.
pub type Usage = BTreeMap<String, Range>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    /// The month's bill for this project: the subscription, and usage past the allowances.
    pub total: Range,
    pub subscription: f64,
    pub meters: Vec<MeterLine>,
    /// The routes, schedules and other handlers, dearest first.
    pub entries: Vec<EntryLine>,
    /// Values `forecast.toml` needs, each left out of the total. Not empty means "at least".
    pub missing: Vec<Missing>,
    /// Paid products the project uses and the forecast doesn't price, with the entries that do.
    pub not_priced: BTreeMap<String, BTreeSet<String>>,
    /// Names in `forecast.toml` that the project doesn't have.
    pub unknown: Vec<String>,
    /// What the compiler could not follow.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeterLine {
    pub meter: String,
    pub label: String,
    pub quantity: Range,
    pub included: f64,
    /// Used elsewhere on the account.
    pub other: f64,
    pub cost: Range,
}

impl MeterLine {
    /// How much of the allowance is used, by the project's highest figure and the account's other
    /// use.
    pub fn share_of_included(&self) -> f64 {
        (self.quantity.high + self.other) / self.included
    }

    /// How many times this project's use (at its highest) could grow within the allowance.
    pub fn room(&self) -> f64 {
        (self.included - self.other).max(0.0) / self.quantity.high
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntryLine {
    pub section: Section,
    pub key: String,
    /// Runs in a month; `None` when it is missing.
    pub runs: Option<Range>,
    /// Its share of the usage past the allowances.
    pub cost: Range,
    /// Its usage at list price, as if nothing were included: what to compare entries by.
    pub list_price: Range,
    pub usage: Usage,
}

/// A value to add: where it goes in `forecast.toml`, and what it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Missing {
    pub section: String,
    pub key: String,
    pub value: String,
}

/// Work out a month. `Err` names a value that can't be worked out.
pub fn forecast(
    model: &CostModel,
    assumed: &Assumptions,
    prices: &PriceTable,
) -> Result<Forecast, String> {
    let mut calc = Calc {
        model,
        assumed,
        missing: BTreeSet::new(),
        not_priced: BTreeMap::new(),
        used: BTreeSet::new(),
        entry: String::new(),
        running: Vec::new(),
        counted: BTreeMap::new(),
    };
    let mut total_usage = Usage::new();
    let mut entries = Vec::new();
    for entry in &model.entries {
        let (runs, usage) = calc.entry(entry)?;
        add(&mut total_usage, &usage, Range::exact(1.0));
        entries.push((entry.section, entry.key.clone(), runs, usage));
    }
    for (key, a_call) in std::mem::take(&mut calc.counted) {
        let calls = calc.calls_given(&key)?.unwrap_or(Range::ZERO);
        let mut usage = Usage::new();
        add(&mut usage, &a_call, calls);
        add(&mut total_usage, &usage, Range::exact(1.0));
        entries.push((Section::Capabilities, key, Some(calls), usage));
    }
    let storage = calc.storage(&total_usage)?;
    add(&mut total_usage, &storage, Range::exact(1.0));

    let mut unknown = calc.unknown();
    for (section, names) in [
        ("account", assumed.account.keys()),
        ("storage", assumed.storage.keys()),
    ] {
        let absent = names.filter(|n| !prices.meters.contains_key(*n));
        unknown.extend(absent.map(|n| format!("{section}.{n}")));
    }

    let mut meters = Vec::new();
    for (name, quantity) in &total_usage {
        let Some(price) = prices.meters.get(name) else {
            return Err(format!("the price table has no `meters.{name}`"));
        };
        let other = match assumed.account.get(name) {
            Some(value) => at("account", name, assumed.eval(value))?.high,
            None => 0.0,
        };
        meters.push(MeterLine {
            meter: name.clone(),
            label: price.label.clone(),
            quantity: *quantity,
            included: price.included,
            other,
            cost: price.cost(*quantity, other),
        });
    }
    let mut lines: Vec<EntryLine> = entries
        .into_iter()
        .map(|(section, key, runs, usage)| {
            let mut cost = Range::ZERO;
            let mut list_price = Range::ZERO;
            for (name, quantity) in &usage {
                list_price = list_price.plus(prices.meters[name].list_price(*quantity));
                if let Some(m) = meters.iter().find(|m| m.meter == *name) {
                    cost.low += share(quantity.low, m.quantity.low) * m.cost.low;
                    cost.high += share(quantity.high, m.quantity.high) * m.cost.high;
                }
            }
            EntryLine {
                section,
                key,
                runs,
                cost,
                list_price,
                usage,
            }
        })
        .collect();
    lines.sort_by(|a, b| b.list_price.high.total_cmp(&a.list_price.high));
    let total = meters
        .iter()
        .fold(Range::exact(prices.subscription), |t, m| t.plus(m.cost));
    Ok(Forecast {
        total,
        subscription: prices.subscription,
        meters,
        entries: lines,
        missing: calc.missing.into_iter().collect(),
        not_priced: calc.not_priced,
        unknown,
        notes: model.notes.clone(),
    })
}

fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part / whole } else { 0.0 }
}

/// Name the value an error is about.
fn at<T>(section: &str, key: &str, result: Result<T, String>) -> Result<T, String> {
    result.map_err(|e| format!("`{section}.{key}`: {e}"))
}

/// Add `times` of `more` to `usage`.
fn add(usage: &mut Usage, more: &Usage, times: Range) {
    for (name, quantity) in more {
        let slot = usage.entry(name.clone()).or_insert(Range::ZERO);
        *slot = slot.plus(quantity.times(times));
    }
}

struct Calc<'a> {
    model: &'a CostModel,
    assumed: &'a Assumptions,
    missing: BTreeSet<Missing>,
    not_priced: BTreeMap<String, BTreeSet<String>>,
    /// The section and key of each name in `forecast.toml` that something looked up.
    used: BTreeSet<(&'static str, String)>,
    /// The entry being worked out.
    entry: String,
    /// The operations being worked out, to end one that calls itself.
    running: Vec<&'a str>,
    /// What a call uses, for each `[capabilities]` key that gives the month's calls.
    counted: BTreeMap<String, Usage>,
}

impl<'a> Calc<'a> {
    fn missing(&mut self, section: &str, key: &str, value: &str) {
        self.missing.insert(Missing {
            section: section.to_string(),
            key: key.to_string(),
            value: value.to_string(),
        });
    }

    /// A value for a run: the entry's own, or the default for all.
    fn per_run(
        &mut self,
        own: Option<&Value>,
        default: Option<&Value>,
        name: &str,
    ) -> Result<Range, String> {
        match own.or(default) {
            Some(value) => at("defaults", name, self.assumed.eval(value)),
            None => {
                self.missing("defaults", "", name);
                Ok(Range::ZERO)
            }
        }
    }

    /// An entry's runs in a month, and what they use.
    fn entry(&mut self, entry: &'a EntryPoint) -> Result<(Option<Range>, Usage), String> {
        self.entry = entry.key.clone();
        let assumed = self.assumed;
        let section = entry.section.name();
        self.used.insert((section, entry.key.clone()));
        let mut bound = false;
        let (runs, cpu, log) = match entry.section {
            Section::Schedules => {
                let own = assumed.schedules.get(&entry.key);
                let cron = own.and_then(|s| s.cron.as_ref()).or(entry.cron.as_ref());
                let cron = cron.map_or("", String::as_str);
                let Some(fires) = fires_per_month(cron) else {
                    return Err(format!(
                        "`schedules.{}`: `{cron}` is not a schedule Cloudflare accepts",
                        entry.key
                    ));
                };
                (
                    Some(Range::exact(fires)),
                    own.and_then(|s| s.cpu_ms.as_ref()),
                    own.and_then(|s| s.log_bytes.as_ref()),
                )
            }
            Section::Routes | Section::Handlers | Section::Capabilities => {
                let own = match entry.section {
                    Section::Routes => assumed.routes.get(&entry.key),
                    _ => assumed.handlers.get(&entry.key),
                };
                let own_bound = own.and_then(|e| e.service_binding);
                if entry.section == Section::Routes {
                    bound = own_bound
                        .or(assumed.defaults.service_binding)
                        .unwrap_or(false);
                } else if own_bound.is_some() {
                    return Err(format!(
                        "`{section}.\"{}\"`: `service_binding` is for a route",
                        entry.key
                    ));
                }
                let own_runs = own.and_then(|e| e.per_month.as_ref());
                let runs = match own_runs.or(assumed.defaults.per_month.as_ref()) {
                    Some(value) => Some(at(section, &entry.key, assumed.eval(value))?),
                    None => {
                        self.missing(section, &entry.key, "per_month");
                        None
                    }
                };
                (
                    runs,
                    own.and_then(|e| e.cpu_ms.as_ref()),
                    own.and_then(|e| e.log_bytes.as_ref()),
                )
            }
        };
        let mut a_run = self.steps(&entry.steps)?;
        // A call through a service binding costs its CPU time, and no request.
        if entry.billed_request && !bound {
            use_more(&mut a_run, meter::WORKERS_REQUESTS, Range::exact(1.0));
        }
        let cpu = self.per_run(cpu, assumed.defaults.cpu_ms.as_ref(), "cpu_ms")?;
        use_more(&mut a_run, meter::WORKERS_CPU_MS, cpu);
        let log = self.per_run(log, assumed.defaults.log_bytes.as_ref(), "log_bytes")?;
        use_more(&mut a_run, meter::LOG_GB, log.map(|b| b / 1e9));
        let mut usage = Usage::new();
        add(&mut usage, &a_run, runs.unwrap_or(Range::ZERO));
        Ok((runs, usage))
    }

    fn steps(&mut self, steps: &'a [Step]) -> Result<Usage, String> {
        let mut usage = Usage::new();
        for step in steps {
            match step {
                Step::Use { meter, amount } => use_more(&mut usage, meter, *amount),
                Step::Call {
                    capability,
                    op,
                    meter,
                } => {
                    let a_call = Usage::from([(meter.clone(), Range::exact(1.0))]);
                    self.call(capability, op, a_call, &mut usage)?;
                }
                Step::Statement {
                    capability,
                    op,
                    writes,
                } => {
                    let read = self.rows(capability, op, "rows_read")?;
                    let mut a_call = Usage::from([(meter::D1_ROWS_READ.to_string(), read)]);
                    if *writes {
                        let written = self.rows(capability, op, "rows_written")?;
                        a_call.insert(meter::D1_ROWS_WRITTEN.to_string(), written);
                    }
                    self.call(capability, op, a_call, &mut usage)?;
                }
                Step::Run { operation } => self.run(operation, &mut usage)?,
                Step::Repeat { key, steps } => {
                    let each = self.steps(steps)?;
                    self.used.insert(("loops", key.clone()));
                    let assumed = self.assumed;
                    let own = assumed.loops.get(key).and_then(|l| l.size.as_ref());
                    match own.or(assumed.defaults.list_size.as_ref()) {
                        Some(size) => {
                            let size = at("loops", key, assumed.eval(size))?;
                            add(&mut usage, &each, size);
                        }
                        None => self.missing("loops", key, "size"),
                    }
                }
                Step::OneOf { branches } => {
                    let mut each = Vec::new();
                    for branch in branches {
                        each.push(self.steps(branch)?);
                    }
                    let names: BTreeSet<&String> = each.iter().flat_map(|u| u.keys()).collect();
                    for name in names {
                        let of = |u: &Usage| u.get(name).copied().unwrap_or(Range::ZERO);
                        let amount = Range {
                            low: each.iter().map(|u| of(u).low).fold(f64::INFINITY, f64::min),
                            high: each.iter().map(|u| of(u).high).fold(0.0, f64::max),
                        };
                        use_more(&mut usage, name, amount);
                    }
                }
                Step::NotPriced { product } => {
                    let by = self.not_priced.entry(product.clone()).or_default();
                    by.insert(self.entry.clone());
                }
            }
        }
        Ok(usage)
    }

    fn run(&mut self, name: &'a str, usage: &mut Usage) -> Result<(), String> {
        let Some(operation) = self.model.operations.get(name) else {
            return Err(format!("the cost model has no operation `{name}`"));
        };
        if operation.agent {
            use_more(usage, meter::AGENT_REQUESTS, Range::exact(1.0));
            let ms = self.assumed.defaults.agent_ms.as_ref();
            let active = self.per_run(None, ms, "agent_ms")?;
            let gb_seconds = active.map(|ms| ms / 1000.0 * AGENT_GB);
            use_more(usage, meter::AGENT_GB_SECONDS, gb_seconds);
        }
        // One that calls itself is counted once: nothing says how deep it goes.
        if self.running.contains(&name) {
            return Ok(());
        }
        self.running.push(name);
        let inside = self.steps(&operation.steps)?;
        self.running.pop();
        add(usage, &inside, Range::exact(1.0));
        Ok(())
    }

    /// The month's calls `[capabilities]` gives for a key, if it does.
    fn calls_given(&self, key: &str) -> Result<Option<Range>, String> {
        let given = self.assumed.capabilities.get(key);
        match given.and_then(|c| c.per_month.as_ref()) {
            Some(value) => at("capabilities", key, self.assumed.eval(value)).map(Some),
            None => Ok(None),
        }
    }

    /// One call to a platform capability: part of the run, unless `[capabilities]` gives the
    /// month's calls.
    fn call(
        &mut self,
        capability: &str,
        op: &str,
        a_call: Usage,
        usage: &mut Usage,
    ) -> Result<(), String> {
        let own = format!("{capability}.{op}");
        for key in [own.as_str(), capability] {
            self.used.insert(("capabilities", key.to_string()));
        }
        for key in [own.as_str(), capability] {
            if self.calls_given(key)?.is_none() {
                continue;
            }
            let before = self.counted.insert(key.to_string(), a_call.clone());
            if before.is_some_and(|before| before != a_call) {
                return Err(format!(
                    "`capabilities.{key}`: its operations use different things, so give each its own \
                     `per_month`, such as `capabilities.\"{own}\"`"
                ));
            }
            return Ok(());
        }
        add(usage, &a_call, Range::exact(1.0));
        Ok(())
    }

    /// The rows a D1 statement touches: the operation's own figure, or the capability's.
    fn rows(&mut self, capability: &str, op: &str, what: &str) -> Result<Range, String> {
        let assumed = self.assumed;
        let own = format!("{capability}.{op}");
        for key in [own.as_str(), capability] {
            let Some(statement) = assumed.capabilities.get(key) else {
                continue;
            };
            let value = match what {
                "rows_read" => &statement.rows_read,
                _ => &statement.rows_written,
            };
            if let Some(value) = value {
                return at("capabilities", key, assumed.eval(value));
            }
        }
        self.missing("capabilities", capability, what);
        Ok(Range::ZERO)
    }

    /// Stored gigabytes: as given, missing for a store the project uses, and logs from the month's.
    fn storage(&mut self, usage: &Usage) -> Result<Usage, String> {
        let mut storage = Usage::new();
        for (name, value) in &self.assumed.storage {
            if name.ends_with("_storage_gb") {
                let gb = at("storage", name, self.assumed.eval(value))?;
                storage.insert(name.clone(), gb);
            }
        }
        for (used, stored) in [
            (meter::AGENT_ROWS_WRITTEN, meter::AGENT_STORAGE_GB),
            (meter::D1_ROWS_READ, meter::D1_STORAGE_GB),
            (meter::KV_READS, meter::KV_STORAGE_GB),
            (meter::KV_WRITES, meter::KV_STORAGE_GB),
        ] {
            if usage.contains_key(used) && !storage.contains_key(stored) {
                self.missing("storage", "", stored);
            }
        }
        if let Some(written) = usage.get(meter::LOG_GB) {
            storage
                .entry(meter::LOG_STORAGE_GB.to_string())
                .or_insert(written.map(|gb| gb * LOG_MONTHS_KEPT));
        }
        Ok(storage)
    }

    /// The names in `forecast.toml` nothing looked up: usually code that has changed since.
    fn unknown(&self) -> Vec<String> {
        let a = self.assumed;
        let named = (a.routes.keys().map(|k| ("routes", k)))
            .chain(a.schedules.keys().map(|k| ("schedules", k)))
            .chain(a.handlers.keys().map(|k| ("handlers", k)))
            .chain(a.loops.keys().map(|k| ("loops", k)))
            .chain(a.capabilities.keys().map(|k| ("capabilities", k)));
        named
            .filter(|(section, key)| !self.used.contains(&(*section, key.to_string())))
            .map(|(section, key)| format!("{section}.\"{key}\""))
            .collect()
    }
}

fn use_more(usage: &mut Usage, name: &str, amount: Range) {
    let slot = usage.entry(name.to_string()).or_insert(Range::ZERO);
    *slot = slot.plus(amount);
}

#[cfg(test)]
mod tests {
    use super::super::model::cost_model;
    use super::*;

    const MANIFEST: &str = r#"[project]
name = "shop"
version = "0.1.0"

[unstable]
allow = ["bynk.cloudflare.Queue"]
"#;

    const SRC: &str = r#"context shop

consumes bynk.cloudflare { D1, Kv, Queue }

capability Orders = D1
capability Jobs = Queue @name("jobs")
capability Pages = Kv

capability Greeter {
  fn greet(id: String) -> Effect[()]
}

provides Greeter = PageGreeter given Pages {
  fn greet(id: String) -> Effect[()] {
    let _ <- Pages.put(id, "hello")
    ()
  }
}

agent Basket {
  key id: String

  store total: Cell[Int]
  store lines: Map[String, Int]
  store seen: Set[String]

  on call size() -> Effect[Int] {
    total
  }

  on call add(line: String) -> Effect[Int] {
    do lines.put(line, 1)
    do total.update((n) => n + 1)
    1
  }
}

service api from http by v: Visitor {
  on GET("/basket/:id") (id: String) -> Effect[HttpResult[Int]] {
    let basket = Basket(id)
    let n <- basket.size()
    Ok(n)
  }

  on POST("/basket/:id") (id: String) -> Effect[HttpResult[Int]] given Pages, Greeter {
    let known <- Pages.get(id)
    match known {
      Some(_) => {
        let n <- Basket(id).add("one")
        Ok(n)
      }
      None => {
        do Greeter.greet(id)
        Ok(0)
      }
    }
  }
}

service nightly from cron {
  on schedule("0 6 * * *") () -> Effect[Result[(), String]] given Orders, Jobs {
    let ids = ["a", "b"]
    let _ <- Orders.run("DELETE FROM carts", [])
    do Jobs.send("done")
    let _ <- ids.traverse((id) => Basket(id).size())
    Ok(())
  }
}
"#;

    /// The fixture's model, with the steps this file's tests rely on checked by the compiler.
    fn model(name: &str) -> CostModel {
        let root =
            std::env::temp_dir().join(format!("bynk-forecast-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("bynk.toml"), MANIFEST).unwrap();
        std::fs::write(root.join("src/shop.bynk"), SRC).unwrap();
        let roots = crate::AnalysisRoots::Project(root.clone());
        let mut sources = crate::testkit::read_project_sources(&roots);
        sources.insert(root.join("bynk.toml"), MANIFEST.to_string());
        let analysis = crate::diagnose_project_with(&roots, &sources, &crate::SchemaLock::Off);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!analysis.files.is_empty());
        let errors: Vec<_> = analysis
            .files
            .iter()
            .flat_map(|f| &f.diagnostics)
            .filter(|d| d.severity == bynk_syntax::error::Severity::Error)
            .map(|d| d.error.message.clone())
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
        cost_model(&analysis)
    }

    fn exact(low: f64, high: f64) -> Range {
        Range { low, high }
    }

    fn run(model: &CostModel, file: &str) -> Forecast {
        let assumed = Assumptions::parse(file, None).unwrap();
        forecast(model, &assumed, &PriceTable::shipped()).unwrap()
    }

    fn entry<'f>(f: &'f Forecast, key: &str) -> &'f EntryLine {
        f.entries.iter().find(|e| e.key == key).unwrap()
    }

    const FILE: &str = r#"
[usage]
visits = 1000

[defaults]
cpu_ms = [5, 10]
agent_ms = 100
log_bytes = 1000

[routes."GET /basket/:id"]
per_month = "visits"

[routes."POST /basket/:id"]
per_month = "visits / 10"

[loops."nightly.ids"]
size = 50

[capabilities.Orders]
rows_read = 20
rows_written = 2

[storage]
agent_storage_gb = 1
d1_storage_gb = 1
kv_storage_gb = 1
"#;

    #[test]
    fn a_run_is_followed_through_agents_providers_branches_and_lists() {
        let f = run(&model("follow"), FILE);
        assert_eq!(f.missing, []);
        assert_eq!(f.unknown, Vec::<String>::new());

        let get = entry(&f, "GET /basket/:id");
        assert_eq!(get.runs, Some(Range::exact(1000.0)));
        assert_eq!(get.usage["workers_requests"], Range::exact(1000.0));
        assert_eq!(get.usage["workers_cpu_ms"], exact(5000.0, 10_000.0));
        assert_eq!(get.usage["agent_requests"], Range::exact(1000.0));
        // 0.1 seconds of 128 MB, a thousand times.
        assert!((get.usage["agent_gb_seconds"].high - 12.8).abs() < 1e-9);
        assert!(
            !get.usage.contains_key("agent_rows_written"),
            "it only reads"
        );

        // One branch calls the agent, and the other writes a page through a provider.
        let post = entry(&f, "POST /basket/:id");
        assert_eq!(post.usage["kv_reads"], Range::exact(100.0));
        assert_eq!(post.usage["agent_requests"], exact(0.0, 100.0));
        assert_eq!(post.usage["kv_writes"], exact(0.0, 100.0));
        // The agent's own record, and the entry it puts, with the count when it is a new one.
        assert_eq!(post.usage["agent_rows_written"], exact(0.0, 300.0));

        let nightly = entry(&f, "nightly");
        let nights = 1461.0 / 48.0;
        assert_eq!(nightly.runs, Some(Range::exact(nights)));
        assert_eq!(nightly.usage["agent_requests"], Range::exact(nights * 50.0));
        assert_eq!(nightly.usage["d1_rows_read"], Range::exact(nights * 20.0));
        assert_eq!(nightly.usage["d1_rows_written"], Range::exact(nights * 2.0));
        assert_eq!(
            f.not_priced["Queues"],
            BTreeSet::from(["nightly".to_string()])
        );
        // All within the allowances.
        assert_eq!(f.total, Range::exact(5.0));
    }

    #[test]
    fn past_the_allowances_the_entries_share_the_cost() {
        let f = run(
            &model("cost"),
            &FILE.replace("visits = 1000", "visits = 100_000_000"),
        );
        let line = |name: &str| f.meters.iter().find(|m| m.meter == name).unwrap();
        // 110 million requests and a few: 100 million past the allowance, at $0.30 a million.
        assert!((line("workers_requests").cost.high - 30.0).abs() < 1e-3);
        assert!((line("agent_requests").cost.low - 15.0).abs() < 1e-3);
        let sum = |of: fn(&EntryLine) -> f64| f.entries.iter().map(of).sum::<f64>();
        // Storage belongs to no entry. Here only the logs' is past its allowance.
        let shared = |t: f64| t - 5.0 - line("log_storage_gb").cost.high;
        assert!((sum(|e| e.cost.low) - shared(f.total.low)).abs() < 1e-6);
        assert!((sum(|e| e.cost.high) - shared(f.total.high)).abs() < 1e-6);
        assert_eq!(f.entries[0].key, "GET /basket/:id", "the dearest is first");
    }

    #[test]
    fn a_value_that_is_missing_is_named_and_left_out() {
        let f = run(&model("missing"), "");
        let missing: Vec<String> = f
            .missing
            .iter()
            .map(|m| format!("{}/{}/{}", m.section, m.key, m.value))
            .collect();
        assert_eq!(
            missing,
            [
                "capabilities/Orders/rows_read",
                "capabilities/Orders/rows_written",
                "defaults//agent_ms",
                "defaults//cpu_ms",
                "defaults//log_bytes",
                "loops/nightly.ids/size",
                "routes/GET /basket/:id/per_month",
                "routes/POST /basket/:id/per_month",
                "storage//agent_storage_gb",
                "storage//d1_storage_gb",
                "storage//kv_storage_gb",
            ]
        );
        assert_eq!(entry(&f, "GET /basket/:id").runs, None);
        assert!(
            entry(&f, "nightly").runs.is_some(),
            "a schedule says how often it runs"
        );
    }

    #[test]
    fn a_default_stands_in_for_what_is_not_listed() {
        let f = run(
            &model("defaults"),
            "[defaults]\nper_month = 10\nlist_size = 3\n[routes.\"GET /basket/:id\"]\nper_month = 7\n",
        );
        assert_eq!(entry(&f, "GET /basket/:id").runs, Some(Range::exact(7.0)));
        assert_eq!(entry(&f, "POST /basket/:id").runs, Some(Range::exact(10.0)));
        let nights = 1461.0 / 48.0;
        assert_eq!(
            entry(&f, "nightly").usage["agent_requests"],
            Range::exact(nights * 3.0)
        );
    }

    #[test]
    fn a_route_called_through_a_service_binding_is_not_billed_as_a_request() {
        let model = model("bound");
        let bound = FILE.replace("[defaults]", "[defaults]\nservice_binding = true");
        let f = run(&model, &bound);
        let get = entry(&f, "GET /basket/:id");
        assert!(!get.usage.contains_key("workers_requests"));
        assert_eq!(get.usage["workers_cpu_ms"], exact(5000.0, 10_000.0));
        // A schedule is started by Cloudflare, whatever calls the routes.
        assert_eq!(
            entry(&f, "nightly").usage["workers_requests"],
            Range::exact(1461.0 / 48.0)
        );
        // One route can differ from the default.
        let public = "[routes.\"GET /basket/:id\"]";
        let f = run(
            &model,
            &bound.replace(public, &format!("{public}\nservice_binding = false")),
        );
        assert_eq!(
            entry(&f, "GET /basket/:id").usage["workers_requests"],
            Range::exact(1000.0)
        );
        assert!(
            !entry(&f, "POST /basket/:id")
                .usage
                .contains_key("workers_requests")
        );
    }

    #[test]
    fn only_a_route_takes_a_service_binding() {
        let model: CostModel = serde_json::from_str(
            r#"{
              "entries": [{ "key": "paid", "section": "handlers", "billed_request": true,
                            "steps": [] }],
              "operations": {},
              "notes": []
            }"#,
        )
        .unwrap();
        let handler = "[handlers.paid]\nper_month = 1\nservice_binding = true\n";
        let assumed = Assumptions::parse(handler, None).unwrap();
        let e = forecast(&model, &assumed, &PriceTable::shipped()).unwrap_err();
        assert!(e.contains("`service_binding` is for a route"), "{e}");
        // The default is about the routes, so a handler is billed as before.
        let default = "[defaults]\nper_month = 1\nservice_binding = true\n";
        let f = run(&model, default);
        assert_eq!(
            entry(&f, "paid").usage["workers_requests"],
            Range::exact(1.0)
        );
    }

    #[test]
    fn a_months_calls_to_a_capability_replace_the_count_from_the_code() {
        let model = model("counted");
        let f = run(
            &model,
            &format!("{FILE}\n[capabilities.\"Pages.put\"]\nper_month = 40\n"),
        );
        assert!(
            !entry(&f, "POST /basket/:id")
                .usage
                .contains_key("kv_writes")
        );
        assert_eq!(
            entry(&f, "Pages.put").usage["kv_writes"],
            Range::exact(40.0)
        );
        assert_eq!(
            entry(&f, "POST /basket/:id").usage["kv_reads"],
            Range::exact(100.0)
        );
        // A read and a write are billed apart, so one figure for both says nothing.
        let both = format!("{FILE}\n[capabilities.Pages]\nper_month = 40\n");
        let assumed = Assumptions::parse(&both, None).unwrap();
        let e = forecast(&model, &assumed, &PriceTable::shipped()).unwrap_err();
        assert!(e.contains("give each its own `per_month`"), "{e}");
    }

    #[test]
    fn a_schedule_can_be_changed_and_a_wrong_one_is_refused() {
        let model = model("schedule");
        let f = run(
            &model,
            &format!("{FILE}\n[schedules]\nnightly = \"0 6 1 * *\"\n"),
        );
        assert_eq!(entry(&f, "nightly").runs, Some(Range::exact(1.0)));
        let wrong = Assumptions::parse("[schedules]\nnightly = \"daily\"\n", None).unwrap();
        let e = forecast(&model, &wrong, &PriceTable::shipped()).unwrap_err();
        assert!(e.contains("`schedules.nightly`"), "{e}");
    }

    #[test]
    fn a_name_the_project_does_not_have_is_reported() {
        let f = run(
            &model("unknown"),
            "[routes.\"GET /gone\"]\nper_month = 1\n[loops.\"nightly.old\"]\nsize = 1\n[account]\nrequests = 1\n",
        );
        assert_eq!(
            f.unknown,
            [
                "routes.\"GET /gone\"",
                "loops.\"nightly.old\"",
                "account.requests"
            ]
        );
    }

    #[test]
    fn a_printed_model_gives_the_same_forecast() {
        let model = model("printed");
        let printed = serde_json::to_string(&model).unwrap();
        let read: CostModel = serde_json::from_str(&printed).unwrap();
        assert_eq!(run(&read, FILE), run(&model, FILE));
    }

    #[test]
    fn an_operation_that_calls_itself_ends() {
        let model: CostModel = serde_json::from_str(
            r#"{
              "entries": [{ "key": "tick", "section": "schedules", "cron": "0 6 1 * *",
                            "billed_request": true,
                            "steps": [{ "step": "run", "operation": "a" }] }],
              "operations": { "a": { "agent": true, "steps": [{ "step": "run", "operation": "a" }] } },
              "notes": []
            }"#,
        )
        .unwrap();
        let f = run(&model, "");
        assert_eq!(entry(&f, "tick").usage["agent_requests"], Range::exact(2.0));
    }
}
