// @ts-check
//! Fail if the user documentation points at the project's own history: an ADR, an
//! issue or pull request number, or a `v0.N` version. The docs under
//! `src/content/docs` describe the current release, which is not named; a reader
//! is using it, so how it got there is noise, and ADRs, issues and PRs are for
//! the project, not the audience (see "Document the present" in
//! `project/contributing/documentation.md`).
//!
//! Three patterns are found, anywhere in a Markdown or MDX page, code fences
//! included:
//!
//!   adr      `ADR 0064`, `ADR-1192`
//!   issue    `#3939`, with 3 to 5 digits and not part of a heading anchor
//!            (`#732-expressions`), a numeric entity (`&#106;`) or a longer
//!            number or word (`#123456`, `C#12`); and a link to an issue or pull
//!            request on GitHub
//!   version  `v0.90`, `v0.330.4`
//!
//! A heading id that keeps an old anchor has no dot (`{#indexes-v093}`), so it is
//! not a hit. Out of scope: `reference/releases/**` (the release notes are
//! history), `reference/upgrading.md` (the upgrade guide), the generated pages
//! (`reference/stdlib/**` from `bynk-std`, and any page whose banner says it is
//! generated; fix their source, not the page). The blog is not in this tree.
//!
//! A line that has to carry one of these goes in `ALLOWLIST`, with the reason.
//! Keep it short: a legitimate case is rare (a CSS colour, or an issue number a
//! reader must use).
//!
//!   node scripts/check-no-meta-references.mjs              report hits; non-zero if any
//!   node scripts/check-no-meta-references.mjs --root <dir>  scan another docs tree
//!
//! Its tests: `node --test scripts/check-no-meta-references.test.mjs`.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const DOCS = path.join(HERE, "../src/content/docs");

/** The pages (by path prefix under the docs root) the rule does not apply to. */
export const EXCLUDED = [
  "reference/releases/",
  "reference/upgrading.md",
  "reference/stdlib/",
];

/**
 * A line that may carry a match: `file` is the page under the docs root, `text`
 * a substring of the line, `reason` why it stays.
 * @type {{ file: string, text: string, reason: string }[]}
 */
export const ALLOWLIST = [
  // The style guide shows the patterns it forbids.
  { file: "project/contributing/documentation.md", text: "`ADR 0064`", reason: "the style guide's example of an ADR reference" },
  { file: "project/contributing/documentation.md", text: "`#3939`", reason: "the style guide's example of an issue number" },
  { file: "project/contributing/documentation.md", text: "`v0.110`", reason: "the style guide's example of a version" },
];

/** @type {{ kind: string, pattern: RegExp }[]} */
const PATTERNS = [
  { kind: "adr", pattern: /\bADR[ -]\d{4}\b/g },
  { kind: "issue", pattern: /(?<![\w&/#.-])#\d{3,5}\b(?![-\w])/g },
  { kind: "issue", pattern: /github\.com\/[\w.-]+\/[\w.-]+\/(?:issues|pull)\/\d+/g },
  { kind: "version", pattern: /\bv0\.\d+/g },
];

/**
 * Every match in `text`, in line order.
 * @param {string} text
 * @returns {{ kind: string, match: string, line: number, text: string }[]}
 */
export function findMetaReferences(text) {
  /** @type {{ kind: string, match: string, line: number, text: string }[]} */
  const found = [];
  text.split("\n").forEach((line, i) => {
    for (const { kind, pattern } of PATTERNS) {
      for (const m of line.matchAll(pattern)) {
        found.push({ kind, match: m[0], line: i + 1, text: line });
      }
    }
  });
  return found.sort((a, b) => a.line - b.line);
}

/**
 * The findings in one page, less the allowlisted lines.
 * @param {string} file the page's path under the docs root, with `/` separators
 * @param {string} text
 * @param {{ file: string, text: string, reason: string }[]} allowlist
 */
export function scanText(file, text, allowlist = ALLOWLIST) {
  return findMetaReferences(text)
    .filter((f) => !allowlist.some((a) => a.file === file && f.text.includes(a.text)))
    .map((f) => ({ file, ...f }));
}

/** A generated page says so near the top, and its source is what to fix. */
function isGenerated(/** @type {string} */ text) {
  return /GENERATED FILE|Generated from/i.test(text.split("\n").slice(0, 12).join("\n"));
}

/** @param {string} dir @returns {string[]} */
function pagesUnder(dir) {
  /** @type {string[]} */
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...pagesUnder(full));
    else if (/\.mdx?$/.test(entry.name)) out.push(full);
  }
  return out;
}

/**
 * Every finding under `root`, ordered by page then line.
 * @param {string} root the docs root
 * @param {{ allowlist?: { file: string, text: string, reason: string }[] }} [options]
 */
export function scanTree(root, options = {}) {
  const allowlist = options.allowlist ?? ALLOWLIST;
  const pages = pagesUnder(root)
    .map((f) => path.relative(root, f).split(path.sep).join("/"))
    .filter((rel) => !EXCLUDED.some((x) => rel === x || rel.startsWith(x)))
    .sort();
  return pages.flatMap((rel) => {
    const text = fs.readFileSync(path.join(root, rel), "utf8");
    return isGenerated(text) ? [] : scanText(rel, text, allowlist);
  });
}

function main() {
  const args = process.argv.slice(2);
  const i = args.indexOf("--root");
  const root = i >= 0 && args[i + 1] ? path.resolve(args[i + 1]) : DOCS;
  if (!fs.existsSync(root)) {
    console.error(`check-no-meta-references: no docs tree at ${root}.`);
    process.exit(2);
  }
  const found = scanTree(root);
  if (found.length > 0) {
    console.error(
      `${found.length} reference(s) to the project's history in the user documentation.\n` +
        "The docs describe the current release only: state the reason in a sentence, or drop it.\n",
    );
    for (const f of found) console.error(`  ${f.file}:${f.line}: [${f.kind}] ${f.match}\n      ${f.text.trim().slice(0, 160)}`);
    console.error(
      "\nA line that must keep one goes in ALLOWLIST in scripts/check-no-meta-references.mjs, with its reason.",
    );
    process.exit(1);
  }
  console.log("check-no-meta-references: no ADR, issue or v0.N references in the user documentation.");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
