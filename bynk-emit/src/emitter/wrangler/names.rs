//! Account-facing resource names: what `bynk deploy` creates a Worker's KV namespace, R2 bucket,
//! Vectorize index and Analytics dataset under, each a function of the Worker and the binding.

use super::{VECTORIZE_ENV_SUFFIX_ROOM, VECTORIZE_INDEX_NAME_MAX};

/// S4b (#1967): the account-facing title stem of a derived instance's KV
/// namespace, `<worker>-<capability, kebab>`: `shop-cart` and `KV_SESSIONS`
/// give `shop-cart-sessions`, `KV_PRICE_CACHE` gives `shop-cart-price-cache`.
/// Read off the binding, which is a function of the capability's name, so a
/// renamed capability is a new title. `bynk deploy` environment-qualifies it.
pub fn kv_instance_title(worker: &str, binding: &str) -> String {
    let prefix = format!("{}_", bynk_check::firstparty::KV_BINDING_NAME);
    let stem = binding.strip_prefix(&prefix).unwrap_or(binding);
    format!("{worker}-{}", stem.to_ascii_lowercase().replace('_', "-"))
}

/// P5 (#2323): the account-facing name of an `R2` instance's bucket,
/// `<worker>-<capability, kebab>`: `shop-cart` and `R2_ARCHIVES` give
/// `shop-cart-archives`. R2 bucket names are scoped to the account (not the
/// Worker), so the Worker's name carries the uniqueness. `bynk deploy`
/// environment-qualifies it.
pub fn r2_bucket_name(worker: &str, binding: &str) -> String {
    let prefix = format!("{}_", bynk_check::firstparty::R2_BINDING_PREFIX);
    let stem = binding.strip_prefix(&prefix).unwrap_or(binding);
    format!("{worker}-{}", stem.to_ascii_lowercase().replace('_', "-"))
}

/// #3479: the account-facing name of a `Vectorize` instance's index,
/// `<worker>-<capability>` in kebab case: `shop-cart` and `VECTORIZE_DOCS` give
/// `shop-cart-docs`. Cloudflare takes a kebab-cased name of at most 64 bytes,
/// so a name longer than that, less room for the environment suffix, keeps its head and ends in a hash of the whole name (the
/// same inputs always give the same name). `bynk deploy` environment-qualifies
/// it (`shop-cart-docs-staging`).
pub fn vectorize_index_name(worker: &str, binding: &str) -> String {
    let prefix = format!("{}_", bynk_check::firstparty::VECTORIZE_BINDING_PREFIX);
    let stem = binding.strip_prefix(&prefix).unwrap_or(binding);
    let full = format!("{worker}-{}", stem.to_ascii_lowercase().replace('_', "-"));
    let budget = VECTORIZE_INDEX_NAME_MAX - VECTORIZE_ENV_SUFFIX_ROOM;
    if full.len() <= budget {
        return full;
    }
    // FNV-1a: stable across builds and platforms, unlike `DefaultHasher`.
    let hash = full.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    let suffix = format!("-{:08x}", hash as u32);
    let head = &full[..budget - suffix.len()];
    format!("{}{suffix}", head.trim_end_matches('-'))
}

/// P3b (#2582): the account-facing name of an `Analytics` instance's dataset,
/// `<worker>_<capability>` in snake case: `shop-cart` and `ANALYTICS_SIGNUPS`
/// give `shop_cart_signups`. Underscores, not R2's hyphens, because the dataset
/// is the table name in the SQL API, where a hyphen would need quoting in
/// every query. `bynk deploy` environment-qualifies it
/// (`shop_cart_signups_staging`).
pub fn analytics_dataset_name(worker: &str, binding: &str) -> String {
    let prefix = format!("{}_", bynk_check::firstparty::ANALYTICS_BINDING_PREFIX);
    let stem = binding.strip_prefix(&prefix).unwrap_or(binding);
    format!("{worker}_{stem}")
        .to_ascii_lowercase()
        .replace('-', "_")
}
