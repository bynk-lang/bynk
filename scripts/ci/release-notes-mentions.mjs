#!/usr/bin/env node
// Make GitHub's generated release notes safe to publish: a PR title that names a
// Bynk attribute or an npm scope (`@rateLimit`, `@unique`, `@bynk-lang/site-theme`,
// `@types/node`) is copied into the notes verbatim, and GitHub then reads it as an
// @mention of whoever owns that username: they are listed as a release
// "contributor" and may be notified.
//
//   release-notes-mentions.mjs < generated.md > safe.md
//
// Reads the markdown the `releases/generate-notes` endpoint returned on stdin and
// writes it back with every `@token` that is not a real author wrapped in backticks,
// so it is text and not a mention. Nothing else changes: removing the backticks it
// adds gives back its input (bar a space where the line has a backtick of its own right
// beside a token, which would otherwise merge with the wrapping).
//
//   - A real author is a PR author named by the notes themselves: the
//     `... by @x in <url>` tail of a pull request line, and `* @x made their first
//     contribution in <url>` (bots included: `dependabot[bot]`). Their mentions are
//     left alone, wherever they appear. Names compare without regard to case, as
//     GitHub's do.
//   - A token is `@` after anything but a letter, digit or `_` (so an email address
//     is not one), then a name, an optional `[bot]`, any `/path` (`@scope/pkg`) and an
//     `@version` (`@scope/pkg@1.2.3`); a backslash right before the `@` goes inside too.
//     A `(...)` straight after it (balanced, on the line, with no backtick in it) goes
//     inside the backticks too: `@rateLimit(Limiter, key: clientIp)`.
//   - Text already in a code span is left alone, as are fenced blocks and URLs. Code
//     spans pair backtick runs of equal length, as CommonMark does. If a line holds a
//     backtick run that pairs with nothing, the wrapping uses a run length it does not
//     have, so it cannot be swallowed into a span the author started.
//   - It FAILS CLOSED: if its own output would still have a stray mention (a second
//     pass finds one), it exits non-zero and writes nothing, so a release is never
//     published with one. Run twice, it changes nothing.
//
// No dependencies, so the job that holds `contents: write` runs it with no build step
// (see the comment on `release-notes` in release.yml). Tested by
// xtask/tests/release_notes_mentions.rs.

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

// A pull request line of the generated list: `* <title> by @<author> in <url>`.
const PR_LINE = /^\* (.*) by @(\S+) in (https?:\/\/\S+)\s*$/;
// `* @<author> made their first contribution in <url>`.
const NEW_CONTRIBUTOR_LINE = /^\* @(\S+) made their first contribution in (https?:\/\/\S+)\s*$/;
const FENCE = /^\s{0,3}(```|~~~)/;
// `@name[bot]/path/more@1.2.3`, with a dot allowed inside a path segment but not ending it,
// and an `@version` (an npm spec) taken as part of the token. Group 3 is that version.
const TOKEN =
  /@([A-Za-z0-9][A-Za-z0-9_-]*(?:\[bot\])?)((?:\/[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*)*)(@[A-Za-z0-9]+(?:[.+-][A-Za-z0-9]+)*)?/y;
const URL_AT = /https?:\/\/[^\s<>`]+/y;

/** The pull request authors the notes name, lower-cased. */
function realAuthors(lines) {
  const authors = new Set();
  for (const line of lines) {
    const pr = PR_LINE.exec(line);
    if (pr) authors.add(pr[2].toLowerCase());
    const first = NEW_CONTRIBUTOR_LINE.exec(line);
    if (first) authors.add(first[1].toLowerCase());
  }
  return authors;
}

/**
 * The code spans of one line, as `[start, end)`, and the lengths of the backtick runs
 * that pair with nothing. A run of n backticks closes at the next run of exactly n; a
 * backslash escapes the character after it (a backtick included).
 */
function codeSpans(line) {
  const spans = [];
  const unmatched = new Set();
  let i = 0;
  while (i < line.length) {
    if (line[i] === "\\") {
      i += 2;
      continue;
    }
    if (line[i] !== "`") {
      i++;
      continue;
    }
    let j = i;
    while (line[j] === "`") j++;
    const n = j - i;
    let k = j;
    let close = -1;
    while (k < line.length) {
      if (line[k] !== "`") {
        k++;
        continue;
      }
      let m = k;
      while (line[m] === "`") m++;
      if (m - k === n) {
        close = m;
        break;
      }
      k = m;
    }
    if (close < 0) {
      unmatched.add(n);
      i = j;
    } else {
      spans.push([i, close]);
      i = close;
    }
  }
  return { spans, unmatched };
}

