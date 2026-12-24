// @ts-check
//! Generate (or verify) llms-full.txt — the whole Bynk Book inlined into one
//! file for LLM context (documentation track). It concatenates the committed
//! Book pages in sidebar order, expanding the mdBook authoring directives with
//! the same committed data the site's remark plugin uses (`generated/grammar.json`,
//! `generated/grammar-semantics.json`, the `diagnostics/` fixtures) — so it can't
//! drift from what the site renders, and code fences stay pristine (HTML
//! extraction would mangle the Expressive Code markup).
//!
//!   node scripts/build-llms-full.mjs            regenerate site/public/llms-full.txt
//!   node scripts/build-llms-full.mjs --check     fail (non-zero) if out of date
//!   node scripts/build-llms-full.mjs --out FILE  write the bundle to FILE instead (tests)
//!
//! The `site` CI job runs `--check`. Served at bynk-lang.org/llms-full.txt.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const DOCS = path.join(HERE, "../src/content/docs");
const GENERATED = path.join(HERE, "../src/generated");
const INCLUDE_BASE = path.join(HERE, "../src"); // `diagnostics/…` resolves against this
const REPO_ROOT = path.join(HERE, "../.."); // site/scripts → site → repo root (`<Example src>` is repo-relative)
const OUT = path.join(HERE, "../public/llms-full.txt");
// The Book, then the Reference (web presence slice 5), each in its sidebar's order.
const SIDEBARS = ["sidebar.json", "reference-sidebar.json"].map((f) => path.join(GENERATED, f));
const CARGO_TOML = path.join(HERE, "../../Cargo.toml");
// Bynk by Example has no sidebar file (its sidebar is `autogenerate`d in astro.config.mjs),
// so it is walked from the content folder, after the Book and the Reference.
const BY_EXAMPLE = path.join(DOCS, "by-example");

const GRAMMAR = JSON.parse(fs.readFileSync(path.join(GENERATED, "grammar.json"), "utf8"));
const SEMANTICS = JSON.parse(fs.readFileSync(path.join(GENERATED, "grammar-semantics.json"), "utf8"));

