//! Version selection (packaging slice 4a, #2274, decision C): the highest
//! version satisfying every range that reaches a package, one version per
//! package, Cargo-style semver ranges.

use semver::{Version, VersionReq};

use super::protocol::IndexLine;

/// Why no version could be chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoVersion {
    /// No version satisfies every range.
    Conflict,
    /// Some versions satisfy every range, but each needs a newer `bynk`; carries
    /// the smallest minimum among them, the least upgrade that helps.
    Toolchain(String),
    /// Some versions satisfy every range, but the index states a `toolchain`
    /// this `bynk` cannot read as a version. Selection fails closed: such a
    /// version is not chosen, and the value is named.
    UnreadableToolchain(String),
    /// #2330 (B): the locked version still fits, but the registry withdrew
    /// it; carries the version and the (unsanitised) reason.
    Withdrawn(String, String),
}

/// The line to use for a package, from its (verified) `lines`, given every
/// `range` that reaches it. `locked` is the locked version, which wins while
/// it still satisfies every range — even when yanked, but not when withdrawn
/// (#2330: its archive is gone, so the lock can't be kept and nothing else
/// may silently replace it). Otherwise the highest non-yanked, non-withdrawn
/// version satisfying every range whose `toolchain` this `bynk` meets, a development build being
/// compared as the release it leads to.
pub(crate) fn choose<'l>(
    lines: &'l [IndexLine],
    ranges: &[String],
    locked: Option<&str>,
    toolchain: &Version,
) -> Result<&'l IndexLine, NoVersion> {
    let reqs: Vec<VersionReq> = ranges
        .iter()
        .filter_map(|r| VersionReq::parse(r).ok())
        .collect();
    let fits = |l: &IndexLine| {
        Version::parse(&l.version).is_ok_and(|v| reqs.iter().all(|r| r.matches(&v)))
    };
    if let Some(locked) = locked
        && let Some(l) = lines.iter().find(|l| l.version == locked)
        && fits(l)
    {
        return match &l.withdrawn {
            Some(reason) => Err(NoVersion::Withdrawn(l.version.clone(), reason.clone())),
            None => Ok(l),
        };
    }
    let mut candidates: Vec<(Version, &IndexLine)> = lines
        .iter()
        .filter(|l| !l.yanked && l.withdrawn.is_none() && fits(l))
        .filter_map(|l| Version::parse(&l.version).ok().map(|v| (v, l)))
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let toolchain = bynk_project::packages::released_as(toolchain.clone());
    let mut too_new: Option<Version> = None;
    let mut unreadable: Option<String> = None;
    for (_, l) in candidates {
        match l.toolchain.as_deref().map(|t| (t, Version::parse(t))) {
            Some((_, Ok(min))) if min > toolchain => {
                if too_new.as_ref().is_none_or(|least| min < *least) {
                    too_new = Some(min);
                }
            }
            // Fails closed: a value that is not a version is not met.
            Some((raw, Err(_))) => {
                unreadable.get_or_insert_with(|| raw.to_string());
            }
            _ => return Ok(l),
        }
    }
    Err(match (too_new, unreadable) {
        (Some(min), _) => NoVersion::Toolchain(min.to_string()),
        (None, Some(raw)) => NoVersion::UnreadableToolchain(raw),
        (None, None) => NoVersion::Conflict,
    })
}