/** The end of a balanced `(...)` that opens at `at`, with no backtick inside, or -1. */
function parenEnd(line, at) {
  let depth = 0;
  for (let i = at; i < line.length; i++) {
    const c = line[i];
    if (c === "`") return -1;
    if (c === "(") depth++;
    if (c === ")" && --depth === 0) return i + 1;
  }
  return -1;
}

/** One piece of text with its stray mentions wrapped. Returns the text and how many. */
function neutraliseText(line, authors) {
  const { spans, unmatched } = codeSpans(line);
  let fence = 1;
  while (unmatched.has(fence)) fence++;
  const mark = "`".repeat(fence);
  let out = "";
  let wrapped = 0;
  let i = 0;
  let s = 0;
  while (i < line.length) {
    if (s < spans.length && spans[s][0] === i) {
      out += line.slice(i, spans[s][1]);
      i = spans[s][1];
      s++;
      continue;
    }
    URL_AT.lastIndex = i;
    const url = line[i] === "h" ? URL_AT.exec(line) : null;
    if (url) {
      out += url[0];
      i += url[0].length;
      continue;
    }
    if (line[i] === "@" && !/[A-Za-z0-9_]/.test(line[i - 1] ?? "")) {
      TOKEN.lastIndex = i;
      const m = TOKEN.exec(line);
      if (m) {
        const [whole, name, path, version] = m;
        let end = i + whole.length;
        if (path === "" && version === undefined && authors.has(name.toLowerCase())) {
          out += whole;
          i = end;
          continue;
        }
        if (line[end] === "(") {
          const close = parenEnd(line, end);
          if (close > 0) end = close;
        }
        // A backslash straight before the `@` would escape the opening backtick, so the
        // span starts at it. A backtick of the line's own straight before or after the
        // span would merge into the wrapping's run; a space keeps them apart.
        let start = i;
        if (line[i - 1] === "\\") {
          let run = 0;
          while (line[i - 1 - run] === "\\") run++;
          if (run % 2 === 1) {
            start = i - 1;
            out = out.slice(0, -1);
          }
        }
        const before = line[start - 1] === "`" ? " " : "";
        const after = line[end] === "`" ? " " : "";
        out += before + mark + line.slice(start, end) + mark + after;
        wrapped++;
        i = end;
        continue;
      }
    }
    out += line[i];
    i++;
  }
  return { text: out, wrapped };
}

/** One line of the notes. */
function neutraliseLine(line, authors) {
  const pr = PR_LINE.exec(line);
  if (pr) {
    // Only the title is the PR's own words; the author tail is a real mention.
    const titleEnd = 2 + pr[1].length;
    return "* " + neutraliseText(pr[1], authors).text + line.slice(titleEnd);
  }
  if (NEW_CONTRIBUTOR_LINE.test(line)) return line;
  return neutraliseText(line, authors).text;
}

function neutraliseOnce(text) {
  const lines = text.split("\n");
  const authors = realAuthors(lines);
  let fenced = false;
  return lines
    .map((line) => {
      if (FENCE.test(line)) {
        fenced = !fenced;
        return line;
      }
      return fenced ? line : neutraliseLine(line, authors);
    })
    .join("\n");
}

/**
 * `text` with every stray mention wrapped in backticks. Throws if the result would
 * still have one: a second pass over it must change nothing.
 */
export function neutralise(text) {
  const out = neutraliseOnce(text);
  const again = neutraliseOnce(out);
  if (again !== out) {
    const at = out.split("\n").findIndex((line, n) => line !== again.split("\n")[n]);
    throw new Error(
      `a mention would remain after neutralising the release notes, at line ${at + 1}: ` +
        out.split("\n")[at],
    );
  }
  return out;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    process.stdout.write(neutralise(readFileSync(0, "utf8")));
  } catch (e) {
    process.stderr.write(`release-notes-mentions: ${e.message}\n`);
    process.exit(2);
  }
}
