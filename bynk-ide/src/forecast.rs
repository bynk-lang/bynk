//! `bynk forecast` (#5683): what a project will cost on Cloudflare, per scenario.
//!
//! Four parts, none of which reads a file or the network, so a browser page can use them through
//! `bynk-wasm` as the command does:
//!
//! - [`model`] turns a project's analysis into a [`CostModel`]: each route and schedule with the
//!   steps a run takes, read from the sequence model;
//! - [`assume`] reads `forecast.toml`: what the compiler can't know, and the scenarios;
//! - [`price`] is the dated Cloudflare price table;
//! - [`calc`] puts them together. It takes a `CostModel` as data, so a printed model can be
//!   recalculated without the source.

pub mod assume;
pub mod calc;
pub mod model;
pub mod price;

pub use assume::{Assumptions, Range};
pub use calc::{Forecast, forecast};
pub use model::{CostModel, cost_model};
pub use price::PriceTable;

/// A product of Cloudflare's that is billed by quantity, by the name `forecast.toml` and the
/// price table give it.
pub mod meter {
    pub const WORKERS_REQUESTS: &str = "workers_requests";
    pub const WORKERS_CPU_MS: &str = "workers_cpu_ms";
    pub const AGENT_REQUESTS: &str = "agent_requests";
    pub const AGENT_GB_SECONDS: &str = "agent_gb_seconds";
    pub const AGENT_ROWS_WRITTEN: &str = "agent_rows_written";
    pub const AGENT_STORAGE_GB: &str = "agent_storage_gb";
    pub const D1_ROWS_READ: &str = "d1_rows_read";
    pub const D1_ROWS_WRITTEN: &str = "d1_rows_written";
    pub const D1_STORAGE_GB: &str = "d1_storage_gb";
    pub const KV_READS: &str = "kv_reads";
    pub const KV_WRITES: &str = "kv_writes";
    pub const KV_DELETES: &str = "kv_deletes";
    pub const KV_LISTS: &str = "kv_lists";
    pub const KV_STORAGE_GB: &str = "kv_storage_gb";
    pub const EMAILS: &str = "emails";
    pub const LOG_GB: &str = "log_gb";
    pub const LOG_STORAGE_GB: &str = "log_storage_gb";
}
