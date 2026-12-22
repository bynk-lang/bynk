//! Which part of the 1.0 promise a change touches (ADR `declared-surface`, track
//! `release-versioning-and-compatibility` D2).
//!
//! Every pending file names one or more tiers in `surface:`. The tier decides what the change may
//! do once 1.0.0 has shipped, and [`problems`] refuses a declaration the promise does not allow.
//! It judges what the author *declares*; the compatibility corpus is the check on what the code
//! does.

use std::path::Path;
use std::process::Command;

use crate::stamp::Version;
use crate::{Pending, pr_attribution::own_pending_files};

/// A tier of the 1.0 promise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Surface {
    /// The Foundations layer, as `design/bynk-1.0-definition.md` lists it.
    Foundations,
    /// Stable built-in types, kernel methods and `bynk.*` commons.
    StableCore,
    /// Stable capabilities and platform adapters.
    StablePlatform,
    /// How an existing stored class is encoded.
    State,
    /// The published cross-context wire format.
    Wire,
    /// Anything behind `[unstable] allow`, or a gated language feature.
    Experimental,
    /// The CLI, the language server, the formatter and the editor protocol.
    Tooling,
    /// Emitted TypeScript, compiler internals, CI, docs.
    Internal,
}

impl Surface {
    pub const ALL: [Surface; 8] = [
        Surface::Foundations,
        Surface::StableCore,
        Surface::StablePlatform,
        Surface::State,
        Surface::Wire,
        Surface::Experimental,
        Surface::Tooling,
        Surface::Internal,
    ];

