//! Stopping `bynk dev` from outside (#1955).
//!
//! Without a handler, a SIGTERM or SIGINT sent to `bynk dev` alone (by a CI
//! step, a test harness, an editor task) killed it on the spot, and its
//! wranglers and their `workerd`s ran on with their ports bound. A Ctrl-C in a
//! terminal never showed it, because the terminal signals the whole foreground
//! group, wranglers included.
//!
//! [`install`] replaces the default action with one that only records the
//! signal. `bynk dev`'s watch loop sees it on its next tick and stops its
//! contexts the way it does when one of them exits: SIGTERM to each wrangler,
//! then the sweep of what they leave behind ([`crate::sweep`]). The wranglers
//! stay in `bynk dev`'s process group, because the sweep finds orphaned
//! `workerd`s by that group and a Ctrl-C must still reach them all.
//!
//! The handler is one-shot (`SA_RESETHAND`): a second Ctrl-C while the
//! contexts are stopping takes the default action and ends `bynk dev` at once.
//!
//! Unix only. On Windows each wrangler's job object holds its tree (#1762), and
//! [`install`] does nothing.

use bynk_driver::emsg;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

/// The signal received since [`install`], or 0 for none.
static RECEIVED: AtomicI32 = AtomicI32::new(0);

/// How many [`defer`] guards are alive: only the outermost clears [`RECEIVED`] (#4682).
static HELD: AtomicUsize = AtomicUsize::new(0);

/// Record SIGINT and SIGTERM instead of dying of them, for [`received`] to
/// report. Children spawned afterwards are unaffected: `exec` resets a caught
/// signal to its default action.
pub fn install() {
    #[cfg(unix)]
    for sig in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: `record` only stores to an atomic, which is
        // async-signal-safe, and `action` is fully initialised before use.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = record as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART | libc::SA_RESETHAND;
            libc::sigemptyset(&mut action.sa_mask);
            if libc::sigaction(sig, &action, std::ptr::null_mut()) != 0 {
                emsg!(
                    "bynk dev: warning: could not install a handler for signal {sig}; stopping \
                     `bynk dev` with it may leave its workerd processes running."
                );
            }
        }
    }
}

#[cfg(unix)]
extern "C" fn record(sig: libc::c_int) {
    RECEIVED.store(sig, Ordering::SeqCst);
}

/// The signal that asked `bynk dev` to stop, if one has arrived.
pub fn received() -> Option<i32> {
    match RECEIVED.load(Ordering::SeqCst) {
        0 => None,
        sig => Some(sig),
    }
}

/// #2055: SIGINT and SIGTERM recorded rather than fatal for as long as the
/// returned guard lives, then the dispositions in force before restored.
///
/// `bynk deploy` holds one while a first deploy's `wrangler deploy
/// --secrets-file` runs, so a Ctrl-C (which the terminal sends to the whole
/// foreground group, wrangler included) or a SIGTERM sent to `bynk` alone
/// cannot end `bynk` before it removes the secrets file. A caught signal is
/// reset to its default by `exec`, so wrangler itself still dies of them as it
/// would have. Unlike [`install`], the handler is not one-shot: a second
/// Ctrl-C must not end `bynk` with the file on disk either. Only SIGKILL can,
/// and the next deploy's sweep removes what that leaves.
///
/// #4682: `bynk deploy` also holds one for the whole of a run that moves
/// agents or cancels a move, so a Ctrl-C between or during its pushes stops it
/// at the next push boundary with the move's stop line, rather than ending it
/// silently.
///
/// The outermost guard clears any earlier recorded signal, so [`received`]
/// reports only what arrived under it; a guard taken while another is held
/// (a secrets-file push inside a move) keeps what the outer one recorded. On
/// Windows it changes nothing.
#[must_use = "the signals are restored when the guard drops"]
pub(crate) fn defer() -> Deferred {
    if HELD.fetch_add(1, Ordering::SeqCst) == 0 {
        RECEIVED.store(0, Ordering::SeqCst);
    }
    #[cfg(unix)]
    {
        let mut previous: [Option<libc::sigaction>; 2] = [None, None];
        for (slot, sig) in previous.iter_mut().zip([libc::SIGINT, libc::SIGTERM]) {
            // SAFETY: `record` only stores to an atomic, which is
            // async-signal-safe; both structs are fully initialised before use,
            // and `old` is only kept when the call succeeded.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = record as extern "C" fn(libc::c_int) as libc::sighandler_t;
                action.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(sig, &action, &mut old) == 0 {
                    *slot = Some(old);
                }
            }
        }
        Deferred { previous }
    }
    #[cfg(not(unix))]
    Deferred {}
}

