//! `forecast.toml`: the numbers the compiler can't know, and the scenarios that change them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A quantity between two bounds; an exact one has them equal.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub low: f64,
    pub high: f64,
}

impl Range {
    pub const ZERO: Range = Range::exact(0.0);

    pub const fn exact(n: f64) -> Range {
        Range { low: n, high: n }
    }

    /// Both bounds through `f`, which must not decrease.
    pub fn map(self, f: impl Fn(f64) -> f64) -> Range {
        Range {
            low: f(self.low),
            high: f(self.high),
        }
    }

    pub fn plus(self, other: Range) -> Range {
        Range {
            low: self.low + other.low,
            high: self.high + other.high,
        }
    }

    /// The product, for bounds that may be negative while an expression is worked out.
    pub fn times(self, other: Range) -> Range {
        Range::over([
            self.low * other.low,
            self.low * other.high,
            self.high * other.low,
            self.high * other.high,
        ])
    }

    fn over(ends: [f64; 4]) -> Range {
        Range {
            low: ends.iter().copied().fold(f64::INFINITY, f64::min),
            high: ends.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        }
    }
}

/// A value as written: a number, an expression over `[usage]` (`"20 * members"`), or a range of
/// two of either.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Number(f64),
    Expr(String),
    Between(Box<Value>, Box<Value>),
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Number(n) => write!(f, "{n}"),
            Value::Expr(e) => write!(f, "{e}"),
            Value::Between(a, b) => write!(f, "{a} to {b}"),
        }
    }
}

/// The file's sections, with a scenario already applied.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Assumptions {
    /// Named amounts for the expressions, such as `members`.
    pub usage: BTreeMap<String, Value>,
    pub defaults: Defaults,
    /// By route, `GET /me`.
    pub routes: BTreeMap<String, Entry>,
    /// By schedule. The compiler knows how often each runs; `cron` tries another.
    pub schedules: BTreeMap<String, Schedule>,
    /// Handlers started by a queue, an event, an email or a WebSocket.
    pub handlers: BTreeMap<String, Entry>,
    /// The lists that repeat a call, `reminders.members`.
    pub loops: BTreeMap<String, Loop>,
    /// What the calls to a platform capability come to, by capability (`Orders`) or operation
    /// (`Orders.run`).
    pub capabilities: BTreeMap<String, Capability>,
    /// Stored gigabytes, by meter (`agent_storage_gb`).
    pub storage: BTreeMap<String, Value>,
    /// What else the account uses in a month, by meter.
    pub account: BTreeMap<String, Value>,
}

