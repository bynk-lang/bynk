//! #3526: the shared free-port helper never hands a port out twice in a
//! process, even when many tests ask at once, and a batch is distinct.

#[path = "../../bynk-tests/tests/support/ports.rs"]
mod ports;

use std::collections::HashSet;

#[test]
fn a_batch_is_distinct() {
    let batch = ports::free_ports::<8>();
    assert_eq!(batch.iter().collect::<HashSet<_>>().len(), batch.len());
}

#[test]
fn no_port_is_issued_twice_across_threads() {
    let threads: Vec<_> = (0..16)
        .map(|_| std::thread::spawn(|| (0..50).map(|_| ports::free_port()).collect::<Vec<_>>()))
        .collect();
    let all: Vec<u16> = threads
        .into_iter()
        .flat_map(|t| t.join().expect("a thread asking for ports"))
        .collect();
    assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len());
}

// Pins that an issued port is bindable. It shares the cross-process window the
// helper documents, so it is very unlikely, not impossible, to flake.
#[test]
fn an_issued_port_can_be_bound_by_the_child_that_receives_it() {
    let port = ports::free_port();
    std::net::TcpListener::bind(("127.0.0.1", port)).expect("the port is free to bind");
}

/// A claim this test plants, removed when it goes out of scope, panic included: the pid it names is
/// always alive, so a claim left behind would block its port for the whole `CLAIM_FOR`.
struct Planted(std::path::PathBuf);

impl Drop for Planted {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// How many claims on a port's directory are live, as the allocator judges them: the owner is
/// alive (where `/proc` says; elsewhere every pid is) and the file is younger than its ten minutes.
/// Leftovers of dead owners stay in the directory until a scan removes them, so they do not count.
fn live_claims(dir: &std::path::Path, except: &str) -> usize {
    let alive = |pid: &str| {
        let proc = std::path::Path::new("/proc");
        !proc.join("self").exists() || proc.join(pid).exists()
    };
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name() != except)
        .filter(|e| alive(&e.file_name().to_string_lossy()))
        .filter(|e| {
            e.metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age < std::time::Duration::from_secs(10 * 60))
        })
        .count()
}

/// A port in the band that no process holds a live claim on and that binds now, with a claim of ours
/// planted on it. A claim is a file named for a live pid; pid 1 is alive wherever claims are judged
/// by `/proc`, and everywhere else every pid is. Checked again after planting: a process that
/// claimed the port in between shows up as another live entry, and the port is given up.
fn plant_a_claim() -> (u16, Planted) {
    let root = std::env::temp_dir().join("bynk-test-ports");
    let start = ports::BAND.end - 1 - (std::process::id() % 500) as u16;
    for port in (ports::BAND.start..=start).rev() {
        let dir = root.join(port.to_string());
        if live_claims(&dir, "1") > 0 {
            continue;
        }
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
            continue;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let planted = dir.join("1");
        // A leftover of an earlier run that planted this too, and was killed.
        let _ = std::fs::remove_file(&planted);
        if std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&planted)
            .is_err()
        {
            continue;
        }
        let guard = Planted(planted);
        if live_claims(&dir, "1") == 0 {
            return (port, guard);
        }
    }
    panic!("no port in the band without a live claim");
}

/// #4578: a port another process has been issued, and whose child has not yet bound it, is not
/// touched by a scan. The scan used to bind each candidate port to see that it was free and only
/// then check its claims, holding that probe listener across the claim's file work, so a process
/// binding its own issued port in that window got `Address already in use`
/// (`an_issued_port_can_be_bound_by_the_child_that_receives_it` on macOS and Windows).
///
/// The other process is a claim file for a pid that is alive, on a port nobody else holds a claim
/// on (so this test cannot refuse another test's child); the owner here is a thread that binds
/// the port over and over, as the child that was handed it does once. A scan that reaches the
/// port must find the claim first and never bind it.
#[test]
fn a_scan_never_binds_a_port_another_process_holds_a_claim_on() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let (port, _planted) = plant_a_claim();
    let stop = Arc::new(AtomicBool::new(false));
    let refused = Arc::new(AtomicUsize::new(0));
    let owner = {
        let (stop, refused) = (stop.clone(), refused.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match std::net::TcpListener::bind(("127.0.0.1", port)) {
                    Ok(listener) => drop(listener),
                    Err(_) => {
                        refused.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
    };
    for _ in 0..150 {
        let got = ports::free_ports_from::<1>((port - ports::BAND.start) as usize)[0];
        assert_ne!(got, port, "a port with a live claim was issued");
    }
    stop.store(true, Ordering::Relaxed);
    owner.join().unwrap();
    assert_eq!(
        refused.load(Ordering::Relaxed),
        0,
        "the scan bound a port that another process holds a claim on, so its owner's bind was refused"
    );
}
