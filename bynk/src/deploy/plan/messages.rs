use crate::deploy::config::ForeignCaller;
use crate::deploy::config::Resources;
use crate::deploy::config::deploy_command;
use crate::deploy::config::deployed_worker_name;
use crate::deploy::containers::container_refusals;
use crate::doctor;
use crate::doctor::Report;
use crate::probe;
use crate::probe::Toolbox;
use crate::report;
use crate::report::Format;
use std::collections::BTreeMap;

/// The progress line of a multi-context run: `n` of `total`, the Worker by
/// its [`deployed_worker_name`] (#2047).
pub(crate) fn deploying_notice(environment: &str, worker: &str, n: usize, total: usize) -> String {
    format!(
        "bynk: deploying `{}` ({n}/{total})…\n",
        deployed_worker_name(environment, worker)
    )
}

/// A push that landed but could not be written to the ledger at `lock_path`.
/// The Worker by its [`deployed_worker_name`] (#2047).
pub(crate) fn unrecorded_deploy_failure(
    environment: &str,
    worker: &str,
    lock_path: &str,
    error: &str,
) -> String {
    format!(
        "bynk: error: deployed `{}` but could not record it in {lock_path}: {error}\n",
        deployed_worker_name(environment, worker)
    )
}

/// I3 (#1971): the run could not decide `caller`'s binding on `worker`
/// (`reason`, from `decide_foreign_key`). The Worker by its
/// [`deployed_worker_name`] (#2047).
pub(crate) fn foreign_binding_refusal(
    environment: &str,
    worker: &str,
    caller: &ForeignCaller,
    reason: &str,
) -> String {
    format!(
        "bynk: error: `{}` (the foreign caller `{}` of `{}`): {reason}\n",
        caller.binding,
        caller.actor,
        deployed_worker_name(environment, worker)
    )
}

/// I3 (#1971): a failed push may have set a secret minted for `caller`. The
/// Worker by its [`deployed_worker_name`], which the suggested `wrangler
/// secret list` names too, so it asks about the right Worker (#2047).
pub(crate) fn foreign_binding_maybe_set_notice(
    environment: &str,
    worker: &str,
    caller: &ForeignCaller,
) -> String {
    let worker = deployed_worker_name(environment, worker);
    format!(
        "bynk: note: `{worker}` may already hold the {} minted for its foreign caller `{}`. If `wrangler secret list --name {worker}` shows it, hand this off; if not, the next deploy mints another.\n",
        caller.binding, caller.actor
    )
}

/// Everything a push needs of the installed tools, refused before authenticating
/// so it costs no call: the wrangler floor for a Durable Object class
/// (a container is one; [`wrangler_floor_refusal`]), then a container's Docker
/// ([`container_refusals`]).
pub(crate) fn preflight_refusal(
    tb: &dyn Toolbox,
    probe: &probe::Probe,
    manager: bynk_driver::npm_install::PackageManager,
    order: &[String],
    resources: &BTreeMap<String, Resources>,
) -> Option<String> {
    wrangler_floor_refusal(probe, manager, order, resources)
        .or_else(|| container_refusals(tb, order, resources))
}

/// #1796: the refusal a deploy gets when a context it pushes declares a
/// Durable Object class and the wrangler that would push it is older than
/// [`bynk_emit::WRANGLER_MIN`].
///
/// Below that floor wrangler doesn't read the `exports` map the emitter
/// declares every class in, so the push would carry Durable Object bindings
/// with no namespace behind them and fail with Cloudflare's own error, which
/// says nothing about the version. `doctor`'s wrangler row only *warns* about
/// the floor, because a project with no agent still deploys on an older
/// wrangler. This is where the project is known, so this is where the floor
/// becomes a hard requirement. `None` when nothing pushed declares a class, or
/// when the version can't be judged without running npx
/// ([`doctor::wrangler_below_min`]'s own rule).
pub(crate) fn wrangler_floor_refusal(
    probe: &probe::Probe,
    manager: bynk_driver::npm_install::PackageManager,
    order: &[String],
    resources: &BTreeMap<String, Resources>,
) -> Option<String> {
    let version = probe
        .version
        .filter(|_| doctor::wrangler_below_min(probe))?;
    let worker = order
        .iter()
        .find(|worker| !resources[*worker].durable_objects.is_empty())?;
    Some(format!(
        "bynk: error: wrangler {version} is older than {}, the oldest this Bynk release supports \
         (`{worker}` declares Durable Object `exports`, which wrangler reads from 4.107.0, and an \
         older wrangler is untested against the generated configuration); the push is not \
         attempted. Upgrade with `{}`.",
        bynk_emit::WRANGLER_MIN,
        doctor::wrangler_upgrade_remedy(probe, manager)
    ))
}

