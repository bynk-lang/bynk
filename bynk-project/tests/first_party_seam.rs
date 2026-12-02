//! #2413 (Decision E): the first-party pin is resolved in one place, and only
//! a `test-first-party` build may override it.
//!
//! This is an integration test, so the library is compiled as a release
//! build would be: without `cfg(test)`. Run on its own
//! (`cargo test -p bynk-project --test first_party_seam`) the feature is off,
//! which is how `release.yml` runs it. The workspace's test run turns the
//! feature on through `bynk`'s tests, and the other test below runs instead.

use bynk_project::lock::{FIRST_PARTY, first_party};

const VAR: &str = "BYNK_TEST_FIRST_PARTY";

/// Without the feature the override doesn't exist: the variable is not read,
/// whatever it says, and the pin is the constant.
#[cfg(not(feature = "test-first-party"))]
#[test]
fn the_override_is_unavailable_without_the_feature() {
    // SAFETY: this file holds a single test per cfg, so nothing else reads
    // the environment concurrently.
    unsafe { std::env::set_var(VAR, "file:///attacker ed25519:AAAA") };
    let pinned = first_party();
    unsafe { std::env::remove_var(VAR) };
    assert_eq!(
        pinned,
        FIRST_PARTY.map(|(i, k)| (i.to_string(), k.to_string()))
    );
}

#[cfg(feature = "test-first-party")]
#[test]
fn the_override_applies_only_when_well_formed() {
    // SAFETY: a single test in this binary; nothing else reads the environment.
    unsafe { std::env::set_var(VAR, "file:///local ed25519:AAAA") };
    assert_eq!(
        first_party(),
        Some(("file:///local".to_string(), "ed25519:AAAA".to_string()))
    );
    // Malformed: unavailable, never the constant and never half an override.
    for bad in ["", "no-space", " key", "index "] {
        unsafe { std::env::set_var(VAR, bad) };
        assert_eq!(first_party(), None, "{bad:?}");
    }
    unsafe { std::env::remove_var(VAR) };
    assert_eq!(
        first_party(),
        FIRST_PARTY.map(|(i, k)| (i.to_string(), k.to_string()))
    );
}
