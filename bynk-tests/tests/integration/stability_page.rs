//! The Reference's list of experimental items (`reference/bynk-capabilities.md`, "Stability") names
//! exactly the items `bynk-std` marks experimental. A reader uses the list to see where the
//! compatibility promise stops, so an item missing from it reads as promised.

use std::collections::BTreeSet;
use std::path::PathBuf;

const START: &str = "<!-- experimental-items -->";
const END: &str = "<!-- /experimental-items -->";

#[test]
fn the_reference_lists_every_experimental_item() {
    let page = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../site/src/content/docs/reference/bynk-capabilities.md");
    let text = std::fs::read_to_string(&page).unwrap();
    let (_, rest) = text.split_once(START).expect("the list's opening marker");
    let (list, _) = rest.split_once(END).expect("the list's closing marker");
    // The odd segments between backticks are the code spans.
    let listed: BTreeSet<String> = list
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|item| item.starts_with("bynk."))
        .map(str::to_string)
        .collect();
    let shipped: BTreeSet<String> = bynk_std::experimental_items().into_iter().collect();
    let missing: Vec<_> = shipped.difference(&listed).collect();
    let stale: Vec<_> = listed.difference(&shipped).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "the experimental items in {} are out of date\n  not listed: {missing:?}\n  \
         listed but not experimental: {stale:?}",
        page.display()
    );
}