/// The guard [`defer`] returns. Dropping it puts back the SIGINT and SIGTERM
/// dispositions [`defer`] replaced.
pub(crate) struct Deferred {
    #[cfg(unix)]
    previous: [Option<libc::sigaction>; 2],
}

impl Drop for Deferred {
    fn drop(&mut self) {
        HELD.fetch_sub(1, Ordering::SeqCst);
        #[cfg(unix)]
        for (old, sig) in self.previous.iter().zip([libc::SIGINT, libc::SIGTERM]) {
            if let Some(old) = old {
                // SAFETY: `old` is the disposition `sigaction` returned.
                unsafe {
                    libc::sigaction(sig, old, std::ptr::null_mut());
                }
            }
        }
    }
}

/// Serialises the tests that change this process's signal dispositions or
/// signal it, which would otherwise race in the shared test binary.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// #4708: what a test that reads this process's stop state holds while it runs.
///
/// A signal is process-wide, so the tests that send one (`move_e2e_tests`) and any test whose
/// code polls [`received`] (a move's push boundary, a wrangler run) must not run at the same
/// time: a signal sent in one is seen by the other, which then stops, interrupted, for no reason
/// of its own. [`quiet`] takes [`TEST_LOCK`] and clears the recorded signal, so such a test starts
/// from a clean state and runs apart from the senders, whatever filter or order it runs in.
#[cfg(test)]
pub(crate) struct Quiet(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

/// Take [`TEST_LOCK`] and forget any recorded signal; the lock is released when the value drops.
#[cfg(test)]
pub(crate) fn quiet() -> Quiet {
    let guard = TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    RECEIVED.store(0, Ordering::SeqCst);
    Quiet(guard)
}

/// Undo [`install`] and forget any recorded signal, so a test that installs
/// the handler leaves nothing behind in the shared test process. It leaves the
/// count of live [`defer`] guards alone: a guard is a value that is dropped
/// when its scope ends, a panicking test's included (it unwinds), so the count
/// is back to zero whenever no guard is in scope.
#[cfg(test)]
pub(crate) fn reset() {
    #[cfg(unix)]
    for sig in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: restoring the default disposition.
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
        }
    }
    RECEIVED.store(0, Ordering::SeqCst);
}

/// The exit byte for a session stopped by `sig`, as [`crate::shell::exit_status_byte`]
/// maps a child's signal death: SIGINT is a clean stop (it is what Ctrl-C
/// sends), anything else `128 + sig`, the shell convention.
pub fn exit_byte(sig: i32) -> u8 {
    // SIGINT is 2 on every Unix.
    if sig == 2 {
        0
    } else {
        128u8.saturating_add(sig.clamp(0, 127) as u8)
    }
}

/// How to name `sig` in `bynk dev`'s stop notice.
pub fn name(sig: i32) -> String {
    match sig {
        2 => "SIGINT".to_string(),
        15 => "SIGTERM".to_string(),
        n => format!("signal {n}"),
    }
}

#[cfg(test)]
mod tests {
    // The OS tier (D5, S2.2): this module is wholly OS-sensitive (process control), so its tests
    // sit in a nested `os` module and `--profile ci-os-tier` selects them by `::os::`. It is nested
    // in `tests`, not a rename of it, because the greenfield probes recognise `mod tests` as test code.
    mod os {
        use super::super::*;

        /// The handler `sig` currently has.
        #[cfg(unix)]
        fn disposition(sig: libc::c_int) -> libc::sighandler_t {
            // SAFETY: a query; `current` is written by the call.
            unsafe {
                let mut current: libc::sigaction = std::mem::zeroed();
                assert_eq!(libc::sigaction(sig, std::ptr::null(), &mut current), 0);
                current.sa_sigaction
            }
        }

