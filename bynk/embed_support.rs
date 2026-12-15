//! #5450: what `bynk/build.rs` embeds from the site, and where a crate package keeps it.
//!
//! Shared by `build.rs` and `cargo xtask stage-crate-assets` (each `#[path]`-includes this file),
//! so the build and the packaging step cannot disagree about a file's name or where it comes from.

use std::path::Path;

/// The embedded files that are copied from the site, as `(name, path under site/)`. The name is
/// both the file the build writes to `OUT_DIR` and the file a crate package carries in `embedded/`.
pub const SITE_INPUTS: [(&str, &str); 3] = [
    ("book.txt", "public/llms-full.txt"),
    ("book-aliases.json", "src/data/book-aliases.json"),
    ("upgrading.md", "src/content/docs/reference/upgrading.md"),
];

/// The embedded list of every released version, assembled from the release pages.
pub const RELEASE_VERSIONS: &str = "release-versions.txt";

/// The release pages that list the versions, under `site/`.
pub const RELEASES_DIR: &str = "src/content/docs/reference/releases";

/// Every embedded file's name, in a fixed order. Only the xtask uses it; the build script does not.
#[allow(dead_code)]
pub fn names() -> Vec<&'static str> {
    SITE_INPUTS
        .iter()
        .map(|(name, _)| *name)
        .chain([RELEASE_VERSIONS])
        .collect()
}

/// The `| **vX** |` rows of the release pages in `dir`, one version per line.
///
/// Each release page tabulates the increments it contains, so the union over the pages is every
/// release. Pages are read in name order so the list is the same wherever it is built.
pub fn release_versions(dir: &Path) -> String {
    let mut pages: Vec<_> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    pages.sort();
    let mut versions = Vec::new();
    for page in pages
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
    {
        for line in std::fs::read_to_string(page).unwrap_or_default().lines() {
            if let Some(rest) = line.strip_prefix("| **v")
                && let Some((version, _)) = rest.split_once("**")
            {
                versions.push(version.to_string());
            }
        }
    }
    versions.join("\n")
}