pub fn preflight_failure_message(report: &Report) -> String {
    format!(
        "bynk: error: environment not ready for `deploy` — see below.\n\n{}",
        report::render(report, Format::Human)
    )
}

/// The D4 refusal: `--context` selected `worker`, which binds to `absent`
/// Workers the ledger has never recorded as deployed in `environment`.
///
/// Every Worker is named by its [`deployed_worker_name`], as the plan names it
/// (#2038): under `--env staging` the missing target is `payment-staging`, not
/// the logical `payment`. Pure, so the wording is goldened rather than
/// described.
pub(crate) fn absent_dependencies_refusal(
    environment: &str,
    worker: &str,
    absent: &[String],
) -> String {
    format!(
        "bynk: error: `{}` binds to {}, which {} never been deployed — a Service Binding to a Worker that does not exist fails at upload.\n  Deploy the whole project once (`{}`) to bring the topology up.\n",
        deployed_worker_name(environment, worker),
        absent
            .iter()
            .map(|a| format!("`{}`", deployed_worker_name(environment, a)))
            .collect::<Vec<_>>()
            .join(", "),
        if absent.len() == 1 { "has" } else { "have" },
        deploy_command(environment)
    )
}

/// #3898 (4a): the refusal of a `--context` deploy of a publisher that sends its events to its
/// subscribers' queues while a subscriber has no consumer. Pure, so the wording is goldened.
pub(crate) fn event_subscribers_not_ready_refusal(
    environment: &str,
    worker: &str,
    unready: &[String],
) -> String {
    format!(
        "bynk: error: `{}` sends its events to the queues of {}, which {} no recorded consumer in this environment.\n  An event sent before its consumer exists is deleted when the queue's retention ends (14 days on Workers Paid, 24 hours on Workers Free), without trace.\n  Deploy each subscriber first: {}; or the whole project (`{}`). `--force` sends anyway.\n",
        deployed_worker_name(environment, worker),
        unready
            .iter()
            .map(|a| format!("`{}`", deployed_worker_name(environment, a)))
            .collect::<Vec<_>>()
            .join(", "),
        if unready.len() == 1 { "has" } else { "have" },
        unready
            .iter()
            .map(|a| format!("`{} --context {a}`", deploy_command(environment)))
            .collect::<Vec<_>>()
            .join(", "),
        deploy_command(environment)
    )
}

/// #3898 (slice 8): the refusal of a `--context` deploy of a subscriber that a publisher still on the
/// pre-cut-over fan-out would deliver to over the route the subscriber no longer serves. Pure, so the
/// wording is goldened.
///
/// `blocked` is the subset of `stranded` whose own `--context` deploy would be refused until `worker` has
/// a recorded consumer (`event_subscriber_not_ready`): for those, deploying the publisher first is not a way
/// out, so the message names the ways that work.
pub(crate) fn event_publishers_pre_cutover_refusal(
    environment: &str,
    worker: &str,
    stranded: &[String],
    blocked: &[String],
) -> String {
    if !blocked.is_empty() {
        return format!(
            "bynk: error: {} {} last deployed before durable event delivery and still deliver{} to `{}` through the old fan-out, over a route this version no longer serves.\n  Every event {} emit{} to it would be dropped until {} redeployed, and {} cannot be deployed first on its own: it would be refused until `{}` has a recorded consumer of its event queue.\n  Deploy the whole project (`{}`), which orders them; or deploy {} with `--force` first ({}'s events then wait in `{}`'s queue until it is deployed), then `{} --context {}`. `--force` on this deploy goes ahead anyway.\n",
            stranded
                .iter()
                .map(|p| format!("`{}`", deployed_worker_name(environment, p)))
                .collect::<Vec<_>>()
                .join(", "),
            if stranded.len() == 1 { "was" } else { "were" },
            if stranded.len() == 1 { "s" } else { "" },
            deployed_worker_name(environment, worker),
            if stranded.len() == 1 { "it" } else { "they" },
            if stranded.len() == 1 { "s" } else { "" },
            if stranded.len() == 1 {
                "it is"
            } else {
                "they are"
            },
            blocked
                .iter()
                .map(|p| format!("`{}`", deployed_worker_name(environment, p)))
                .collect::<Vec<_>>()
                .join(", "),
            deployed_worker_name(environment, worker),
            deploy_command(environment),
            blocked
                .iter()
                .map(|p| format!("`{} --context {p}`", deploy_command(environment)))
                .collect::<Vec<_>>()
                .join(", "),
            if blocked.len() == 1 { "its" } else { "their" },
            deployed_worker_name(environment, worker),
            deploy_command(environment),
            worker
        );
    }
    format!(
        "bynk: error: {} {} last deployed before durable event delivery and still deliver{} to `{}` through the old fan-out, over a route this version no longer serves.\n  Every event {} emit{} to it would be dropped until {} redeployed.\n  Deploy {} first: {}; or the whole project (`{}`). `--force` deploys anyway.\n",
        stranded
            .iter()
            .map(|p| format!("`{}`", deployed_worker_name(environment, p)))
            .collect::<Vec<_>>()
            .join(", "),
        if stranded.len() == 1 { "was" } else { "were" },
        if stranded.len() == 1 { "s" } else { "" },
        deployed_worker_name(environment, worker),
        if stranded.len() == 1 { "it" } else { "they" },
        if stranded.len() == 1 { "s" } else { "" },
        if stranded.len() == 1 {
            "it is"
        } else {
            "they are"
        },
        if stranded.len() == 1 { "it" } else { "each" },
        stranded
            .iter()
            .map(|p| format!("`{} --context {p}`", deploy_command(environment)))
            .collect::<Vec<_>>()
            .join(", "),
        deploy_command(environment)
    )
}