        #[cfg(unix)]
        #[test]
        fn a_deferred_signal_is_recorded_and_the_old_disposition_comes_back() {
            // #2055: what keeps `bynk deploy` alive to remove a secrets file.
            let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let before = [disposition(libc::SIGINT), disposition(libc::SIGTERM)];
            {
                let _deferred = defer();
                assert_eq!(received(), None, "nothing carried over");
                // Without the handler this would end the test binary.
                // SAFETY: signalling this process, whose handler only records.
                unsafe {
                    libc::raise(libc::SIGTERM);
                    libc::raise(libc::SIGINT);
                }
                assert!(received().is_some(), "the signals were recorded");
                // SAFETY: as above; the handler is not one-shot.
                unsafe {
                    libc::raise(libc::SIGINT);
                }
            }
            assert_eq!(
                [disposition(libc::SIGINT), disposition(libc::SIGTERM)],
                before,
                "the dispositions in force before are restored"
            );
            RECEIVED.store(0, Ordering::SeqCst);
        }

        /// #4682: a guard taken while another is held (a secrets-file push inside a move) keeps the
        /// signal the outer one recorded, its drop puts back the outer guard's handler rather than the
        /// original disposition, and only the outermost guard clears what was recorded.
        #[cfg(unix)]
        #[test]
        fn a_nested_guard_keeps_the_outer_signal_and_handler() {
            let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let before = [disposition(libc::SIGINT), disposition(libc::SIGTERM)];
            {
                let _outer = defer();
                let held = [disposition(libc::SIGINT), disposition(libc::SIGTERM)];
                assert_ne!(held, before, "the outer guard records instead");
                // SAFETY: signalling this process, whose handler only records.
                unsafe {
                    libc::raise(libc::SIGINT);
                }
                {
                    let _inner = defer();
                    assert_eq!(received(), Some(libc::SIGINT), "the inner guard keeps it");
                }
                assert_eq!(received(), Some(libc::SIGINT), "and so does its drop");
                assert_eq!(
                    [disposition(libc::SIGINT), disposition(libc::SIGTERM)],
                    held,
                    "the inner drop puts back the outer guard's handler"
                );
                // SAFETY: as above: still the recording handler, so this does not end the binary.
                unsafe {
                    libc::raise(libc::SIGTERM);
                }
            }
            assert_eq!(
                [disposition(libc::SIGINT), disposition(libc::SIGTERM)],
                before,
                "the outermost drop restores the dispositions in force before"
            );
            let _fresh = defer();
            assert_eq!(
                received(),
                None,
                "a new outermost guard clears what was recorded"
            );
        }

        #[test]
        fn a_signal_stop_exits_like_a_signalled_child() {
            assert_eq!(exit_byte(2), 0, "Ctrl-C is a clean stop");
            assert_eq!(exit_byte(15), 143);
        }

        /// #4708: a test that takes [`quiet`] starts with no signal recorded, whatever an earlier test
        /// (or a signal sent while none held the lock) left behind.
        #[test]
        fn a_quiet_test_starts_with_no_signal_recorded() {
            {
                let _quiet = quiet();
                RECEIVED.store(15, Ordering::SeqCst);
                assert_eq!(received(), Some(15));
            }
            let _quiet = quiet();
            assert_eq!(received(), None);
        }

        /// #4708: the tests that signal this process and those that poll [`received`] pass whatever
        /// filter or order they run in. The three filters together are one process that is not
        /// nextest's one-process-per-test, which is where a leaked stop state showed.
        ///
        /// Ignored, because it re-runs every move test, the end-to-end deploys among them: run it
        /// after a change to the stop state or to a test that reads it, with
        /// `cargo test -p bynk --lib -- --ignored the_stop_state_does_not_leak`.
        #[cfg(unix)]
        #[test]
        #[ignore = "re-runs every move test in a child process; see the doc comment"]
        fn the_stop_state_does_not_leak_between_tests_in_one_process() {
            // The spawned run's filters do not match this test, but guard against it spawning itself.
            if std::env::var_os("BYNK_STOP_ISOLATION_RUN").is_some() {
                return;
            }
            let exe = std::env::current_exe().expect("the test binary");
            let out = std::process::Command::new(exe)
                .args(["move_apply", "move_e2e", "move_run"])
                .env("BYNK_STOP_ISOLATION_RUN", "1")
                .output()
                .expect("run the test binary");
            assert!(
                out.status.success(),
                "the move tests failed together in one process:\n{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            // A filter that matched nothing passes with 0 tests: be sure they ran.
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("move_apply::tests::")
                    && stdout.contains("move_e2e_tests::")
                    && stdout.contains("move_run::tests::"),
                "the filters matched no move tests:\n{stdout}"
            );
        }
    }
}
