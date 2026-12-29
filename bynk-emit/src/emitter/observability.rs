//! #4127: the `[observability]` table of a Worker's `wrangler.toml`.

use super::toml_doc::{TomlBlock, TomlEntry, TomlValue};
use bynk_project::wrangler_keys::WranglerKey;

/// #4127: the `[observability]` table Workers Logs reads: whether the Worker's
/// logs are collected, and the fraction kept. Written into every Worker's
/// `wrangler.toml`, which each named environment inherits.
pub fn observability_block(observability: bynk_project::observability::Observability) -> TomlBlock {
    let mut entries = vec![
        TomlEntry::kv("enabled", TomlValue::Bool(observability.enabled)),
        TomlEntry::kv(
            "head_sampling_rate",
            TomlValue::Float(observability.head_sampling_rate),
        ),
    ];
    // #5719: only when the project says. A deploy whose configuration lacks it turns Issues off.
    if let Some(issues) = observability.issues {
        entries.push(TomlEntry::kv(
            "issues",
            TomlValue::InlineTable(vec![("enabled", TomlValue::Bool(issues))]),
        ));
    }
    TomlBlock::table(WranglerKey::Observability, entries)
}

/// #4128: the `[limits]` and `[placement]` tables of a Worker's `wrangler.toml`,
/// each only when set: a project that says nothing keeps Cloudflare's defaults.
pub fn tuning_blocks(tuning: bynk_project::worker_tuning::WorkerTuning) -> Vec<TomlBlock> {
    let mut blocks = Vec::new();
    if let Some(cpu_ms) = tuning.cpu_ms {
        blocks.push(TomlBlock::table(
            WranglerKey::Limits,
            vec![TomlEntry::kv("cpu_ms", TomlValue::Int(cpu_ms as i64))],
        ));
    }
    if tuning.placement == bynk_project::worker_tuning::Placement::Smart {
        blocks.push(TomlBlock::table(
            WranglerKey::Placement,
            vec![TomlEntry::kv("mode", TomlValue::str("smart"))],
        ));
    }
    blocks
}

/// #5678: the root `routes` entry of a Worker's `wrangler.toml`: its route patterns, then its
/// custom domains. A pattern is a bare string, because Wrangler takes the table form only with a
/// zone beside it, which the manifest does not name.
pub(crate) fn routes_entry(attached: &bynk_project::worker_groups::Attachments) -> TomlEntry {
    let routes = attached.routes.iter().map(TomlValue::str);
    let domains = attached.custom_domains.iter().map(|domain| {
        TomlValue::InlineTable(vec![
            ("pattern", TomlValue::str(domain)),
            ("custom_domain", TomlValue::Bool(true)),
        ])
    });
    TomlEntry::kv(
        WranglerKey::Routes.header(),
        TomlValue::Array(routes.chain(domains).collect()),
    )
}

/// #3517: the `[[tail_consumers]]` of a Worker's `wrangler.toml`, one per consumer, each naming the
/// Worker that receives its trace events by script name. Left out when there are none.
pub fn tail_consumer_blocks(scripts: &[String]) -> Vec<TomlBlock> {
    scripts
        .iter()
        .map(|script| {
            TomlBlock::array_table(
                WranglerKey::TailConsumers,
                vec![TomlEntry::kv("service", TomlValue::str(script))],
            )
        })
        .collect()
}
