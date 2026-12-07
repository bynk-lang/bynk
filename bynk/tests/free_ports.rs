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

/// #4578: a port another process has been issued, and whose child has not yet bound it, is not
/// touched by a scan. The scan used to bind each candidate port to see that it was free and only
/// then check its claims, holding that probe listener across the claim's file work, so a process
/// binding its own issued port in that window got `Address already in use`
/// (`an_issued_port_can_be_bound_by_the_child_that_receives_it` on macOS and Windows).
///
/// The other process is a claim file for a pid that is alive; the owner here is a thread that
/// binds the port over and over, as the child that was handed it does once. A scan that reaches
/// the port must find the claim first and never bind it.
#[test]
fn a_scan_never_binds_a_port_another_process_holds_a_claim_on() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    // A port in the band nobody has claimed yet; a claim is what this test plants.
    let port = ports::BAND.end - 1 - (std::process::id() % 500) as u16;
    let dir = std::env::temp_dir()
        .join("bynk-test-ports")
        .join(port.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    // pid 1 is alive wherever claims are judged by `/proc`, and everywhere else every pid is.
    let planted = dir.join("1");
    std::fs::write(&planted, b"").unwrap();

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
    let _ = std::fs::remove_file(&planted);
    assert_eq!(
        refused.load(Ordering::Relaxed),
        0,
        "the scan bound a port that another process holds a claim on, so its owner's bind was refused"
    );
}
