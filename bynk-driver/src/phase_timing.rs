//! #5302: the wall-clock a `bynk test` run spent in each of its phases, for `bynk test --mutate`'s
//! `mutation.timing`.
//!
//! One run is three phases: **compile** (the project to emitted TypeScript, written to the output
//! directory: everything from [`begin`] to the first `tsc`, or for a run with none (`--mutate-fast`) to its
//! `node`, or to [`take`] when that never ran either; that includes npm dependency provisioning
//! and, in a fast run, the stripping of types), **tsc** (the type-check and emit of that
//! TypeScript to JavaScript), and **node** (running the emitted test entry). They are recorded at the
//! points that run them ([`time_tsc`], [`node_timer`]), into a slot that is only there when the
//! caller asked ([`begin`]); an ordinary `bynk test` never begins one, so it pays an `Instant` read
//! per phase and nothing else. The slot is per thread, which is what a mutant's in-process run
//! needs: each `--mutate-jobs` worker runs its `bynk test` on its own thread.
//!
//! The figures vary from run to run, so nothing that compares two reports (the `--mutate-jobs 4` equals
//! `--mutate-jobs 1` invariant, #3134) may include them.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// The three phases of one run. A phase that did not run (`tsc` after a compile error) is zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Phases {
    pub compile: Duration,
    pub tsc: Duration,
    pub node: Duration,
}

/// A run being recorded: when it began, and what it has recorded.
#[derive(Clone, Copy)]
struct Recording {
    began: Instant,
    compiled: bool,
    phases: Phases,
}

thread_local! {
    static CURRENT: Cell<Option<Recording>> = const { Cell::new(None) };
}

/// Start recording this thread's next run, discarding what an earlier one left.
pub fn begin() {
    CURRENT.with(|c| {
        c.set(Some(Recording {
            began: Instant::now(),
            compiled: false,
            phases: Phases::default(),
        }));
    });
}

/// What the run since [`begin`] recorded; `None` when none was begun. Stops recording.
pub fn take() -> Option<Phases> {
    CURRENT.with(Cell::take).map(|mut r| {
        if !r.compiled {
            // No `tsc` ran (the compile was refused): compiling was all the run did.
            r.phases.compile = r.began.elapsed();
        }
        r.phases
    })
}

fn add(change: impl FnOnce(&mut Recording)) {
    CURRENT.with(|c| {
        if let Some(mut recording) = c.get() {
            change(&mut recording);
            c.set(Some(recording));
        }
    });
}

/// The compile phase ends at the first `tsc` or, for a run without one, the run of `node`.
fn close_compile(at: Instant) {
    add(|r| {
        if !r.compiled {
            r.compiled = true;
            r.phases.compile = at.duration_since(r.began);
        }
    });
}

/// Run one `tsc` invocation, timing it. The first one of a run also ends the compile phase: it is
/// everything since [`begin`].
pub fn time_tsc(cmd: &mut std::process::Command) -> std::io::Result<std::process::Output> {
    let started = Instant::now();
    close_compile(started);
    let output = cmd.output();
    let elapsed = started.elapsed();
    add(|r| r.phases.tsc += elapsed);
    output
}

/// Times the run of the emitted test entry under `node`, until it is dropped.
pub struct NodeTimer(Instant);

/// Start timing the `node` phase.
pub fn node_timer() -> NodeTimer {
    let started = Instant::now();
    close_compile(started);
    NodeTimer(started)
}

impl Drop for NodeTimer {
    fn drop(&mut self) {
        let elapsed = self.0.elapsed();
        add(|r| r.phases.node += elapsed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sleep_command(ms: u64) -> std::process::Command {
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", &format!("sleep {}", ms as f64 / 1000.0)]);
        cmd
    }

    /// Nothing is recorded unless a run was begun, and `take` ends the recording.
    #[cfg(unix)]
    #[test]
    fn a_run_records_only_when_begun() {
        let _ = take();
        time_tsc(&mut sleep_command(1)).unwrap();
        assert_eq!(take(), None, "nothing begun, nothing recorded");
        begin();
        std::thread::sleep(Duration::from_millis(20));
        time_tsc(&mut sleep_command(30)).unwrap();
        let first = CURRENT.with(|c| c.get()).unwrap().phases.compile;
        time_tsc(&mut sleep_command(30)).unwrap();
        assert_eq!(
            CURRENT.with(|c| c.get()).unwrap().phases.compile,
            first,
            "the second `tsc` does not move the end of compile"
        );
        {
            let _node = node_timer();
            std::thread::sleep(Duration::from_millis(15));
        }
        let phases = take().expect("a run was begun");
        assert!(phases.compile >= Duration::from_millis(20), "{phases:?}");
        assert!(
            phases.tsc >= Duration::from_millis(60),
            "both invocations: {phases:?}"
        );
        assert!(phases.node >= Duration::from_millis(15), "{phases:?}");
        assert_eq!(take(), None, "take ended it");
    }

    /// A run that never reaches `tsc` (a compile error) still reports the time it spent compiling.
    #[test]
    fn a_run_without_tsc_closes_compile_at_take() {
        begin();
        std::thread::sleep(Duration::from_millis(10));
        let phases = take().expect("a run was begun");
        assert!(phases.compile >= Duration::from_millis(10), "{phases:?}");
        assert_eq!((phases.tsc, phases.node), (Duration::ZERO, Duration::ZERO));
    }

    /// A run with no `tsc` (`--mutate-fast`) ends its compile phase where `node` starts, so the
    /// time before it is compile and not lost.
    #[test]
    fn a_run_without_tsc_closes_compile_where_node_starts() {
        begin();
        std::thread::sleep(Duration::from_millis(10));
        {
            let _node = node_timer();
            std::thread::sleep(Duration::from_millis(30));
        }
        let phases = take().expect("a run was begun");
        assert!(phases.compile >= Duration::from_millis(10), "{phases:?}");
        assert!(phases.node >= Duration::from_millis(30), "{phases:?}");
        assert_eq!(phases.tsc, Duration::ZERO);
    }

    /// Each thread has its own slot, so parallel mutant runs do not mix their phases.
    #[test]
    fn each_thread_records_its_own_run() {
        begin();
        {
            let _node = node_timer();
            std::thread::sleep(Duration::from_millis(30));
        }
        let other = std::thread::spawn(|| {
            begin();
            take()
        })
        .join()
        .unwrap();
        assert_eq!(other.map(|p| p.node), Some(Duration::ZERO));
        assert!(take().unwrap().node >= Duration::from_millis(30));
    }
}
