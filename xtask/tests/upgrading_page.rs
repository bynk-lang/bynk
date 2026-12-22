//! The Book's upgrading page (#3178) is written by the stamp; this keeps a hand
//! edit or a stamp bug from leaving it unordered, empty or ahead of the
//! changelog. Runs under `cargo test`, so CI enforces it with no workflow of
//! its own.

use std::path::Path;
use xtask::release_notes::{UPGRADING_PAGE, check_page};

#[test]
fn upgrading_page_is_consistent() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let page = std::fs::read_to_string(root.join(UPGRADING_PAGE)).unwrap();
    // The versions are what the release pages name (#3868).
    let versions = xtask::release_pages::version_names(root).unwrap();
    let problems = check_page(&page, &versions);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
