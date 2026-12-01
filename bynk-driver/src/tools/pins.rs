//! The versions of the external tools the toolchain fetches on demand.
//!
//! `WRANGLER_SPEC` is the one place the Wrangler version is written in production code
//! (#4043): the spawn site, [`super::wrangler::command`], `bynk dev`'s warm-up
//! line and `bynk doctor`'s install hints read it. It is one exact version, the one the test
//! suite runs, so the CLI, the harness and CI's pre-warm steps all use the same Wrangler (#4578).
//! `bynk-tests/tests/wrangler/package.json` is where Dependabot proposes a bump, and
//! `BYNK_BLESS=1 cargo test -p bynk-tests --test it the_wrangler_pin` copies it here.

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

/// The wrangler package a runner fetches when wrangler is not installed: one exact version, so a
/// release that is broken or half-published cannot reach a user's first `bynk dev` or deploy until a
/// pull request has moved the pin. An installed wrangler is the user's own and wins over this.
pub const WRANGLER_SPEC: &str = "wrangler@4.169.1";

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
    fn wrangler_is_pinned_to_an_exact_version() {
        let version = WRANGLER_SPEC.strip_prefix("wrangler@").unwrap();
        let parts: Vec<&str> = version.split('.').collect();
        assert!(
            parts.len() == 3
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
            "major.minor.patch: {version}"
        );
    }

    #[test]
    fn tsx_is_unpinned() {
        assert_eq!(TSX_SPEC, "tsx");
    }
}
