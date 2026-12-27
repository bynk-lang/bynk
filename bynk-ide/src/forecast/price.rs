//! The Cloudflare price table: shipped with the toolchain, dated, and replaceable.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::assume::Range;

/// How old the shipped table may be before the command warns.
pub const STALE_AFTER_DAYS: i64 = 90;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceTable {
    /// The day the prices were read from Cloudflare's pages, `YYYY-MM-DD`.
    pub checked: String,
    /// The plan's monthly charge, whatever is used.
    pub subscription: f64,
    pub meters: BTreeMap<String, Price>,
}

/// One product's price: `included` a month for the account, then `price` for each `unit`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub label: String,
    pub included: f64,
    pub unit: f64,
    pub price: f64,
    /// Whether Cloudflare rounds what is past the allowance up to a whole `unit`.
    #[serde(default)]
    pub whole_units: bool,
    pub source: String,
}

impl PriceTable {
    /// The table this toolchain ships.
    pub fn shipped() -> PriceTable {
        PriceTable::parse(include_str!("prices.toml")).expect("the shipped price table is valid")
    }

    pub fn parse(text: &str) -> Result<PriceTable, String> {
        let table: PriceTable = toml::from_str(text).map_err(|e| e.to_string())?;
        if days(&table.checked).is_none() {
            return Err(format!(
                "`checked` is `{}`, not a date such as 2026-12-27",
                table.checked
            ));
        }
        for (name, p) in &table.meters {
            let valid = |n: f64| n.is_finite() && n >= 0.0;
            if !valid(p.included) || !valid(p.price) || !valid(p.unit) || p.unit == 0.0 {
                return Err(format!(
                    "`meters.{name}` needs `included` and `price` of 0 or more, and a `unit` above 0"
                ));
            }
        }
        Ok(table)
    }

    /// How many days before `now`, in seconds since 1970, the prices were read.
    pub fn age_in_days(&self, now: u64) -> i64 {
        let today = days("1970-01-01").unwrap_or(0) + (now / 86_400) as i64;
        today - days(&self.checked).unwrap_or(today)
    }
}

impl Price {
    /// What `quantity` adds to the bill when `other` is already used on the account.
    pub fn cost(&self, quantity: Range, other: f64) -> Range {
        let past = |q: f64| {
            let units = (q - self.included).max(0.0) / self.unit;
            let billed = if self.whole_units {
                units.ceil()
            } else {
                units
            };
            billed * self.price
        };
        quantity.map(|q| past(other + q) - past(other))
    }

    /// What `quantity` would cost with no allowance: a weight for comparing entries.
    pub fn list_price(&self, quantity: Range) -> Range {
        quantity.map(|q| q / self.unit * self.price)
    }
}

/// A `YYYY-MM-DD` date as a day number.
fn days(date: &str) -> Option<i64> {
    let mut parts = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Years counted from March, so a leap day is a year's last.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    Some(365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_table_prices_every_meter_the_model_uses() {
        use super::super::meter::*;
        let table = PriceTable::shipped();
        for name in [
            WORKERS_REQUESTS,
            WORKERS_CPU_MS,
            AGENT_REQUESTS,
            AGENT_GB_SECONDS,
            AGENT_ROWS_WRITTEN,
            AGENT_STORAGE_GB,
            D1_ROWS_READ,
            D1_ROWS_WRITTEN,
            D1_STORAGE_GB,
            KV_READS,
            KV_WRITES,
            KV_DELETES,
            KV_LISTS,
            KV_STORAGE_GB,
            EMAILS,
            LOG_GB,
            LOG_STORAGE_GB,
        ] {
            assert!(table.meters.contains_key(name), "{name}");
        }
        assert_eq!(table.meters.len(), 17);
    }

    #[test]
    fn the_allowance_is_free_and_the_account_shares_it() {
        let price = &PriceTable::shipped().meters["workers_requests"];
        let cost = |q: f64, other: f64| price.cost(Range::exact(q), other).high;
        assert_eq!(cost(10e6, 0.0), 0.0);
        assert!((cost(12e6, 0.0) - 0.60).abs() < 1e-9);
        // Another project has used 9 of the 10 million: 1 million of ours is free.
        assert!((cost(3e6, 9e6) - 0.60).abs() < 1e-9);
        // It has used them all, and pays for its own.
        assert!((cost(1e6, 20e6) - 0.30).abs() < 1e-9);
    }

    #[test]
    fn agent_time_past_the_allowance_is_billed_by_the_whole_unit() {
        let price = &PriceTable::shipped().meters["agent_gb_seconds"];
        let cost = |q: f64, other: f64| price.cost(Range::exact(q), other).high;
        assert_eq!(cost(400_000.0, 0.0), 0.0);
        // Cloudflare's own example: 500,000 billable GB-s are billed as a million.
        assert_eq!(cost(900_000.0, 0.0), 12.50);
        assert_eq!(cost(1_400_001.0, 0.0), 25.0);
        // The unit another project has already started is paid for.
        assert_eq!(cost(100_000.0, 900_000.0), 0.0);
    }

    #[test]
    fn a_tables_age_is_counted_in_days() {
        let mut table = PriceTable::shipped();
        let mut age = |checked: &str, now| {
            table.checked = checked.to_string();
            table.age_in_days(now)
        };
        // 1 January 2027, 09:00 UTC.
        assert_eq!(age("2026-12-27", 1_798_794_000), 5);
        assert_eq!(age("2027-01-01", 1_798_794_000), 0);
        assert_eq!(age("2024-02-28", 1_798_794_000), 1038);
        assert_eq!(age("1970-01-01", 86_400 * 3), 3);
    }

    #[test]
    fn a_replacement_table_is_checked() {
        let bad = "checked = \"soon\"\nsubscription = 5\n[meters]\n";
        assert!(PriceTable::parse(bad).unwrap_err().contains("not a date"));
        let zero = "checked = \"2026-12-27\"\nsubscription = 5\n[meters.emails]\nlabel = \"Emails\"\nincluded = 0\nunit = 0\nprice = 1\nsource = \"\"\n";
        assert!(
            PriceTable::parse(zero)
                .unwrap_err()
                .contains("meters.emails")
        );
    }
}