/// The note `--force` leaves when it deploys over [`event_publishers_pre_cutover_refusal`].
pub(crate) fn event_publishers_pre_cutover_forced_note(
    environment: &str,
    worker: &str,
    stranded: &[String],
) -> String {
    format!(
        "bynk: note: deploying `{}` while {} still deliver{} through the old fan-out: their events to it are dropped until {} redeployed.\n",
        deployed_worker_name(environment, worker),
        stranded
            .iter()
            .map(|p| format!("`{}`", deployed_worker_name(environment, p)))
            .collect::<Vec<_>>()
            .join(", "),
        if stranded.len() == 1 { "s" } else { "" },
        if stranded.len() == 1 {
            "it is"
        } else {
            "they are"
        },
    )
}

/// #3898 (D6, slice 6): the warning of a `--context` deploy of a subscriber whose pattern or
/// `via schema` guard differs from the one its publishers were compiled with. Pure, so the
/// wording is goldened.
pub(crate) fn event_guard_stale_warning(environment: &str, stale: &[(String, String)]) -> String {
    let names = |pick: fn(&(String, String)) -> &String| {
        let mut v: Vec<&str> = stale.iter().map(|pair| pick(pair).as_str()).collect();
        v.sort();
        v.dedup();
        v
    };
    let quoted = |v: &[&str]| {
        v.iter()
            .map(|n| format!("`{}`", deployed_worker_name(environment, n)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (subscribers, publishers) = (names(|(_, s)| s), names(|(p, _)| p));
    format!(
        "bynk: warning: {} declares an event pattern or `via schema` guard that differs from the one {} {} compiled with. A publisher filters by the guard it was built with, so until {} deployed again an event the new guard accepts, and the old one excludes, is not sent to the subscriber.\n  Deploy {} again: {}.\n",
        quoted(&subscribers),
        quoted(&publishers),
        if publishers.len() == 1 { "was" } else { "were" },
        if publishers.len() == 1 {
            "it is"
        } else {
            "they are"
        },
        if publishers.len() == 1 { "it" } else { "each" },
        publishers
            .iter()
            .map(|p| format!("`{} --context {p}`", deploy_command(environment)))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// #3898 (4a): what `--force` prints in its place.
pub(crate) fn event_subscribers_forced_note(
    environment: &str,
    worker: &str,
    unready: &[String],
) -> String {
    format!(
        "bynk: warning: `{}` sends events to {} with no recorded consumer (`--force`). Deploy them within the queue's retention (14 days on Workers Paid, 24 hours on Workers Free) or the messages are deleted.\n",
        deployed_worker_name(environment, worker),
        unready
            .iter()
            .map(|a| format!("`{}`", deployed_worker_name(environment, a)))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// What the run did **not** get to, once a context failed. `rest` is the order
/// *beyond* the failure, so the last context failing reports nothing — there was
/// nothing left to withhold, and the failure itself has already been named.
/// Each context is named by its [`deployed_worker_name`] in `environment`, as
/// the plan's `order` line names it (#2038).
///
/// Pure, so the wording — and the count's agreement with the list — is goldened
/// rather than described.
pub(crate) fn stopped_report(environment: &str, rest: &[String]) -> String {
    if rest.is_empty() {
        return String::new();
    }
    format!(
        "bynk: note: stopping — {} not deployed: {}. Re-run `{}` to resume; what already landed is kept.\n",
        if rest.len() == 1 {
            "1 more context was".to_string()
        } else {
            format!("{} further contexts were", rest.len())
        },
        rest.iter()
            .map(|worker| deployed_worker_name(environment, worker))
            .collect::<Vec<_>>()
            .join(", "),
        deploy_command(environment)
    )
}
