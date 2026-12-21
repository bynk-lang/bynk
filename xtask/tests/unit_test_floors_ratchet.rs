//! The unit-test floors (back-half paydown 3.4): no product crate's own unit tests may fall
//! below the density committed in `xtask/unit-test-floors.txt`. `cargo xtask unit-test-floors`
//! prints the readings; `--apply` raises the floors.

use std::path::PathBuf;

#[test]
fn no_crate_falls_below_its_unit_test_floor() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let floors = xtask::unit_test_floors::read_floors(&root).unwrap_or_else(|e| panic!("{e}"));
    let problems =
        xtask::unit_test_floors::violations(&xtask::unit_test_floors::measure(&root), &floors);
    assert!(
        problems.is_empty(),
        "unit-test floors (back-half paydown 3.4):\n  {}",
        problems.join("\n  ")
    );
}
