//! #5733: what a revert says about an agent's timers.

use super::*;

/// #5733: an instance keeps its pending timers across a rollback. A target in which its class has none
/// never looks at them, so they wait for a build that does, and then for the instance's next call, which
/// sets its alarm again. One that emits events has an alarm there too, which looks again each hour.
pub(super) fn stranded_timer_notes(live: &Facts, target: &Facts) -> Vec<Finding> {
    live.agent_timers
        .iter()
        .filter(|class| {
            target.agents.contains_key(*class) && !target.agent_timers.contains(class)
        })
        .map(|class| {
            Finding::ok(
                "timers",
                class,
                "warning: the target has no timers for this agent. Any pending stay stored and do not run; once a build that has them is live again, each instance's run after its next call, or within an hour if the target's agent emits events",
            )
        })
        .collect()
}