const RULE = /^\{\{#(grammar|grammar-semantics)\s+(\S+)\}\}$/;
const INCLUDE = /\{\{#include\s+(\S+)\}\}/g;
// MDX-only lines in a `.mdx` Book page: a component import (not content, dropped)
// and a self-closing `<Example src="…" />` (inlined as a fenced block, since the
// rendered page shows that source and the LLM index should carry it too).
const MDX_IMPORT = /^import\s+(?:\w+|\{[^}]*\})\s+from\s+["'][^"']+["'];?\s*$/;
// `[^>]` spans newlines, so a tag split over several lines (`<Example\n  src={[…]}\n  project="x"\n/>`)
// is one match once its lines are joined.
const EXAMPLE = /<Example\b([^>]*?)\/>/g;
// A Starlight card in a by-example index page: rendered as a link list item.
const LINK_CARD = /^\s*<LinkCard\b[^>]*?\btitle="([^"]+)"[^>]*?\bhref="([^"]+)"(?:[^>]*?\bdescription="([^"]*)")?[^>]*\/>\s*$/;
const CARD_GRID = /^\s*<\/?CardGrid>\s*$/;

/** Flatten the sidebars into routes in reading order (deduped). */
function routesInOrder() {
  const routes = [];
  const seen = new Set();
  const walk = (entries) => {
    for (const e of entries) {
      if (e.link && !seen.has(e.link)) {
        seen.add(e.link);
        routes.push(e.link);
      }
      if (e.items) walk(e.items);
    }
  };
  for (const file of SIDEBARS) walk(JSON.parse(fs.readFileSync(file, "utf8")));
  return routes;
}

/** A `/book/<slug>/` or `/reference/<slug>/` route → the committed source page,
 *  or null if missing: `rel` is relative to its tree's folder and `tree` names
 *  it. A page is usually `.md`, but one that hosts a component (e.g. a
 *  `<Example>` embed) is `.mdx`; both resolve to the same route. */
function pageForRoute(route) {
  const tree = /^\/(book|reference)\//.exec(route)?.[1];
  if (!tree) return null;
  const slug = route.slice(tree.length + 2).replace(/\/$/, "");
  const candidates =
    slug === ""
      ? ["index.md", "index.mdx"]
      : [`${slug}.md`, `${slug}.mdx`, `${slug}/index.md`, `${slug}/index.mdx`];
  for (const rel of candidates) {
    const file = path.join(DOCS, tree, rel);
    if (fs.existsSync(file)) return { file, rel, tree };
  }
  return null;
}

/** The `src` of an `<Example>` tag's attributes: `src="a"` or `src={["a", "b"]}`. */
function exampleSources(attrs) {
  const one = /\bsrc=["']([^"']+)["']/.exec(attrs)?.[1];
  if (one) return [one];
  const list = /\bsrc=\{\s*\[([^\]]*)\]\s*\}/.exec(attrs)?.[1];
  const many = [...(list ?? "").matchAll(/["']([^"']+)["']/g)].map((m) => m[1]);
  return many;
}

/** Inline every self-closing `<Example src="…" />` (or `src={["…", "…"]}`) as a
 *  ```bynk fence of its source — the same source the component renders — so the LLM
 *  index shows the code, not the tag. A tag with several sources gets one fence per
 *  file, each under its path. Fails loud on a tag it can't resolve (never a silent drop).
 *  `line` may hold a whole tag joined from several lines. */
function inlineExamples(line, where) {
  const replaced = line.replace(EXAMPLE, (_m, attrs) => {
    const sources = exampleSources(attrs);
    if (sources.length === 0) throw new Error(`${where}: <Example> without a string src= — cannot inline`);
    const fences = sources.map((src) => {
      const code = fs.readFileSync(path.join(REPO_ROOT, src), "utf8").replace(/\n+$/, "");
      return (sources.length > 1 ? `\`${src}\`:\n\n` : "") + "```bynk\n" + code + "\n```";
    });
    return fences.join("\n\n");
  });
  if (replaced.includes("<Example")) {
    throw new Error(`${where}: could not inline a <Example> tag (malformed?)`);
  }
  return replaced;
}

/** Expand the authoring directives in one page's body (frontmatter stripped),
 *  matching the remark plugin's scoping so literal examples are left alone:
 *  `{{#grammar}}`/`{{#grammar-semantics}}` expand only as a standalone line
 *  outside a code fence (the plugin runs them on paragraphs); `{{#include}}`
 *  expands only inside a fence (where the real fixtures live, never the inline
 *  `` `{{#include …}}` `` examples). */
function expand(markdown, where) {
  const front = /^---\n([\s\S]*?)\n---\n/.exec(markdown);
  const body = markdown.replace(/^---\n[\s\S]*?\n---\n/, "");
  const out = [];
  let inFence = false;
  const lines = body.split("\n");
  for (let i = 0; i < lines.length; i++) {
    let line = lines[i];
    // An `<Example` tag split over lines: join up to the line that closes it.
    if (!inFence && line.includes("<Example") && !line.includes("/>")) {
      let j = i;
      while (j + 1 < lines.length && !lines[j].includes("/>")) j++;
      line = lines.slice(i, j + 1).join("\n");
      i = j;
    }
    if (/^\s*```/.test(line)) {
      inFence = !inFence;
      out.push(line);
    } else if (inFence) {
      out.push(line.replace(INCLUDE, (_m, rel) => readInclude(rel, where)));
    } else if (MDX_IMPORT.test(line)) {
      // MDX component import — machinery, not content; drop it.
    } else if (line.includes("<Example")) {
      out.push(inlineExamples(line, where));
    } else if (CARD_GRID.test(line)) {
      // A by-example index's card wrapper: layout, not content.
    } else if (LINK_CARD.test(line)) {
      const [, title, href, description] = LINK_CARD.exec(line);
      out.push(`- [${title}](${href})${description ? ` — ${description}` : ""}`);
    } else {
      const m = RULE.exec(line.trim());
      out.push(m ? (m[1] === "grammar" ? grammarBlock(m[2], where) : semanticsText(m[2])) : line);
    }
  }
  return withTasks(withTitle(out, front?.[1]), front?.[1]).join("\n");
}

/** The `tasks:` list of a page's frontmatter (a recipe's plain-word phrases, track D4), or `[]`. */
function tasksOf(frontmatter) {
  const lines = (frontmatter ?? "").split("\n");
  const at = lines.findIndex((l) => /^tasks:\s*$/.test(l));
  if (at === -1) return [];
  const tasks = [];
  for (const line of lines.slice(at + 1)) {
    const item = /^\s+-\s+(.+?)\s*$/.exec(line);
    if (!item) break;
    tasks.push(item[1].replace(/^(["'])(.*)\1$/, "$2"));
  }
  return tasks;
}

/** A recipe's `tasks` as one line under its title, `Also asked as: current time · how long did it
 *  take · …`. That puts the phrases into the page's first section, so the search's word-and-phrase
 *  scoring finds the recipe by any of them (a single word of one too) and a `titles` search shows
 *  them, with no change to the search for recipes beyond their tier. */
function withTasks(lines, frontmatter) {
  const tasks = tasksOf(frontmatter);
  if (tasks.length === 0) return lines;
  let inFence = false;
  for (let i = 0; i < lines.length; i++) {
    if (/^\s*```/.test(lines[i])) inFence = !inFence;
    else if (!inFence && /^# \S/.test(lines[i])) {
      return [...lines.slice(0, i + 1), "", `Also asked as: ${tasks.join(" · ")}`, ...lines.slice(i + 1)];
    }
  }
  return lines;
}

/** A page's title lives in its frontmatter, which is stripped above, and many
 *  pages have no `# ` heading of their own: without one, a reader of this file
 *  (and `bynk book --search`, which splits it by heading) cannot tell which page
 *  a section belongs to. Lead such a page with its title as a `# ` heading. */
function withTitle(lines, frontmatter) {
  const title = /^title:\s*(.+?)\s*$/m.exec(frontmatter ?? "")?.[1]?.replace(/^(["'])(.*)\1$/, "$2");
  if (!title) return lines;
  let inFence = false;
  for (const line of lines) {
    if (/^\s*```/.test(line)) inFence = !inFence;
    else if (!inFence && /^# \S/.test(line)) return lines;
  }
  return [`# ${title}`, "", ...lines.filter((l, i) => i > 0 || l !== "")];
}

/** The by-example pages in a stable order: the index, then every other page by
 *  path (so `projects/` precedes `recipes/` precedes `snippets/`, each sorted by name). */
function byExamplePages() {
  const found = [];
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const file = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(file);
      else if (/\.mdx?$/.test(entry.name)) found.push(path.relative(BY_EXAMPLE, file).split(path.sep).join("/"));
    }
  };
  if (fs.existsSync(BY_EXAMPLE)) walk(BY_EXAMPLE);
  const isIndex = (rel) => /^index\.mdx?$/.test(rel);
  found.sort((a, b) => Number(isIndex(b)) - Number(isIndex(a)) || (a < b ? -1 : a > b ? 1 : 0));
  return found.map((rel) => ({ file: path.join(BY_EXAMPLE, rel), rel, tree: "by-example" }));
}

function grammarBlock(name, where) {
  const production = GRAMMAR.productions[name];
  if (production == null) throw new Error(`${where}: {{#grammar ${name}}} — unknown rule`);
  return "```\n" + production + "\n```";
}

function semanticsText(name) {
  const diagnostics = Array.isArray(SEMANTICS[name]) ? SEMANTICS[name] : [];
  if (diagnostics.length === 0) {
    return "_No diagnostics constrain this construct directly._";
  }
  const bullets = diagnostics.map((d) => `- \`${d.code}\` — ${d.summary}`).join("\n");
  return `${bullets}\n\nSee the [diagnostic index](/reference/diagnostics/) for all codes.`;
}

function readInclude(rel, where) {
  const anchor = rel.indexOf("diagnostics/");
  if (anchor === -1) throw new Error(`${where}: {{#include ${rel}}} — only diagnostics/* supported`);
  const abs = path.join(INCLUDE_BASE, rel.slice(anchor));
  return fs.readFileSync(abs, "utf8").replace(/\n$/, "");
}

/** The version the Book documents: the workspace's, or, while that is a development version
 *  (`1.1.0-dev`, `1.0.0-rc.27.dev`), the newest on the Releases page. */
function documentedVersion() {
  const workspace = /\nversion\s*=\s*"([^"]+)"/.exec(fs.readFileSync(CARGO_TOML, "utf8"))?.[1];
  if (!workspace?.endsWith("dev")) return workspace;
  const index = path.join(DOCS, "reference/releases/index.md");
  return /^\| \[v([^\]]+)\]/m.exec(fs.readFileSync(index, "utf8"))?.[1];
}

/** The version the Book's banners show: MAJOR.MINOR, plus ", release candidate" while
 *  that is a candidate (`1.0.0-rc.1`, #5346) — what `scripts/bump-version.sh` writes
 *  into the banners (`scripts/ci/release-version.sh banner`). */
function majorMinor() {
  const m = /^(\d+)\.(\d+)\.\d+(-rc\.[1-9]\d*)?$/.exec(documentedVersion() ?? "");
  if (!m) throw new Error("could not read the documented version");
  return m[3] ? `${m[1]}.${m[2]}, release candidate` : `${m[1]}.${m[2]}`;
}

const RULE_LINE = "# " + "─".repeat(60);

function build() {
  const mm = majorMinor();
  const header = `# Bynk — Full Documentation

> Bynk is a statically typed, architecture-first programming language for building
> services. Its contexts, services, agents, and the types that flow between them are
> part of the language, not a convention layered on top. Bynk compiles to typed
> TypeScript and targets Cloudflare Workers. It is stable across 1.x (currently v${mm}).

This file inlines the complete Bynk Book — every tutorial, concept and guide —
then the Reference — the language and tooling reference and the normative
specification — and then Bynk by Example, concatenated in reading order, with the mdBook authoring
directives expanded. It is the expanded companion to \`llms.txt\` (the curated
index). Each page below is preceded by a \`# ──\` marker giving its source, under
\`book/\` (served at \`/book/\`), \`reference/\` (served at \`/reference/\`) or \`by-example/\`
(served at \`/by-example/\`). The
documentation describes what compiles today; features marked "planned" are
deferred.

This file is generated by site/scripts/build-llms-full.mjs — do not edit it by
hand; edit the pages under site/src/content/docs/book/ and
site/src/content/docs/reference/ and regenerate. For the
curated index with a shorter primer, see \`llms.txt\`.
`;

  const sections = [];
  const pages = [];
  for (const route of routesInOrder()) {
    const page = pageForRoute(route);
    if (page) pages.push(page);
  }
  pages.push(...byExamplePages());
  for (const page of pages) {
    const raw = fs.readFileSync(page.file, "utf8");
    const expanded = expand(raw, page.rel).replace(/^\n+/, "").replace(/\n+$/, "");
    sections.push(`${RULE_LINE}\n# Source: ${page.tree}/${page.rel}\n${RULE_LINE}\n\n${expanded}\n`);
  }
  return `${header}\n${sections.join("\n")}`;
}

function main(argv) {
  const rendered = build();
  const to = argv.indexOf("--out");
  if (to !== -1) {
    const file = argv[to + 1];
    if (!file) throw new Error("--out needs a file");
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, rendered);
    return;
  }
  if (argv.includes("--check")) {
    const current = fs.existsSync(OUT) ? fs.readFileSync(OUT, "utf8") : "";
    if (current !== rendered) {
      console.error(
        "site/public/llms-full.txt is out of date.\n" +
          "Regenerate with: node site/scripts/build-llms-full.mjs",
      );
      process.exit(1);
    }
    console.log("llms-full.txt is up to date.");
    return;
  }
  fs.mkdirSync(path.dirname(OUT), { recursive: true });
  fs.writeFileSync(OUT, rendered);
  console.log(`wrote llms-full.txt (${rendered.split("\n").length} lines).`);
}

main(process.argv.slice(2));