    /// The name a pending file and the ledger write.
    pub fn name(self) -> &'static str {
        match self {
            Surface::Foundations => "foundations",
            Surface::StableCore => "stable-core",
            Surface::StablePlatform => "stable-platform",
            Surface::State => "state",
            Surface::Wire => "wire",
            Surface::Experimental => "experimental",
            Surface::Tooling => "tooling",
            Surface::Internal => "internal",
        }
    }

    pub fn from_name(name: &str) -> Option<Surface> {
        Surface::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// `surfaces` as a pending file and the ledger write them: `stable-core,tooling`.
pub fn list(surfaces: &[Surface]) -> String {
    let names: Vec<&str> = surfaces.iter().map(|s| s.name()).collect();
    names.join(",")
}

/// Parse a `surface:` value. Every bad entry is reported, not only the first.
pub fn parse_list(value: &str) -> Result<Vec<Surface>, Vec<String>> {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for entry in value.split(',').map(str::trim) {
        match Surface::from_name(entry) {
            Some(s) if out.contains(&s) => {
                errors.push(format!("surface lists `{entry}` twice"));
            }
            Some(s) => out.push(s),
            None => errors.push(format!(
                "surface entry {entry:?} is not a tier of the 1.0 promise (one of: {}); see \
                 design/pending/README.md",
                Surface::ALL.map(Surface::name).join(", ")
            )),
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// Whether the 1.0 promise is in force on a tree at `version`: from 1.0.0 until a 2.0 line opens.
/// A 1.0.0 candidate comes before it, so breaking changes are still allowed there
/// (`design/bynk-release-discipline.md` Part 4).
pub fn frozen(version: Version) -> bool {
    version.major == 1 && version.rc.is_none()
}

/// What the promise does not allow in `p`, on a tree at `version`.
pub fn problems(p: &Pending, version: Version) -> Vec<String> {
    let mut out = Vec::new();
    let has = |s: Surface| p.surface.contains(&s);
    let core = has(Surface::Foundations) || has(Surface::StableCore);

    // A key that explains an exception belongs with the tier it is an exception for.
    if p.carve_out.is_some() && !(has(Surface::StablePlatform) && p.breaking.is_some()) {
        out.push(
            "carve_out is only for a `breaking:` change to `surface: stable-platform`".to_string(),
        );
    }
    if p.soundness.is_some() && !(core && p.breaking.is_some()) {
        out.push(
            "soundness is only for a `breaking:` change to `surface: foundations` or `stable-core`"
                .to_string(),
        );
    }
    if has(Surface::State) {
        if p.reencodes.is_empty() {
            out.push(
                "`surface: state` needs `reencodes:`, naming the classes whose generated \
                 re-encoding step ships in this change"
                    .to_string(),
            );
        }
        if p.breaking.is_some() {
            out.push(
                "`surface: state` can't be `breaking:`: with its re-encoding step shipped, stored \
                 data stays readable, and without one the change is not allowed"
                    .to_string(),
            );
        }
    } else if !p.reencodes.is_empty() {
        out.push("reencodes is only for `surface: state`".to_string());
    }

    if frozen(version) && p.breaking.is_some() {
        if core && p.soundness.is_none() {
            out.push(
                "a `breaking:` change to `foundations` or `stable-core` waits for 2.0. The one \
                 exception is a program the checker should always have refused: `soundness:` names \
                 the documented guarantee it breaks. If only another tier's part breaks, make that \
                 part its own pull request"
                    .to_string(),
            );
        }
        if has(Surface::StablePlatform) && p.carve_out.is_none() {
            out.push(
                "a `breaking:` change to `stable-platform` needs `carve_out:`, naming the change \
                 the platform made. A redesign of our own waits for 2.0"
                    .to_string(),
            );
        }
    }
    out
}

/// The page that states the wire format's version.
pub const WIRE_FORMAT_PAGE: &str = "site/src/content/docs/reference/wire-format.md";

/// The version in the page's title, `title: Wire format (version 1)`.
pub fn wire_version(page: &str) -> Option<u32> {
    page.lines()
        .find_map(|l| l.strip_prefix("title: Wire format (version "))?
        .strip_suffix(')')?
        .parse()
        .ok()
}

/// Whether the files in `own` (the change's own pending files, `(name, text)`) break the wire
/// format without moving its version from `before` to a later `after`. A change that only adds to
/// the format stays within its version, as the format's own rules say.
pub fn wire_problems(
    own: &[(String, String)],
    before: Option<u32>,
    after: Option<u32>,
) -> Vec<String> {
    if after > before {
        return Vec::new();
    }
    own.iter()
        .filter_map(|(name, text)| {
            let p = crate::validate(name, text).ok()?;
            (p.surface.contains(&Surface::Wire) && p.breaking.is_some()).then(|| {
                format!(
                    "{name}: a `breaking:` change to `surface: wire` needs a new wire-format \
                     version in the same change ({WIRE_FORMAT_PAGE} still says {})",
                    after.map_or("none".to_string(), |v| format!("version {v}"))
                )
            })
        })
        .collect()
}

/// [`wire_problems`] for the tree at `root` against the revision `base`. Nothing is asked before
/// the promise is in force. An unreadable base is an error: the check must not pass by not looking.
pub fn check_wire_against(root: &Path, base: &str) -> Result<(), Vec<String>> {
    let cargo =
        std::fs::read_to_string(root.join("Cargo.toml")).map_err(|e| vec![e.to_string()])?;
    if !crate::stamp::parse_workspace_version(&cargo).is_some_and(frozen) {
        return Ok(());
    }
    let git = |args: &[&str]| -> Result<String, Vec<String>> {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .map_err(|e| vec![format!("cannot run git: {e}")])?;
        if !out.status.success() {
            return Err(vec![format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            )]);
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let is_pending = |name: &str| name.ends_with(".md") && name != "README.md";

    let mut theirs = Vec::new();
    for path in git(&["ls-tree", "--name-only", base, "design/pending/"])?.lines() {
        let name = path.rsplit('/').next().unwrap_or(path);
        if is_pending(name) {
            theirs.push((name.to_string(), git(&["show", &format!("{base}:{path}")])?));
        }
    }
    let mut ours = Vec::new();
    let dir = root.join("design/pending");
    for entry in std::fs::read_dir(&dir).map_err(|e| vec![e.to_string()])? {
        let entry = entry.map_err(|e| vec![e.to_string()])?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_pending(&name) {
            let text = std::fs::read_to_string(entry.path()).map_err(|e| vec![e.to_string()])?;
            ours.push((name, text));
        }
    }
    ours.sort();

    let before = wire_version(&git(&["show", &format!("{base}:{WIRE_FORMAT_PAGE}")])?);
    let page =
        std::fs::read_to_string(root.join(WIRE_FORMAT_PAGE)).map_err(|e| vec![e.to_string()])?;
    let found = wire_problems(
        &own_pending_files(&ours, &theirs),
        before,
        wire_version(&page),
    );
    if found.is_empty() { Ok(()) } else { Err(found) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(front: &str) -> Pending {
        crate::validate(
            "x.md",
            &format!("---\nlevel: minor\nchangelog: x\n{front}---\n"),
        )
        .unwrap_or_else(|e| panic!("{front:?}: {e:?}"))
    }

    fn at(version: &str, front: &str) -> Vec<String> {
        problems(&pending(front), Version::parse(version).unwrap())
    }

    #[test]
    fn names_round_trip() {
        for s in Surface::ALL {
            assert_eq!(Surface::from_name(s.name()), Some(s));
        }
        assert_eq!(
            parse_list("stable-core, tooling").unwrap(),
            [Surface::StableCore, Surface::Tooling]
        );
        assert_eq!(
            list(&[Surface::StableCore, Surface::Tooling]),
            "stable-core,tooling"
        );
        assert_eq!(parse_list("stable, core").unwrap_err().len(), 2);
        assert!(parse_list("wire,wire").unwrap_err()[0].contains("twice"));
        assert!(parse_list("").is_err());
    }

    #[test]
    fn the_promise_is_in_force_from_1_0_0_to_2_0() {
        for (version, expected) in [
            ("0.940.0", false),
            ("1.0.0-rc.26", false),
            ("1.0.0", true),
            ("1.4.2", true),
            ("2.0.0-rc.1", false),
            ("2.0.0", false),
        ] {
            assert_eq!(
                frozen(Version::parse(version).unwrap()),
                expected,
                "{version}"
            );
        }
    }

    #[test]
    fn a_core_break_waits_for_2_0_unless_it_is_a_soundness_fix() {
        for tier in ["foundations", "stable-core", "tooling, foundations"] {
            let front = format!("surface: {tier}\nbreaking: `a` is gone\n");
            assert!(at("1.0.0-rc.26", &front).is_empty(), "{tier}");
            assert!(at("1.1.0", &front)[0].contains("waits for 2.0"), "{tier}");
            assert!(at("2.0.0", &front).is_empty(), "{tier}");
            let sound = format!("{front}soundness: a refined value meets its refinement\n");
            assert!(at("1.1.0", &sound).is_empty(), "{tier}");
            // A carve-out is about the platform, so it does not excuse this one.
            let carved = format!("{front}carve_out: Cloudflare withdrew it\n");
            assert!(!at("1.1.0", &carved).is_empty(), "{tier}");
        }
        assert!(at("1.1.0", "surface: foundations\n").is_empty());
    }

    #[test]
    fn a_platform_break_needs_the_carve_out() {
        let front = "surface: stable-platform\nbreaking: `Kv.list` is gone\n";
        assert!(at("1.1.0", front)[0].contains("carve_out"));
        assert!(at("1.0.0-rc.26", front).is_empty());
        let carved = format!("{front}carve_out: Cloudflare withdrew list\n");
        assert!(at("1.1.0", &carved).is_empty());
        let sound = format!("{front}soundness: x\n");
        assert_eq!(at("1.1.0", &sound).len(), 2);
    }

    #[test]
    fn a_state_change_ships_its_step_and_never_breaks() {
        for version in ["1.0.0-rc.26", "1.1.0"] {
            assert!(at(version, "surface: state\n")[0].contains("reencodes"));
            let shipped = "surface: state\nreencodes: Cart, shop.Order\n";
            assert!(at(version, shipped).is_empty());
            let breaking = format!("{shipped}breaking: old carts are lost\n");
            assert!(at(version, &breaking)[0].contains("can't be `breaking:`"));
        }
    }

    #[test]
    fn the_unpromised_tiers_may_break() {
        for tier in ["experimental", "tooling", "internal", "wire"] {
            let front = format!("surface: {tier}\nbreaking: `a` is gone\n");
            assert!(at("1.1.0", &front).is_empty(), "{tier}");
        }
    }

    #[test]
    fn an_exception_without_its_tier_is_refused() {
        for front in [
            "surface: internal\ncarve_out: x\n",
            "surface: stable-platform\ncarve_out: x\n",
            "surface: foundations\nsoundness: x\n",
            "surface: tooling\nbreaking: y\nsoundness: x\n",
            "surface: tooling\nreencodes: Cart\n",
        ] {
            assert_eq!(at("1.0.0-rc.26", front).len(), 1, "{front}");
        }
    }

    #[test]
    fn a_wire_break_moves_the_wire_version() {
        assert_eq!(
            wire_version("---\ntitle: Wire format (version 12)\n---\n"),
            Some(12)
        );
        let file = |front: &str| {
            vec![(
                "x.md".to_string(),
                format!("---\nlevel: minor\nchangelog: x\nsurface: wire\n{front}---\n"),
            )]
        };
        let breaking = file("breaking: the header is renamed\n");
        assert_eq!(wire_problems(&breaking, Some(1), Some(1)).len(), 1);
        assert_eq!(wire_problems(&breaking, Some(2), Some(1)).len(), 1);
        assert!(wire_problems(&breaking, Some(1), Some(2)).is_empty());
        assert!(wire_problems(&file(""), Some(1), Some(1)).is_empty());
    }

    /// The page's title is where the version is read from, so it must keep this shape.
    #[test]
    fn the_real_page_states_its_version() {
        let page = std::fs::read_to_string(crate::repo_root().join(WIRE_FORMAT_PAGE)).unwrap();
        assert!(wire_version(&page).is_some());
    }
}