/// The values used where a route, schedule or list has none of its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Defaults {
    /// Runs of a route or other handler. A schedule's are known.
    pub per_month: Option<Value>,
    pub cpu_ms: Option<Value>,
    pub log_bytes: Option<Value>,
    /// How long an agent is active for one call.
    pub agent_ms: Option<Value>,
    pub list_size: Option<Value>,
    /// Whether another of the account's Workers calls the routes through a service binding, which
    /// Cloudflare doesn't bill as a request.
    pub service_binding: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Entry {
    pub per_month: Option<Value>,
    pub cpu_ms: Option<Value>,
    pub log_bytes: Option<Value>,
    /// In place of the default, for this route. A handler can't have it.
    pub service_binding: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Schedule {
    pub cron: Option<String>,
    pub cpu_ms: Option<Value>,
    pub log_bytes: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Loop {
    pub size: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Capability {
    /// The month's calls, when they are known better than the code shows them: it replaces the
    /// count from the routes and schedules.
    pub per_month: Option<Value>,
    /// The rows a D1 statement touches.
    pub rows_read: Option<Value>,
    pub rows_written: Option<Value>,
}

const SECTIONS: [&str; 8] = [
    "defaults",
    "routes",
    "schedules",
    "handlers",
    "loops",
    "capabilities",
    "storage",
    "account",
];

impl Assumptions {
    /// Read `forecast.toml` with `scenario` applied to it.
    pub fn parse(text: &str, scenario: Option<&str>) -> Result<Assumptions, String> {
        let mut file: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
        let scenarios = match file.remove("scenarios") {
            None => toml::Table::new(),
            Some(toml::Value::Table(t)) => t,
            Some(_) => return Err("`scenarios` must be a table".to_string()),
        };
        spell_out_schedules(&mut file);
        // Every scenario is applied, so a mistake in one shows before it is asked for.
        let mut chosen = None;
        for (name, changes) in &scenarios {
            let applied = apply(&file, changes)
                .and_then(read)
                .map_err(|e| format!("`scenarios.{name}`: {e}"))?;
            if Some(name.as_str()) == scenario {
                chosen = Some(applied);
            }
        }
        match (chosen, scenario) {
            (Some(applied), _) => Ok(applied),
            (None, None) => read(file),
            (None, Some(name)) if scenarios.is_empty() => {
                Err(format!("no scenario `{name}`: the file has none"))
            }
            (None, Some(name)) => {
                let known: Vec<&str> = scenarios.keys().map(String::as_str).collect();
                Err(format!(
                    "no scenario `{name}`: the file has {}",
                    known.join(", ")
                ))
            }
        }
    }

    /// Work out a value. It is an error for one to be negative.
    pub fn eval(&self, value: &Value) -> Result<Range, String> {
        let range = self.eval_in(value, &mut Vec::new())?;
        if !range.low.is_finite() || !range.high.is_finite() {
            return Err(format!("`{value}` is not a finite number"));
        }
        if range.low < 0.0 {
            return Err(format!("`{value}` comes to less than 0"));
        }
        Ok(range)
    }

    fn eval_in(&self, value: &Value, inside: &mut Vec<String>) -> Result<Range, String> {
        match value {
            Value::Number(n) => Ok(Range::exact(*n)),
            Value::Between(low, high) => {
                let (low, high) = (self.eval_in(low, inside)?, self.eval_in(high, inside)?);
                if low.low > high.high {
                    return Err(format!("the range `{value}` runs from high to low"));
                }
                Ok(Range {
                    low: low.low,
                    high: high.high,
                })
            }
            Value::Expr(text) => {
                let mut parser = Parser {
                    text,
                    at: 0,
                    assumptions: self,
                    inside,
                };
                let range = parser.sum()?;
                parser.skip_space();
                if parser.at < text.len() {
                    return Err(format!("`{text}`: unexpected `{}`", &text[parser.at..]));
                }
                Ok(range)
            }
        }
    }
}

fn read(table: toml::Table) -> Result<Assumptions, String> {
    let read: Assumptions = toml::Value::Table(table)
        .try_into()
        .map_err(|e: toml::de::Error| e.to_string().trim().to_string())?;
    for name in read.usage.keys() {
        let mut chars = name.chars();
        let starts = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_');
        if !starts || !chars.all(|c| c.is_alphanumeric() || c == '_') {
            return Err(format!(
                "`usage.{name}`: a name has only letters, digits and `_`, to be used in expressions"
            ));
        }
    }
    Ok(read)
}

/// `schedules.nightly = "0 6 * * *"` is short for `schedules.nightly.cron = …`.
fn spell_out_schedules(table: &mut toml::Table) {
    let Some(toml::Value::Table(schedules)) = table.get_mut("schedules") else {
        return;
    };
    for (_, value) in schedules.iter_mut() {
        if value.is_str() {
            let cron = value.clone();
            *value = toml::Value::Table(toml::Table::from_iter([("cron".to_string(), cron)]));
        }
    }
}

/// A scenario's changes: a section's name changes that section, and any other name is a `[usage]`
/// amount the file already has.
fn apply(file: &toml::Table, changes: &toml::Value) -> Result<toml::Table, String> {
    let toml::Value::Table(changes) = changes else {
        return Err("must be a table".to_string());
    };
    let mut changes = changes.clone();
    spell_out_schedules(&mut changes);
    let mut out = file.clone();
    for (name, value) in changes {
        if SECTIONS.contains(&name.as_str()) || name == "usage" {
            let slot = out
                .entry(name)
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            merge(slot, value);
            continue;
        }
        match out.get_mut("usage").and_then(|u| u.get_mut(&name)) {
            Some(slot) => *slot = value,
            None => return Err(format!("`{name}` is not in `[usage]`")),
        }
    }
    Ok(out)
}

fn merge(slot: &mut toml::Value, value: toml::Value) {
    match (slot, value) {
        (toml::Value::Table(into), toml::Value::Table(from)) => {
            for (key, value) in from {
                match into.get_mut(&key) {
                    Some(slot) => merge(slot, value),
                    None => {
                        into.insert(key, value);
                    }
                }
            }
        }
        (slot, value) => *slot = value,
    }
}

/// `+ - * /`, brackets, numbers (`1_000`, `0.5`) and `[usage]` names, over ranges.
struct Parser<'a> {
    text: &'a str,
    at: usize,
    assumptions: &'a Assumptions,
    /// The names being worked out, to refuse one defined by itself.
    inside: &'a mut Vec<String>,
}

impl Parser<'_> {
    fn skip_space(&mut self) {
        let rest = &self.text[self.at..];
        self.at += rest.len() - rest.trim_start().len();
    }

    fn eat(&mut self, options: &[char]) -> Option<char> {
        self.skip_space();
        let c = self.text[self.at..].chars().next()?;
        options.contains(&c).then(|| {
            self.at += c.len_utf8();
            c
        })
    }

    fn sum(&mut self) -> Result<Range, String> {
        let mut total = self.product()?;
        while let Some(op) = self.eat(&['+', '-']) {
            let sign = if op == '+' { 1.0 } else { -1.0 };
            total = total.plus(self.product()?.times(Range::exact(sign)));
        }
        Ok(total)
    }

    fn product(&mut self) -> Result<Range, String> {
        let mut total = self.atom()?;
        while let Some(op) = self.eat(&['*', '/']) {
            let next = self.atom()?;
            total = if op == '*' {
                total.times(next)
            } else if next.low <= 0.0 && next.high >= 0.0 {
                return Err(format!("`{}` divides by 0", self.text));
            } else {
                total.times(Range {
                    low: 1.0 / next.high,
                    high: 1.0 / next.low,
                })
            };
        }
        Ok(total)
    }

    fn atom(&mut self) -> Result<Range, String> {
        if self.eat(&['(']).is_some() {
            let inner = self.sum()?;
            return match self.eat(&[')']) {
                Some(_) => Ok(inner),
                None => Err(format!("`{}`: a `(` is not closed", self.text)),
            };
        }
        self.skip_space();
        let rest = &self.text[self.at..];
        let word: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
            .collect();
        self.at += word.len();
        if word.is_empty() {
            let found = rest
                .chars()
                .next()
                .map_or("the end".to_string(), |c| format!("`{c}`"));
            return Err(format!(
                "`{}`: expected a number or a name, found {found}",
                self.text
            ));
        }
        if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return match word.replace('_', "").parse() {
                Ok(n) => Ok(Range::exact(n)),
                Err(_) => Err(format!("`{}`: `{word}` is not a number", self.text)),
            };
        }
        let Some(value) = self.assumptions.usage.get(&word) else {
            return Err(format!("`{}`: `{word}` is not in `[usage]`", self.text));
        };
        if self.inside.contains(&word) {
            return Err(format!("`usage.{word}` is defined by itself"));
        }
        self.inside.push(word);
        let range = self.assumptions.eval_in(value, self.inside)?;
        self.inside.pop();
        Ok(range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
[usage]
members = 1000
active = "members * 0.2"

[defaults]
cpu_ms = [5, 15]

[routes."GET /me"]
per_month = "20 * members"

[schedules]
nightly = "0 6 * * *"

[scenarios.growth]
members = 10_000

[scenarios.busy]
schedules.nightly = "0 * * * *"
routes."GET /me".cpu_ms = 40
"#;

    fn eval(usage: &str, expr: &str) -> Result<Range, String> {
        let file = Assumptions::parse(&format!("[usage]\n{usage}"), None)?;
        file.eval(&Value::Expr(expr.to_string()))
    }

    fn exact(usage: &str, expr: &str) -> f64 {
        let range = eval(usage, expr).unwrap();
        assert_eq!(range.low, range.high, "{expr}");
        range.high
    }

    #[test]
    fn expressions_follow_the_usual_order() {
        assert_eq!(exact("", "2 + 3 * 4"), 14.0);
        assert_eq!(exact("", "(2 + 3) * 4 - 1_000 / 100"), 10.0);
        assert_eq!(exact("a = 3\nb = \"a * 2\"", "b + a"), 9.0);
    }

    #[test]
    fn a_range_carries_through_an_expression() {
        let range = |low, high| Ok(Range { low, high });
        assert_eq!(eval("a = [2, 4]", "a * 10"), range(20.0, 40.0));
        assert_eq!(eval("a = [2, 4]", "10 - a"), range(6.0, 8.0));
        assert_eq!(eval("a = [2, 4]", "8 / a"), range(2.0, 4.0));
    }

    #[test]
    fn a_bad_expression_says_what_is_wrong() {
        let fails = |usage: &str, expr: &str, with: &str| {
            let e = eval(usage, expr).unwrap_err();
            assert!(e.contains(with), "{expr}: {e}");
        };
        fails("", "2 *", "found the end");
        fails("", "2 3", "unexpected `3`");
        fails("", "(2", "not closed");
        fails("", "1.2.3", "not a number");
        fails("", "members", "`members` is not in `[usage]`");
        fails("a = \"b\"\nb = \"a\"", "a", "defined by itself");
        fails("a = [0, 2]", "1 / a", "divides by 0");
        fails("a = 2", "1 - a", "less than 0");
        fails("a = [4, 2]", "a", "from high to low");
    }

    #[test]
    fn a_scenario_changes_usage_and_sections_and_keeps_the_rest() {
        let base = Assumptions::parse(FILE, None).unwrap();
        let growth = Assumptions::parse(FILE, Some("growth")).unwrap();
        let per_month = |a: &Assumptions| {
            a.eval(a.routes["GET /me"].per_month.as_ref().unwrap())
                .unwrap()
                .high
        };
        assert_eq!(
            (per_month(&base), per_month(&growth)),
            (20_000.0, 200_000.0)
        );
        assert_eq!(
            growth.eval(&Value::Expr("active".into())).unwrap().high,
            2000.0
        );
        let busy = Assumptions::parse(FILE, Some("busy")).unwrap();
        assert_eq!(busy.schedules["nightly"].cron.as_deref(), Some("0 * * * *"));
        assert_eq!(busy.routes["GET /me"].cpu_ms, Some(Value::Number(40.0)));
        assert_eq!(per_month(&busy), 20_000.0);
    }

    #[test]
    fn a_mistake_in_the_file_is_an_error() {
        let fails = |text: &str, scenario: Option<&str>, with: &str| {
            let e = Assumptions::parse(text, scenario).unwrap_err();
            assert!(e.contains(with), "{e}");
        };
        fails(FILE, Some("grwth"), "the file has busy, growth");
        fails("", Some("growth"), "the file has none");
        fails("[route.x]\nper_month = 1", None, "route");
        fails("[defaults]\ncpu = 1", None, "cpu");
        // A scenario that isn't the one asked for is checked too.
        fails(
            "[usage]\na = 1\n[scenarios.x]\nb = 2",
            None,
            "`scenarios.x`: `b` is not in `[usage]`",
        );
        fails(
            "[usage]\n\"new-members\" = 1",
            None,
            "only letters, digits and `_`",
        );
    }
}
