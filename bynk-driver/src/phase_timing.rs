//! #5302: the wall-clock a `bynk test` run spent in each of its phases, for `bynk test --mutate`'s
//! `mutation.timing`.
//!
//! One run is three phases: **compile** (the project to emitted TypeScript, written to the output
//! directory), **tsc** (the type-check and emit of that TypeScript to JavaScript), and **node** (running
//! the emitted test entry). `run_test` records each as it finishes, into a slot that is only there when
//! the caller asked ([`begin`]); an ordinary `bynk test` never begins one, so it pays an `Instant`
//! read per phase and nothing else. The slot is per thread, which is what a mutant's in-process run
//! needs: each `--mutate-jobs` worker runs its `bynk test` on its own thread.
//!
//! The figures vary from run to run, so nothing that compares two reports (the `--mutate-jobs 4` equals
//! `--mutate-jobs 1` invariant, #3134) may include them.

use std::cell::Cell;
use std::time::Duration;

/// The three phases of one run. A phase that did not run (`tsc` after a compile error) is zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Phases {
    pub compile: Duration,
    pub tsc: Duration,
    pub node: Duration,
}

thread_local! {
    static CURRENT: Cell<Option<Phases>> = const { Cell::new(None) };
}

/// Start recording this thread's next run, discarding what an earlier one left.
pub fn begin() {
    CURRENT.with(|c| c.set(Some(Phases::default())));
}

/// What the run since [`begin`] recorded; `None` when none was begun. Stops recording.
pub fn take() -> Option<Phases> {
    CURRENT.with(Cell::take)
}

fn add(change: impl FnOnce(&mut Phases)) {
    CURRENT.with(|c| {
        if let Some(mut phases) = c.get() {
            change(&mut phases);
            c.set(Some(phases));
        }
    });
}

/// The time up to the run's compile finishing (everything before it hands to `tsc`).
pub fn record_compile(elapsed: Duration) {
    add(|p| p.compile += elapsed);
}

/// One `tsc` invocation.
pub fn record_tsc(elapsed: Duration) {
    add(|p| p.tsc += elapsed);
}

/// The run of the emitted test entry under `node`.
pub fn record_node(elapsed: Duration) {
    add(|p| p.node += elapsed);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing is recorded unless a run was begun, and `take` ends the recording.
    #[test]
    fn a_run_records_only_when_begun() {
        let _ = take();
        record_tsc(Duration::from_millis(5));
        assert_eq!(take(), None, "nothing begun, nothing recorded");
        begin();
        record_compile(Duration::from_millis(1));
        record_tsc(Duration::from_millis(2));
        record_tsc(Duration::from_millis(3));
        record_node(Duration::from_millis(4));
        assert_eq!(
            take(),
            Some(Phases {
                compile: Duration::from_millis(1),
                tsc: Duration::from_millis(5),
                node: Duration::from_millis(4),
            })
        );
        record_node(Duration::from_millis(9));
        assert_eq!(take(), None, "take ended it");
    }

    /// Each thread has its own slot, so parallel mutant runs do not mix their phases.
    #[test]
    fn each_thread_records_its_own_run() {
        begin();
        record_node(Duration::from_millis(7));
        let other = std::thread::spawn(|| {
            begin();
            record_node(Duration::from_millis(1));
            take()
        })
        .join()
        .unwrap();
        assert_eq!(other.map(|p| p.node), Some(Duration::from_millis(1)));
        assert_eq!(take().map(|p| p.node), Some(Duration::from_millis(7)));
    }
}
