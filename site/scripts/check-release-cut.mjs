// @ts-check
//! Check that a release has been cut completely (CI/CD redesign S0.4, #4889; #4805):
//!
//!   node site/scripts/check-release-cut.mjs <version>      e.g. 0.884.9 or 1.0.0-rc.1
//!
//! `cargo xtask release-page --apply` writes three things for a release, and the site's own checks
//! fail without any of them: the release page, its entry in the generated Reference sidebar
//! (`site/src/generated/reference-sidebar.json`, `generate-sidebar.mjs` lists a release by reading
//! the releases folder), and its route in `site/src/data/published-routes.txt` (every page the site
//! has published; `check-redirects.mjs` fails on a built page that is missing from it). This names
//! each one that is missing, so the release workflow's `verify` job refuses a tag before anything
//! is built, instead of the site build failing after the tag is pushed (v0.884.5 failed at Verify).
//!
//! It reads files only, so `verify` needs no toolchain and no `node_modules` for it.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), "../..");

/**
 * A release page's file stem: `v0-884-9` for 0.884.9 (Astro drops dots from URLs); a release
 * candidate has a page of its own, `v1-0-0-rc-1` for 1.0.0-rc.1 (#5346). Mirrors
 * `xtask::release_pages::release_stem` and `scripts/ci/release-version.sh page-stem`.
 */
export function stem(version) {
  return `v${version.replaceAll(/[.-]/g, "-")}`;
}

/**
 * What is missing for `version`, one message each; empty when the cut is complete.
 * @param {string} root the repository root
 * @param {string} version
 * @returns {string[]}
 */
export function missing(root, version) {
  const s = stem(version);
  const route = `/reference/releases/${s}/`;
  const page = `site/src/content/docs/reference/releases/${s}.md`;
  const sidebar = "site/src/generated/reference-sidebar.json";
  const routes = "site/src/data/published-routes.txt";
  const read = (rel) => (fs.existsSync(path.join(root, rel)) ? fs.readFileSync(path.join(root, rel), "utf8") : null);
  const out = [];
  if (read(page) === null) out.push(`${page} is missing: the release page`);
  const side = read(sidebar);
  if (side === null || !side.includes(`"link": "${route}"`))
    out.push(`${sidebar} has no entry for ${route}: the release's sidebar entry`);
  const list = read(routes);
  if (list === null || !list.split("\n").includes(route)) out.push(`${routes} has no line ${route}: the release's route`);
  return out;
}

function main(argv) {
  const version = argv[0];
  if (!version || !/^\d+\.\d+\.\d+(-rc\.[1-9]\d*)?$/.test(version)) {
    console.error("usage: node site/scripts/check-release-cut.mjs <major.minor.patch[-rc.N]>");
    process.exit(2);
  }
  const problems = missing(ROOT, version);
  if (problems.length === 0) {
    console.log(`v${version} is cut: its page, its sidebar entry and its route are all present.`);
    return;
  }
  console.error(
    `v${version} is not fully cut:\n` +
      problems.map((p) => `  - ${p}`).join("\n") +
      "\nRun `cargo xtask release-page --apply` on the release commit, and merge it before tagging.",
  );
  process.exit(1);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2));
}
