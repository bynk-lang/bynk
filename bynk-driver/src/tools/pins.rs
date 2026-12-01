//! The versions of the external tools the toolchain fetches on demand.
//!
//! `WRANGLER_SPEC` is the one place `wrangler@4` is written in production code
//! (#4043): the spawn site, [`super::wrangler::command`], `bynk dev`'s warm-up
//! line and `bynk doctor`'s install hints read it. The test harness runs one exact version of
//! its own (`bynk-tests/tests/wrangler/package.json`, #4578), except for the tests that start
//! `bynk dev`, which run this spec.

/// The TypeScript package a runner fetches when `tsc` is not installed:
/// `typescript@<major>`, the major the generated output is verified against
/// (`bynk_emit::TYPESCRIPT_MAJOR_TESTED`, #1672). Also the package the install
/// advice names.
pub fn typescript_spec() -> String {
    format!("typescript@{}", bynk_emit::TYPESCRIPT_MAJOR_TESTED)
}

/// The `tsx` package a runner fetches when `tsx` is not installed. Unpinned:
/// pinning it would change what a user's `bynk test` fetches (#4003,
/// Decision G).
pub const TSX_SPEC: &str = "tsx";

/// The wrangler package a runner fetches when wrangler is not installed:
/// `wrangler@<major>`, so a new major cannot arrive unannounced. The test
/// harness's smokes run an exact version instead
/// (`bynk-tests/tests/wrangler/package.json`); the tests that start `bynk dev`
/// provision this spec.
pub const WRANGLER_SPEC: &str = "wrangler@4";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typescript_is_pinned_to_the_tested_major() {
        assert_eq!(
            typescript_spec(),
            format!("typescript@{}", bynk_emit::TYPESCRIPT_MAJOR_TESTED)
        );
        let major = typescript_spec()
            .strip_prefix("typescript@")
            .map(str::to_string)
            .unwrap();
        assert!(
            !major.is_empty() && major.bytes().all(|b| b.is_ascii_digit()),
            "a major version alone: {major}"
        );
    }

    #[test]
    fn wrangler_is_pinned_to_a_major() {
        let major = WRANGLER_SPEC.strip_prefix("wrangler@").unwrap();
        assert!(
            !major.is_empty() && major.bytes().all(|b| b.is_ascii_digit()),
            "a major version alone: {major}"
        );
    }

    #[test]
    fn tsx_is_unpinned() {
        assert_eq!(TSX_SPEC, "tsx");
    }
}