/// The line `bynk add` takes when it is given no range (#5610): the highest release this `bynk`
/// can use, and a pre-release only when the package offers no release at all. The package having
/// releases that all need a newer `bynk` is an error, not a reason to take a pre-release.
pub(crate) fn choose_latest<'l>(
    lines: &'l [IndexLine],
    toolchain: &Version,
) -> Result<&'l IndexLine, NoVersion> {
    // `*` matches every release and no pre-release.
    match choose(lines, &["*".to_string()], None, toolchain) {
        Err(NoVersion::Conflict) => choose(lines, &[], None, toolchain),
        chosen => chosen,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(version: &str, yanked: bool, toolchain: Option<&str>) -> IndexLine {
        IndexLine {
            name: "acme/money".into(),
            version: version.into(),
            checksum: String::new(),
            deps: vec![],
            npm: vec![],
            toolchain: toolchain.map(str::to_owned),
            yanked,
            withdrawn: None,
            sig: String::new(),
        }
    }

    #[test]
    fn the_highest_version_every_range_admits() {
        let lines = [
            line("1.2.0", false, None),
            line("1.4.2", false, None),
            line("1.5.0", true, None),
            line("2.0.0", false, None),
            line("1.4.9", false, Some("99.0.0")),
        ];
        let tc = Version::parse("0.383.0").unwrap();
        let pick = |ranges: &[&str], locked| {
            choose(
                &lines,
                &ranges.iter().map(|r| r.to_string()).collect::<Vec<_>>(),
                locked,
                &tc,
            )
            .map(|l| l.version.clone())
        };
        assert_eq!(
            pick(&["^1"], None),
            Ok("1.4.2".into()),
            "yanked 1.5.0 and too-new 1.4.9 skipped"
        );
        assert_eq!(pick(&["^1", ">=1.3"], None), Ok("1.4.2".into()));
        assert_eq!(pick(&["^1", "^2"], None), Err(NoVersion::Conflict));
        assert_eq!(
            pick(&["^1"], Some("1.5.0")),
            Ok("1.5.0".into()),
            "a locked yanked version holds"
        );
        assert_eq!(
            pick(&["^1.3"], Some("1.2.0")),
            Ok("1.4.2".into()),
            "a lock outside the range moves"
        );
        assert_eq!(
            pick(&["=1.4.9"], None),
            Err(NoVersion::Toolchain("99.0.0".into()))
        );
    }

    #[test]
    fn with_no_range_a_pre_release_is_taken_only_when_there_is_no_release() {
        let tc = Version::parse("1.0.0").unwrap();
        let pick = |lines: &[IndexLine]| choose_latest(lines, &tc).map(|l| l.version.clone());
        let beta = || line("2.0.0-beta.1", false, None);
        assert_eq!(
            pick(&[
                line("1.0.0", false, None),
                line("1.1.0", true, None),
                line("1.2.0", false, None),
                beta(),
            ]),
            Ok("1.2.0".into())
        );
        // An older release this bynk can use comes before a newer one it can't.
        assert_eq!(
            pick(&[
                line("1.0.0", false, None),
                line("1.2.0", false, Some("9.0.0")),
                beta(),
            ]),
            Ok("1.0.0".into())
        );
        assert_eq!(
            pick(&[line("1.2.0", false, Some("9.0.0")), beta()]),
            Err(NoVersion::Toolchain("9.0.0".into()))
        );
        // No release, or only a yanked one: the highest pre-release.
        assert_eq!(
            pick(&[line("2.0.0-alpha.1", false, None), beta()]),
            Ok("2.0.0-beta.1".into())
        );
        assert_eq!(
            pick(&[line("1.0.0", true, None), beta()]),
            Ok("2.0.0-beta.1".into())
        );
        assert_eq!(pick(&[]), Err(NoVersion::Conflict));
    }

    #[test]
    fn a_development_build_meets_the_minimum_its_release_will() {
        let ranges = vec!["^1".to_string()];
        let lines = [line("1.0.0", false, Some("1.1.0"))];
        let met =
            |bynk: &str| choose(&lines, &ranges, None, &Version::parse(bynk).unwrap()).is_ok();
        assert!(met("1.1.0-dev") && met("1.1.0"));
        assert!(!met("1.0.0") && !met("1.0.0-rc.1.dev"));
    }

    #[test]
    fn a_toolchain_that_is_not_a_version_fails_closed_and_is_named() {
        let tc = Version::parse("0.925.0").unwrap();
        let ranges = vec!["^1".to_string()];
        let pick =
            |lines: &[IndexLine]| choose(lines, &ranges, None, &tc).map(|l| l.version.clone());
        // Never chosen, even though nothing else is wrong with it.
        assert_eq!(
            pick(&[line("1.4.0", false, Some(">=0.9"))]),
            Err(NoVersion::UnreadableToolchain(">=0.9".into()))
        );
        // An older, readable version is chosen over it.
        assert_eq!(
            pick(&[
                line("1.4.0", false, Some("^0.9")),
                line("1.3.0", false, Some("0.9.0"))
            ]),
            Ok("1.3.0".into())
        );
        // The least upgrade that helps is named when every version is too new.
        assert_eq!(
            pick(&[
                line("1.4.0", false, Some("0.940.0")),
                line("1.3.0", false, Some("0.930.0"))
            ]),
            Err(NoVersion::Toolchain("0.930.0".into()))
        );
    }

    #[test]
    fn a_withdrawn_version_is_never_chosen_not_even_locked() {
        let mut gone = line("1.4.2", true, None);
        gone.withdrawn = Some("a takedown".into());
        // A mirror may serve `withdrawn` without `yanked`; it still excludes.
        let mut unyanked = line("1.5.0", false, None);
        unyanked.withdrawn = Some("malware".into());
        let lines = [line("1.2.0", false, None), gone, unyanked];
        let tc = Version::parse("0.383.0").unwrap();
        let ranges = vec!["^1".to_string()];
        assert_eq!(
            choose(&lines, &ranges, None, &tc).map(|l| l.version.clone()),
            Ok("1.2.0".into())
        );
        assert_eq!(
            choose(&lines, &ranges, Some("1.4.2"), &tc).map(|l| l.version.clone()),
            Err(NoVersion::Withdrawn("1.4.2".into(), "a takedown".into()))
        );
        // A lock outside the ranges moves as before, past the withdrawn ones.
        assert_eq!(
            choose(&lines, &["<1.3".to_string()], Some("1.4.2"), &tc).map(|l| l.version.clone()),
            Ok("1.2.0".into())
        );
    }
}
