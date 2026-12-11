//! `bynk book` — the Bynk Book as this toolchain documents it (#2463).
//!
//! The editor's `bynk_search_book` language-model tool (and `bynk mcp`) need Book
//! text that matches the `bynk` the user runs, not the live site (which may
//! describe features this build lacks) and not the extension's own version. The
//! driver embeds the whole Book at build time (`build.rs`: the `llms-full.txt`
//! bundle, every page in sidebar order) and serves it two ways:
//!
//! - `bynk book` prints the whole Book under a first line naming the toolchain
//!   version;
//! - `bynk book --search <query>` returns the best-matching sections, as
//!   Markdown or (`--format json`) as data. [`search`] is the ranking, shared
//!   by every caller inside the driver. `--detail titles` lists them one line
//!   each, and `--section <id>` fetches one by the id such a line carries.
//!
//! A build made without the bundle (a plain `cargo build`) carries none: both
//! forms then say "no Book bundled in this build" and exit non-zero, so a source
//! build never silently returns nothing. The editor falls back to the hosted
//! Book, ranked by a small TypeScript copy of [`search`].

use bynk_driver::emsg;
use std::io::Write;
use std::process::ExitCode;

use bynk_syntax::diagnostics::BOOK_BASE_URL;

/// The Book bundle embedded at build time; empty when the build had none.
const BUNDLE: &str = include_str!(concat!(env!("OUT_DIR"), "/book.txt"));

/// How many sections a search returns.
pub const RESULTS: usize = 5;

/// How many lines a `titles` search returns.
pub const TITLE_RESULTS: usize = 10;

/// The longest first sentence a `titles` line carries, in characters.
const SUMMARY_CHARS: usize = 140;

/// The most characters `section` returns (the MCP tools' own cap, so a fetch
/// reads the same on every surface).
pub const SECTION_CHARS: usize = 12_000;

/// The longest excerpt of one section, in characters.
const EXCERPT_CHARS: usize = 1_800;

/// One heading's worth of a Book page.
#[derive(Debug, PartialEq)]
pub struct Section {
    /// The page's hosted URL.
    pub url: String,
    /// The page title, then the headings down to this section.
    pub trail: Vec<String>,
    /// The section's text, headings excluded.
    pub text: String,
    /// The depth of the section's own heading (`#` is 1); 0 before any heading.
    pub depth: usize,
    /// The section's stable id, `<page path>#<slug>` (see `Slugs`): what a
    /// `titles` search prints and `section` takes.
    pub id: String,
}

/// A Book text, split for searching.
#[derive(Debug, PartialEq)]
pub struct Book {
    pub sections: Vec<Section>,
    /// Headings with no text of their own before their first sub-heading, each
    /// with the index in `sections` of the section that follows it. They are not
    /// searched (they say nothing), but their ids are real anchors, so [`section`]
    /// resolves them.
    pub bare: Vec<(usize, Section)>,
}

/// The trees `llms-full.txt` bundles, each served under a path of the same
/// name: the Book, the Reference (web presence slice 5), then Bynk by Example.
const TREES: [&str; 3] = ["book", "reference", "by-example"];

/// The tree and page of a bundle marker's source, `reference/types.md` →
/// `("reference", "types.md")`, or `None` for a source in no known tree.
fn split_source(source: &str) -> Option<(&str, &str)> {
    let (tree, page) = source.split_once('/')?;
    TREES.contains(&tree).then_some((tree, page))
}

/// The hosted URL of a bundled source page: `book/guides/agents/index.md` →
/// `/book/guides/agents/`, `reference/types.md` → `/reference/types/`.
fn page_url(source: &str) -> String {
    let (tree, source) = split_source(source).unwrap_or(("book", source));
    let slug = source
        .strip_suffix(".mdx")
        .or_else(|| source.strip_suffix(".md"))
        .unwrap_or(source);
    let slug = if slug == "index" {
        ""
    } else {
        slug.strip_suffix("/index").unwrap_or(slug)
    };
    if slug.is_empty() {
        format!("{BOOK_BASE_URL}/{tree}/")
    } else {
        format!("{BOOK_BASE_URL}/{tree}/{slug}/")
    }
}

/// A page's path as ids and the CLI write it: its hosted URL without the host,
/// `https://…/reference/agents/` → `reference/agents`.
fn page_path(url: &str) -> &str {
    url.strip_prefix(BOOK_BASE_URL)
        .unwrap_or(url)
        .trim_matches('/')
}

/// An ATX heading (`#` to `####`) line: its depth, its text with a trailing
/// `{#anchor}` dropped, and that explicit anchor if it had one.
struct Heading {
    depth: usize,
    text: String,
    anchor: Option<String>,
}

fn heading(line: &str) -> Option<Heading> {
    let depth = line.bytes().take_while(|b| *b == b'#').count();
    if !(1..=4).contains(&depth) || !line[depth..].starts_with(' ') {
        return None;
    }
    let mut text = line[depth..].trim();
    let mut anchor = None;
    if let Some(at) = text.rfind(" {#").filter(|_| text.ends_with('}')) {
        let name = &text[at + 3..text.len() - 1];
        if !name.is_empty() && !name.contains(char::is_whitespace) {
            anchor = Some(name.to_string());
        }
        text = text[..at].trim_end();
    }
    (!text.is_empty()).then(|| Heading {
        depth,
        text: text.to_string(),
        anchor,
    })
}

/// The anchor Starlight gives a heading without an explicit one: the rendered
/// text (inline code and link markup dropped), lower-cased, every character that
/// is not a letter, digit, `_` or `-` removed, and each space a `-`.
fn slugify(text: &str) -> String {
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '`' | '*' => {}
            // `[label](target)` reads as its label.
            '[' => {}
            ']' if chars.peek() == Some(&'(') => {
                for d in chars.by_ref() {
                    if d == ')' {
                        break;
                    }
                }
            }
            _ => plain.push(c),
        }
    }
    plain
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '_' || c == '-' => Some(c),
            _ => None,
        })
        .collect()
}

/// The slugs a page has handed out, as `github-slugger` (which Starlight uses)
/// does: a slug already taken gets `-1`, `-2`, … until it is not, so `Notes`,
/// `Notes` and `Notes 1` are `notes`, `notes-1` and `notes-1-1`.
#[derive(Default)]
struct Slugs(std::collections::HashMap<String, usize>);

impl Slugs {
    /// The anchor for a heading: its explicit `{#anchor}`, else its slug, made
    /// unique on the page.
    fn anchor(&mut self, h: &Heading) -> String {
        let base = h.anchor.clone().unwrap_or_else(|| slugify(&h.text));
        let mut out = base.clone();
        while self.0.contains_key(&out) {
            let n = self.0.entry(base.clone()).or_insert(0);
            *n += 1;
            out = format!("{base}-{n}");
        }
        self.0.insert(out.clone(), 0);
        out
    }
}

/// Split a Book text (the layout `site/scripts/build-llms-full.mjs` writes: each
/// page between `# ──` rules, headed `# Source: book/<page>`) into sections.
pub fn parse(text: &str) -> Book {
    let lines: Vec<&str> = text.lines().collect();
    let mut sections = Vec::new();
    let mut bare: Vec<(usize, Section)> = Vec::new();
    let mut url: Option<String> = None;
    // The open headings, shallowest first, each with its depth.
    let mut trail: Vec<(usize, String)> = Vec::new();
    // The anchor of the heading the open section sits under, and the page's slugs.
    let mut anchor = String::new();
    let mut slugs = Slugs::default();
    let mut body: Vec<&str> = Vec::new();
    let mut in_fence = false;
    let flush = |url: &Option<String>,
                 trail: &[(usize, String)],
                 anchor: &str,
                 body: &mut Vec<&str>,
                 out: &mut Vec<Section>,
                 bare: &mut Vec<(usize, Section)>| {
        let joined = body.join("\n");
        let joined = joined.trim();
        if let (Some(url), false) = (url, trail.is_empty()) {
            let section = Section {
                id: format!("{}#{anchor}", page_path(url)),
                url: url.clone(),
                trail: trail.iter().map(|(_, t)| t.clone()).collect(),
                depth: trail.last().map_or(0, |(d, _)| *d),
                text: joined.to_string(),
            };
            if joined.is_empty() {
                bare.push((out.len(), section));
            } else {
                out.push(section);
            }
        }
        body.clear();
    };
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let is_marker = line.starts_with("# ─")
            && lines
                .get(i + 1)
                .and_then(|l| l.strip_prefix("# Source: "))
                .is_some_and(|source| split_source(source).is_some())
            && lines.get(i + 2).is_some_and(|l| l.starts_with("# ─"));
        if is_marker {
            flush(&url, &trail, &anchor, &mut body, &mut sections, &mut bare);
            url = Some(page_url(&lines[i + 1]["# Source: ".len()..]));
            trail.clear();
            anchor.clear();
            slugs = Slugs::default();
            in_fence = false;
            i += 3;
            continue;
        }
        i += 1;
        if url.is_none() {
            continue;
        }
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        match if in_fence { None } else { heading(line) } {
            None => body.push(line),
            Some(h) => {
                flush(&url, &trail, &anchor, &mut body, &mut sections, &mut bare);
                anchor = slugs.anchor(&h);
                let (depth, title) = (h.depth, h.text);
                // A heading closes every open one at its depth or deeper, so a
                // skipped level (`##` then `####`) nests under what is open.
                while trail.last().is_some_and(|(d, _)| *d >= depth) {
                    trail.pop();
                }
                trail.push((depth, title));
            }
        }
    }
    flush(&url, &trail, &anchor, &mut body, &mut sections, &mut bare);
    Book { sections, bare }
}

/// The query's words, lower-cased and de-duplicated.
fn terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let lower = query.to_lowercase();
    for word in lower.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if word.chars().count() > 1 && !out.iter().any(|t| t == word) {
            out.push(word.to_string());
        }
    }
    out
}

/// What a section's origin does to its score (design/tracks/agent-onboarding.md, D1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tier {
    /// The score is multiplied by this.
    Weight(f64),
    /// Never returned by a search, unless the caller asks for it.
    Excluded,
}

/// The tiers, by the hosted path they cover. The longest prefix that matches a
/// page wins, so the rows inside `/reference/` and `/by-example/` override them;
/// a page no row covers has weight 1. The weights are starting values, held in
/// place by `golden_queries_keep_their_answers`.
const TIERS: [(&str, Tier); 8] = [
    ("/book/", Tier::Weight(1.0)),
    ("/reference/", Tier::Weight(1.0)),
    ("/by-example/", Tier::Weight(1.0)),
    // The compiled, task-shaped answer: it should win a near-tie.
    ("/by-example/recipes/", Tier::Weight(1.2)),
    // They restate the Reference in normative prose, and should lose a near-tie.
    ("/reference/spec/", Tier::Weight(0.7)),
    ("/reference/diagnostics/", Tier::Weight(0.7)),
    // #5349: the generated standard-library pages (each declaration and its doc comment, then the
    // unit's whole source). They answer a lookup of a name (`escapeText`, `Ordering.then`), and
    // must not outrank the pages that teach.
    ("/reference/stdlib/", Tier::Weight(0.5)),
    // One long section per release: asked for, never stumbled on.
    ("/reference/releases/", Tier::Excluded),
];

/// The tier of the page at `url`.
pub fn tier(url: &str) -> Tier {
    let path = url.strip_prefix(BOOK_BASE_URL).unwrap_or(url);
    TIERS
        .iter()
        .filter(|(prefix, _)| path.starts_with(prefix))
        .max_by_key(|(prefix, _)| prefix.len())
        .map_or(Tier::Weight(1.0), |(_, t)| *t)
}

/// How many pinned sections may lead a result (D2).
const PIN_LIMIT: usize = 2;

/// The alias table (`site/src/data/book-aliases.json`, D2), embedded at build time; `[]` when the
/// build had none.
const ALIASES: &str = include_str!(concat!(env!("OUT_DIR"), "/book-aliases.json"));

/// One entry of the alias table: query phrases, and the section they pin to the top of the results.
#[derive(Debug, PartialEq, serde::Deserialize)]
pub struct Alias {
    /// Lower-case plain words, matched against a query as whole consecutive words.
    pub phrases: Vec<String>,
    /// The id of the section to pin (`<page path>#<slug>`).
    pub section: String,
}

/// The embedded alias table. A table that does not parse reads as empty (a search never fails on
/// it); `book_golden` holds the committed file to being valid.
pub fn aliases() -> &'static [Alias] {
    static TABLE: std::sync::OnceLock<Vec<Alias>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| parse_aliases(ALIASES).unwrap_or_default())
}

/// Read an alias table from its JSON text.
pub fn parse_aliases(text: &str) -> Result<Vec<Alias>, serde_json::Error> {
    serde_json::from_str(text)
}

/// A phrase or query as the lower-case words it is matched by.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The sections `table` pins to `query`, best first: an entry matches when one of its phrases' words
/// appear in the query, consecutively and whole; the longest phrase leads, ties in the table's order.
/// A section is pinned once.
pub fn pins<'a>(table: &'a [Alias], query: &str) -> Vec<&'a str> {
    let query = words(query);
    let mut hits: Vec<(usize, usize, &str)> = Vec::new();
    for (order, alias) in table.iter().enumerate() {
        let longest = alias
            .phrases
            .iter()
            .map(|p| words(p))
            .filter(|p| !p.is_empty() && query.windows(p.len()).any(|w| w == p.as_slice()))
            .map(|p| p.len())
            .max();
        if let Some(len) = longest {
            hits.push((len, order, alias.section.as_str()));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<&str> = Vec::new();
    for (_, _, section) in hits {
        if !out.contains(&section) {
            out.push(section);
        }
    }
    out
}

/// The ids of the sections the alias table pins to `query`; [`search`] puts them first, at most
/// [`PIN_LIMIT`] of them.
fn pinned(query: &str) -> Vec<&'static str> {
    pins(aliases(), query)
}

/// The best `limit` sections for `query`: a word in a heading counts more than
/// one in the body, a section holding every word beats one holding some, and a
/// verbatim phrase beats both; the score is then scaled by the page's [`Tier`].
/// Release notes are left out unless `releases`. Ties keep the Book's reading
/// order.
pub fn search<'a>(book: &'a Book, query: &str, limit: usize, releases: bool) -> Vec<&'a Section> {
    search_pinning(book, query, limit, releases, &pinned(query))
}

/// [`search`] with the sections to pin given, rather than read from the embedded alias table.
fn search_pinning<'a>(
    book: &'a Book,
    query: &str,
    limit: usize,
    releases: bool,
    pinned: &[&str],
) -> Vec<&'a Section> {
    let terms = terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let phrase = query.trim().to_lowercase();
    let mut scored: Vec<(f64, usize, &Section)> = Vec::new();
    for (order, section) in book.sections.iter().enumerate() {
        let weight = match tier(&section.url) {
            Tier::Excluded if !releases => continue,
            Tier::Excluded => 1.0,
            Tier::Weight(w) => w,
        };
        let head = section.trail.join(" ").to_lowercase();
        let body = section.text.to_lowercase();
        let mut matched = 0usize;
        let mut score = 0f64;
        for t in &terms {
            let in_head = head.matches(t.as_str()).count();
            let in_body = body.matches(t.as_str()).count();
            if in_head + in_body == 0 {
                continue;
            }
            matched += 1;
            score += (in_head.min(2) * 6 + in_body.min(5)) as f64;
        }
        if matched == 0 {
            continue;
        }
        let coverage = matched as f64 / terms.len() as f64;
        score *= coverage * coverage;
        if terms.len() > 1 && (head.contains(&phrase) || body.contains(&phrase)) {
            score += 10.0;
        }
        scored.push((score * weight, order, section));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<&Section> = pinned
        .iter()
        .take(PIN_LIMIT)
        .filter_map(|id| book.sections.iter().find(|s| s.id == *id))
        .collect();
    for (_, _, section) in scored {
        if out.len() >= limit {
            break;
        }
        if !out.iter().any(|s| s.id == section.id) {
            out.push(section);
        }
    }
    out.truncate(limit);
    out
}

/// The section with this id, and the sections nested under it on the same page
/// (those that follow it with a longer trail, up to the next heading at its depth
/// or shallower). A heading with no text of its own leads with an empty section.
/// `None` for an unknown id.
pub fn section<'a>(book: &'a Book, id: &str) -> Option<Vec<&'a Section>> {
    let (head, from) = match book.sections.iter().position(|s| s.id == id) {
        Some(at) => (&book.sections[at], at + 1),
        None => {
            let (next, head) = book.bare.iter().find(|(_, s)| s.id == id)?;
            (head, *next)
        }
    };
    let mut out = vec![head];
    for s in &book.sections[from..] {
        if s.url != head.url || s.depth <= head.depth || !s.trail.starts_with(&head.trail) {
            break;
        }
        out.push(s);
    }
    Some(out)
}

/// At most `max` characters of `text`, from the first line holding one of
/// `terms` when the section is longer, with any code fence it cut left closed.
fn excerpt(text: &str, terms: &[String], max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let lines: Vec<&str> = text.lines().collect();
    let from = lines
        .iter()
        .position(|l| {
            let l = l.to_lowercase();
            terms.iter().any(|t| l.contains(t.as_str()))
        })
        .unwrap_or(0);
    let mut taken: Vec<String> = Vec::new();
    let mut used = 0;
    for line in &lines[from..] {
        let len = line.chars().count() + 1;
        if used + len > max && !taken.is_empty() {
            break;
        }
        // One enormous line still gets shown, cut.
        taken.push(line.chars().take(max).collect());
        used += len;
    }
    let cut_after = from + taken.len() < lines.len();
    if taken
        .iter()
        .filter(|l| l.trim_start().starts_with("```"))
        .count()
        % 2
        == 1
    {
        taken.push("```".to_string());
    }
    let lead = if from > 0 { "…\n" } else { "" };
    let tail = if cut_after { "\n…" } else { "" };
    format!("{lead}{}{tail}", taken.join("\n"))
}

/// A section's page title and own heading; the headings between are noise.
fn short_trail(trail: &[String]) -> String {
    match trail {
        [] => "(untitled)".to_string(),
        [only] => only.clone(),
        [first, .., last] => format!("{first} › {last}"),
    }
}

/// The line that labels a result with the Book's version.
fn source_note() -> String {
    format!(
        "Source: the Bynk Book v{}, from the installed toolchain.",
        env!("CARGO_PKG_VERSION")
    )
}

/// How much of each hit a search prints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Detail {
    /// An excerpt of each of the best [`RESULTS`] sections.
    #[default]
    Full,
    /// One line for each of the best [`TITLE_RESULTS`]: heading, id, first sentence.
    Titles,
}

impl Detail {
    /// The word the `detail` argument and `--detail` take.
    pub fn parse(word: &str) -> Option<Detail> {
        match word {
            "full" => Some(Detail::Full),
            "titles" => Some(Detail::Titles),
            _ => None,
        }
    }

    fn limit(self) -> usize {
        match self {
            Detail::Full => RESULTS,
            Detail::Titles => TITLE_RESULTS,
        }
    }
}

/// The first sentence of a section's prose (code fences and tables skipped), cut
/// to [`SUMMARY_CHARS`]; what a `titles` line says about its section.
fn first_sentence(text: &str) -> String {
    let mut in_fence = false;
    let mut words: Vec<&str> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.starts_with('|') {
            continue;
        }
        if t.is_empty() {
            if words.is_empty() {
                continue;
            }
            break;
        }
        words.extend(t.split_whitespace());
    }
    if words.is_empty() {
        return "(code example)".to_string();
    }
    let joined = words.join(" ");
    let end = [". ", "? ", "! "]
        .iter()
        .filter_map(|p| joined.find(p).map(|i| i + 1))
        .min()
        .unwrap_or(joined.len());
    let sentence = &joined[..end];
    if sentence.chars().count() > SUMMARY_CHARS {
        let cut: String = sentence.chars().take(SUMMARY_CHARS).collect();
        format!("{}…", cut.trim_end())
    } else {
        sentence.to_string()
    }
}

/// The text a `titles` search prints for each hit: ``n. Page › Heading — `<id>` — first
/// sentence``. The id is in backticks because headings contain ` — ` themselves.
fn title_line(n: usize, h: &Section) -> String {
    format!(
        "{n}. {} — `{}` — {}",
        short_trail(&h.trail),
        h.id,
        first_sentence(&h.text)
    )
}

/// `bynk book --search` as Markdown. Also what the MCP server's
/// `bynk_search_book` returns, so both surfaces print one text.
pub fn render_markdown(book: &Book, query: &str, detail: Detail, releases: bool) -> String {
    let note = source_note();
    let hits = search(book, query, detail.limit(), releases);
    if hits.is_empty() {
        let also = if releases {
            ""
        } else {
            " Release notes are left out unless you ask for them (`releases`)."
        };
        return format!(
            "# Bynk Book: no match for \"{query}\"\n\n{note}\n\n\
             Try other words, or browse {BOOK_BASE_URL}/book/.{also}\n"
        );
    }
    if detail == Detail::Titles {
        let lines: Vec<String> = hits
            .iter()
            .enumerate()
            .map(|(i, h)| title_line(i + 1, h))
            .collect();
        return format!(
            "# Bynk Book: {} title(s) for \"{query}\"\n\n{note}\n\n{}\n\n\
             Fetch one with `section` (`--section <ID>`), using the id in backticks.\n",
            hits.len(),
            lines.join("\n")
        );
    }
    let terms = terms(query);
    let parts: Vec<String> = hits
        .iter()
        .enumerate()
        .map(|(i, h)| {
            format!(
                "**{}. {}** — {}\n\n{}\n",
                i + 1,
                short_trail(&h.trail),
                h.url,
                excerpt(&h.text, &terms, EXCERPT_CHARS)
            )
        })
        .collect();
    format!(
        "# Bynk Book: {} result(s) for \"{query}\"\n\n{note}\n\n{}",
        hits.len(),
        parts.join("\n---\n\n")
    )
}

/// A section and the sections under it as one Markdown text, with each
/// sub-heading restored, cut to [`SECTION_CHARS`].
fn section_text(parts: &[&Section]) -> String {
    let mut out = String::new();
    for (i, s) in parts.iter().enumerate() {
        if i > 0 {
            let title = s.trail.last().map_or("", String::as_str);
            out.push_str(&format!("\n\n{} {title}\n\n", "#".repeat(s.depth.max(1))));
        }
        out.push_str(&s.text);
    }
    cap(&out, SECTION_CHARS)
}

/// At most `max` characters of `text`, cut at a line, with any code fence the
/// cut left open closed and a note saying so.
fn cap(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let limit = text.char_indices().nth(max).map_or(text.len(), |(i, _)| i);
    let cut = text[..limit]
        .rfind('\n')
        .filter(|i| *i > 0)
        .unwrap_or(limit);
    let kept = &text[..cut];
    let open = kept
        .lines()
        .filter(|l| l.trim_start().starts_with("```"))
        .count()
        % 2
        == 1;
    format!(
        "{kept}{}\n\n…(truncated: {} more characters.)",
        if open { "\n```" } else { "" },
        text.chars().count() - kept.chars().count()
    )
}

/// The error for an id the Book has no section for.
fn unknown_section(id: &str) -> String {
    format!(
        "No section `{id}` in the Bynk Book. Find ids with a search at `detail: \"titles\"` \
         (`bynk book --search <QUERY> --detail titles`): each line names its id."
    )
}

/// `bynk book --section <id>` as Markdown, and what `bynk_search_book` returns
/// for `section`. An unknown id is an error that points at a titles search.
pub fn render_section(book: &Book, id: &str) -> Result<String, String> {
    let parts = section(book, id).ok_or_else(|| unknown_section(id))?;
    let head = parts[0];
    Ok(format!(
        "# Bynk Book: {}\n\n{}\n\nSource: the Bynk Book v{}, from the installed toolchain; {}\n\n{}\n",
        short_trail(&head.trail),
        head.id,
        env!("CARGO_PKG_VERSION"),
        head.url,
        section_text(&parts)
    ))
}

/// `bynk book --search --format json`.
fn render_json(book: &Book, query: &str, detail: Detail, releases: bool) -> String {
    let terms = terms(query);
    let results: Vec<serde_json::Value> = search(book, query, detail.limit(), releases)
        .into_iter()
        .map(|h| match detail {
            Detail::Full => serde_json::json!({
                "trail": h.trail,
                "id": h.id,
                "url": h.url,
                "text": excerpt(&h.text, &terms, EXCERPT_CHARS),
            }),
            Detail::Titles => serde_json::json!({
                "trail": h.trail,
                "id": h.id,
                "url": h.url,
                "summary": first_sentence(&h.text),
            }),
        })
        .collect();
    let doc = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "query": query,
        "detail": match detail { Detail::Full => "full", Detail::Titles => "titles" },
        "results": results,
    });
    format!("{doc}\n")
}

/// `bynk book --section --format json`.
fn render_section_json(book: &Book, id: &str) -> Result<String, String> {
    let parts = section(book, id).ok_or_else(|| unknown_section(id))?;
    let doc = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "section": id,
        "results": [{
            "trail": parts[0].trail,
            "id": parts[0].id,
            "url": parts[0].url,
            "text": section_text(&parts),
        }],
    });
    Ok(format!("{doc}\n"))
}

/// How `bynk book --search` prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
}

/// The embedded Book, or `None` for a build made without the bundle.
pub fn embedded() -> Option<Book> {
    (!BUNDLE.trim().is_empty()).then(|| parse(BUNDLE))
}

/// What `bynk book` was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask<'a> {
    /// The whole Book.
    Everything,
    /// The best sections for these words.
    Search {
        query: &'a str,
        detail: Detail,
        releases: bool,
    },
    /// One section, by id.
    Section(&'a str),
}

/// Run `bynk book`: print the whole Book, the sections matching a query, or one
/// section by id. Exits `0` on success (including a search with no match) and `1`
/// when this build carries no Book or the id names no section.
pub fn run(ask: Ask, format: Format) -> ExitCode {
    if BUNDLE.trim().is_empty() {
        emsg!(
            "error: no Book bundled in this build of `bynk`. Read it at \
             {BOOK_BASE_URL}/book/ (or {BOOK_BASE_URL}/llms-full.txt)."
        );
        return ExitCode::FAILURE;
    }
    let text = match ask {
        Ask::Everything => format!("Bynk Book v{}\n\n{BUNDLE}", env!("CARGO_PKG_VERSION")),
        Ask::Search {
            query,
            detail,
            releases,
        } => {
            let book = parse(BUNDLE);
            match format {
                Format::Text => render_markdown(&book, query, detail, releases),
                Format::Json => render_json(&book, query, detail, releases),
            }
        }
        Ask::Section(id) => {
            let book = parse(BUNDLE);
            let out = match format {
                Format::Text => render_section(&book, id),
                Format::Json => render_section_json(&book, id),
            };
            match out {
                Ok(text) => text,
                Err(e) => {
                    emsg!("error: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
    };
    // A closed pipe (`bynk book | head`) is the reader's choice.
    let _ = std::io::stdout().write_all(text.as_bytes());
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "# ────────────────────────────────────────────────────────────";

    fn page(source: &str, body: &str) -> String {
        format!("{RULE}\n# Source: {source}\n{RULE}\n\n{body}\n")
    }

    fn bundle() -> String {
        let types = "# Types\n\nEvery value has a type.\n\n## Refined types\n\nA refined type adds a `where` predicate.\n\n\
                     ```bynk\n# not a heading\ntype Qty = Int where Positive\n```\n\n## Aliases\n\nA name for a type.";
        let agents = "# Agents\n\nAn agent holds state per key.\n\n## Handlers {#handlers}\n\nHandlers mutate state.";
        format!(
            "# Bynk — Full Documentation\n\nintro\n\n{}\n{}\n{}",
            page("reference/types.md", types),
            page("book/guides/agents/index.md", agents),
            page("book/index.md", "# The Bynk Book\n\nWelcome."),
        )
    }

    fn trails(sections: &[&Section]) -> Vec<String> {
        sections.iter().map(|s| s.trail.join(" > ")).collect()
    }

    fn table(entries: &[(&[&str], &str)]) -> Vec<Alias> {
        entries
            .iter()
            .map(|(phrases, section)| Alias {
                phrases: phrases.iter().map(|p| p.to_string()).collect(),
                section: section.to_string(),
            })
            .collect()
    }

    #[test]
    fn an_alias_pins_when_its_phrase_is_in_the_query_as_whole_consecutive_words() {
        let t = table(&[(&["for each", "iterate"], "reference/types#list-methods")]);
        assert_eq!(
            pins(&t, "how do I iterate a list"),
            ["reference/types#list-methods"]
        );
        assert_eq!(pins(&t, "FOR EACH item"), ["reference/types#list-methods"]);
        // Words, not substrings, and in order.
        assert!(pins(&t, "iterates").is_empty());
        assert!(pins(&t, "each for").is_empty());
        assert!(pins(&t, "for the each").is_empty());
        assert!(pins(&t, "").is_empty());
    }

    #[test]
    fn the_longest_phrase_leads_ties_keep_the_tables_order_and_a_section_is_pinned_once() {
        let t = table(&[
            (&["time"], "a#one"),
            (&["current time of day"], "a#two"),
            (&["time of day"], "a#three"),
            (&["day"], "a#one"),
        ]);
        assert_eq!(
            pins(&t, "current time of day"),
            ["a#two", "a#three", "a#one"]
        );
        let t = table(&[(&["x y"], "a#first"), (&["y z"], "a#second")]);
        assert_eq!(pins(&t, "x y z"), ["a#first", "a#second"]);
    }

    #[test]
    fn a_search_leads_with_its_pins_at_most_two_and_skips_an_unknown_id() {
        let book = parse(&bundle());
        let plain: Vec<String> = search_pinning(&book, "refined types", 5, false, &[])
            .iter()
            .map(|s| s.id.clone())
            .collect();
        // Pinned sections come first, in the order given, though the plain ranking puts them elsewhere.
        let pinned_ids = ["reference/types#aliases", "book/guides/agents#handlers"];
        let got: Vec<String> = search_pinning(&book, "refined types", 5, false, &pinned_ids)
            .iter()
            .map(|s| s.id.clone())
            .collect();
        assert_eq!(&got[..2], pinned_ids, "{got:?} from {plain:?}");
        assert!(!got[2..].iter().any(|id| pinned_ids.contains(&id.as_str())));
        // A third pin is dropped, an id the Book does not have is skipped.
        let got = search_pinning(
            &book,
            "refined types",
            5,
            false,
            &["no/such#id", "reference/types#aliases", "x#y", "z#w"],
        );
        assert_eq!(got[0].id, "reference/types#aliases");
    }

    #[test]
    fn the_embedded_alias_table_parses() {
        assert!(
            parse_aliases(ALIASES).is_ok(),
            "book-aliases.json is not a valid table"
        );
    }

    #[test]
    fn maps_a_source_page_to_its_hosted_url() {
        // Slice 5: a Reference page is served under /reference/, a Book page
        // under /book/.
        assert_eq!(
            page_url("reference/types.md"),
            "https://bynk-lang.org/reference/types/"
        );
        assert_eq!(
            page_url("reference/index.md"),
            "https://bynk-lang.org/reference/"
        );
        assert_eq!(
            page_url("book/guides/agents/index.mdx"),
            "https://bynk-lang.org/book/guides/agents/"
        );
        assert_eq!(page_url("book/index.md"), "https://bynk-lang.org/book/");
    }

    #[test]
    fn a_marker_outside_both_trees_does_not_start_a_page() {
        assert_eq!(split_source("blog/post.md"), None);
        let book = parse(&format!(
            "{}{RULE}\n# Source: blog/post.md\n{RULE}\n\n# Not a page\n",
            page("book/a.md", "# A\n\ntext\n")
        ));
        assert_eq!(book.sections.len(), 1);
    }

    #[test]
    fn splits_pages_by_heading_leaving_code_fences_whole() {
        let book = parse(&bundle());
        let all: Vec<&Section> = book.sections.iter().collect();
        assert_eq!(
            trails(&all),
            [
                "Types",
                "Types > Refined types",
                "Types > Aliases",
                "Agents",
                "Agents > Handlers",
                "The Bynk Book"
            ]
        );
        assert!(book.sections[1].text.contains("# not a heading"));
        assert_eq!(
            book.sections[1].url,
            "https://bynk-lang.org/reference/types/"
        );
    }

    #[test]
    fn a_skipped_heading_level_nests_under_what_is_open() {
        let book = parse(&page(
            "book/a.md",
            "# A\n\ntop\n\n### C\n\nc\n\n#### E\n\ne\n\n### F\n\nf",
        ));
        let all: Vec<&Section> = book.sections.iter().collect();
        assert_eq!(trails(&all), ["A", "A > C", "A > C > E", "A > F"]);
    }

    #[test]
    fn ranks_a_heading_match_above_a_body_mention() {
        let book = parse(&bundle());
        assert_eq!(
            trails(&search(&book, "refined types", 5, false))[0],
            "Types > Refined types"
        );
    }

    #[test]
    fn prefers_a_section_holding_every_word() {
        let book = parse(&bundle());
        assert_eq!(
            trails(&search(&book, "agent handlers", 5, false))[0],
            "Agents > Handlers"
        );
    }

    #[test]
    fn finds_nothing_for_words_the_book_lacks_or_an_empty_query() {
        let book = parse(&bundle());
        assert!(search(&book, "zebra", 5, false).is_empty());
        assert!(search(&book, "  ", 5, false).is_empty());
    }

    #[test]
    fn labels_results_with_the_toolchain_version() {
        let book = parse(&bundle());
        let out = render_markdown(&book, "refined types", Detail::Full, false);
        assert!(out.starts_with("# Bynk Book: "), "{out}");
        assert!(out.contains(&format!(
            "Source: the Bynk Book v{}, from the installed toolchain.",
            env!("CARGO_PKG_VERSION")
        )));
        assert!(
            out.contains("**1. Types › Refined types** — https://bynk-lang.org/reference/types/")
        );
        let none = render_markdown(&book, "zebra", Detail::Full, false);
        assert!(none.starts_with("# Bynk Book: no match for \"zebra\""));
        assert!(none.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn json_carries_the_version_and_results() {
        let book = parse(&bundle());
        let doc: serde_json::Value =
            serde_json::from_str(&render_json(&book, "refined types", Detail::Full, false))
                .unwrap();
        assert_eq!(doc["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(doc["results"][0]["trail"][1], "Refined types");
    }

    #[test]
    fn cuts_a_long_section_near_the_match_and_closes_a_cut_fence() {
        let body = format!(
            "# A\n\n## Big\n\n{}needle here\n\n```bynk\n{}```\n",
            "filler line\n".repeat(400),
            "x\n".repeat(900)
        );
        let book = parse(&page("book/a.md", &body));
        let out = render_markdown_with(&book, "needle", 300);
        assert!(out.contains("needle here"), "{out}");
        assert!(out.chars().count() < 1_200, "{}", out.chars().count());
        assert_eq!(
            out.lines().filter(|l| l.starts_with("```")).count() % 2,
            0,
            "{out}"
        );
    }

    fn render_markdown_with(book: &Book, query: &str, max: usize) -> String {
        let terms = terms(query);
        search(book, query, 1, false)
            .iter()
            .map(|h| excerpt(&h.text, &terms, max))
            .collect()
    }

    // -- S1 (#4995): tiers, ids, and the two new ways to ask.

    fn tiered() -> Book {
        let recipe = "# Get the current time\n\nCall `Clock.now()` for the time.\n\n## Time again\n\nclock time";
        let spec = "# Time\n\nThe time of day.";
        let release = "# v1.0\n\nCurrent time time time time time time.";
        let guide = "# Time guide\n\nA guide to the time.";
        parse(&format!(
            "{}{}{}{}",
            page("by-example/recipes/current-time.md", recipe),
            page("reference/spec/time.md", spec),
            page("reference/releases/v1-0.md", release),
            page("book/guides/time.md", guide),
        ))
    }

    #[test]
    fn a_page_s_tier_is_its_longest_matching_prefix() {
        let at = |path: &str| tier(&format!("{BOOK_BASE_URL}{path}"));
        assert_eq!(at("/book/guides/x/"), Tier::Weight(1.0));
        assert_eq!(at("/reference/agents/"), Tier::Weight(1.0));
        assert_eq!(at("/by-example/snippets/refined-type/"), Tier::Weight(1.0));
        assert_eq!(at("/by-example/recipes/clock/"), Tier::Weight(1.2));
        assert_eq!(at("/reference/spec/scope/"), Tier::Weight(0.7));
        assert_eq!(at("/reference/diagnostics/"), Tier::Weight(0.7));
        assert_eq!(at("/reference/stdlib/bynk-html/"), Tier::Weight(0.5));
        assert_eq!(at("/reference/releases/v0-1-0/"), Tier::Excluded);
        assert_eq!(at("/blog/x/"), Tier::Weight(1.0));
    }

    #[test]
    fn a_recipe_beats_the_spec_for_the_same_words() {
        let book = tiered();
        let hits = search(&book, "time", 5, false);
        assert_eq!(
            hits[0].url,
            format!("{BOOK_BASE_URL}/by-example/recipes/current-time/")
        );
        // The specification page and the guide score alike raw, and the spec
        // comes first in reading order; the demotion puts it below the guide.
        let urls: Vec<&str> = hits.iter().map(|s| s.url.as_str()).collect();
        let guide = urls
            .iter()
            .position(|u| u.contains("/book/guides/"))
            .unwrap();
        let spec = urls
            .iter()
            .position(|u| u.contains("/reference/spec/"))
            .unwrap();
        assert!(guide < spec, "{urls:?}");
    }

    #[test]
    fn release_notes_are_left_out_unless_asked_for() {
        let book = tiered();
        let off = search(&book, "current time", 10, false);
        assert!(off.iter().all(|s| !s.url.contains("/releases/")));
        let on = search(&book, "current time", 10, true);
        assert!(on.iter().any(|s| s.url.contains("/releases/")));
        // Left out even when it is the only match.
        assert!(search(&book, "v1.0", 10, false).is_empty());
        assert!(!search(&book, "v1.0", 10, true).is_empty());
        assert!(
            render_markdown(&book, "v1.0", Detail::Full, false).contains("`releases`"),
            "a no-match note should say release notes are off"
        );
    }

    #[test]
    fn a_section_id_is_the_page_path_and_the_slug() {
        let book = parse(&bundle());
        let ids: Vec<&str> = book.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "reference/types#types",
                "reference/types#refined-types",
                "reference/types#aliases",
                "book/guides/agents#agents",
                // An explicit `{#anchor}` wins over the heading's own slug.
                "book/guides/agents#handlers",
                "book#the-bynk-book",
            ]
        );
    }

    #[test]
    fn an_explicit_anchor_wins_over_the_slug() {
        let book = parse(&page(
            "book/a.md",
            "# A\n\n## Erasing an instance {#erase}\n\ntext",
        ));
        assert_eq!(book.sections[0].id, "book/a#erase");
        assert_eq!(book.sections[0].trail, ["A", "Erasing an instance"]);
    }

    #[test]
    fn starlight_slugs_drop_punctuation_and_inline_markup() {
        assert_eq!(
            slugify("The portable surface — `bynk`"),
            "the-portable-surface--bynk"
        );
        assert_eq!(
            slugify("Opaque types, in one minute"),
            "opaque-types-in-one-minute"
        );
        assert_eq!(
            slugify("`do`: run a [unit](/x/) effect"),
            "do-run-a-unit-effect"
        );
        assert_eq!(slugify("§7.3.6 Adapters"), "736-adapters");
        assert_eq!(slugify("snake_case & Co"), "snake_case--co");
    }

    #[test]
    fn a_repeated_heading_gets_a_numeric_suffix() {
        let book = parse(&page(
            "book/a.md",
            "# A\n\nintro\n\n## Notes\n\none\n\n## Notes\n\ntwo\n\n## Notes\n\nthree",
        ));
        let ids: Vec<&str> = book.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "book/a#a",
                "book/a#notes",
                "book/a#notes-1",
                "book/a#notes-2"
            ]
        );
        // The same slug on another page starts again.
        let two = parse(&format!(
            "{}{}",
            page("book/a.md", "# A\n\n## Notes\n\none"),
            page("book/b.md", "# B\n\n## Notes\n\ntwo")
        ));
        assert_eq!(two.sections[0].id, "book/a#notes");
        assert_eq!(two.sections[1].id, "book/b#notes");
    }

    #[test]
    fn the_id_a_titles_search_prints_fetches_the_same_section() {
        let book = parse(&bundle());
        let titles = render_markdown(&book, "refined types", Detail::Titles, false);
        assert!(
            titles.contains(
                "1. Types › Refined types — `reference/types#refined-types` — A refined type adds a `where` predicate."
            ),
            "{titles}"
        );
        for hit in search(&book, "types", TITLE_RESULTS, false) {
            let fetched = section(&book, &hit.id).expect("every printed id resolves");
            assert_eq!(fetched[0].id, hit.id);
            assert_eq!(fetched[0].text, hit.text);
        }
        let out = render_section(&book, "reference/types#refined-types").unwrap();
        assert!(out.contains("# not a heading"), "{out}");
        assert!(out.contains("reference/types#refined-types"), "{out}");
    }

    #[test]
    fn titles_are_one_line_each_and_at_most_ten() {
        let mut body = String::from("# Many\n\n");
        for i in 0..14 {
            body.push_str(&format!(
                "## Item {i}\n\nThe item {i} needle. More text here.\n\n"
            ));
        }
        let book = parse(&page("book/m.md", &body));
        let out = render_markdown(&book, "needle", Detail::Titles, false);
        let lines: Vec<&str> = out
            .lines()
            .filter(|l| l.starts_with(|c: char| c.is_ascii_digit()))
            .collect();
        assert_eq!(lines.len(), TITLE_RESULTS, "{out}");
        assert!(
            lines[0].starts_with("1. Many › Item 0 — `book/m#item-0` — The item 0 needle."),
            "{}",
            lines[0]
        );
    }

    #[test]
    fn a_first_sentence_skips_code_and_stops_at_the_full_stop() {
        assert_eq!(
            first_sentence("```bynk\nx\n```\n\nFirst one. Second one."),
            "First one."
        );
        assert_eq!(first_sentence("```bynk\nx\n```"), "(code example)");
        assert_eq!(
            first_sentence("A line that\nwraps. Then more"),
            "A line that wraps."
        );
        let long = "word ".repeat(80);
        assert!(first_sentence(&long).chars().count() <= SUMMARY_CHARS + 1);
    }

    #[test]
    fn a_section_fetch_carries_its_sub_headings_and_stops_at_a_sibling() {
        let book = parse(&page(
            "book/a.md",
            "# A\n\nintro\n\n## B\n\nb text\n\n### C\n\nc text\n\n#### D\n\nd text\n\n## E\n\ne text",
        ));
        let b = section(&book, "book/a#b").unwrap();
        let trails: Vec<String> = b.iter().map(|s| s.trail.join(" > ")).collect();
        assert_eq!(trails, ["A > B", "A > B > C", "A > B > C > D"]);
        let out = render_section(&book, "book/a#b").unwrap();
        assert!(out.contains("### C\n\nc text"), "{out}");
        assert!(out.contains("#### D\n\nd text"), "{out}");
        assert!(!out.contains("e text"), "{out}");
    }

    #[test]
    fn an_unknown_section_id_suggests_a_titles_search() {
        let book = parse(&bundle());
        let err = render_section(&book, "reference/types#nope").unwrap_err();
        assert!(
            err.contains("reference/types#nope") && err.contains("titles"),
            "{err}"
        );
    }

    #[test]
    fn a_fetch_can_reach_a_release_note_by_id() {
        let book = tiered();
        let id = &book
            .sections
            .iter()
            .find(|s| s.url.contains("/releases/"))
            .unwrap()
            .id;
        assert!(render_section(&book, id).is_ok());
    }

    #[test]
    fn a_long_section_is_cut_with_its_fence_closed() {
        let body = format!("# A\n\n## Big\n\n```bynk\n{}```\n", "x\n".repeat(20_000));
        let book = parse(&page("book/a.md", &body));
        let out = render_section(&book, "book/a#big").unwrap();
        assert!(out.chars().count() < SECTION_CHARS + 600);
        assert!(out.contains("…(truncated: "), "{}", &out[out.len() - 200..]);
        assert_eq!(out.lines().filter(|l| l.starts_with("```")).count() % 2, 0);
    }

    #[test]
    fn json_carries_ids_and_the_detail() {
        let book = parse(&bundle());
        let doc: serde_json::Value =
            serde_json::from_str(&render_json(&book, "refined types", Detail::Titles, false))
                .unwrap();
        assert_eq!(doc["detail"], "titles");
        assert_eq!(doc["results"][0]["id"], "reference/types#refined-types");
        assert!(doc["results"][0]["summary"].is_string());
        let one: serde_json::Value = serde_json::from_str(
            &render_section_json(&book, "reference/types#refined-types").unwrap(),
        )
        .unwrap();
        assert_eq!(one["section"], "reference/types#refined-types");
    }

    #[test]
    fn a_by_example_page_maps_to_its_hosted_url() {
        assert_eq!(
            page_url("by-example/recipes/clock.mdx"),
            "https://bynk-lang.org/by-example/recipes/clock/"
        );
        assert_eq!(
            page_url("by-example/index.mdx"),
            "https://bynk-lang.org/by-example/"
        );
    }

    #[test]
    fn a_slug_taken_by_a_suffix_is_not_handed_out_twice() {
        let book = parse(&page(
            "book/a.md",
            "# A\n\nintro\n\n## Notes\n\none\n\n## Notes\n\ntwo\n\n## Notes 1\n\nthree",
        ));
        let ids: Vec<&str> = book.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "book/a#a",
                "book/a#notes",
                "book/a#notes-1",
                "book/a#notes-1-1"
            ]
        );
    }

    #[test]
    fn a_heading_with_no_text_of_its_own_still_resolves_and_carries_its_children() {
        let book = parse(&page(
            "book/a.md",
            "# A\n\nintro\n\n## Agents\n\n### Declaration\n\ndecl text\n\n### Keys\n\nkeys text\n\n## Other\n\nother",
        ));
        // Not searchable (it says nothing), but a real anchor.
        assert!(book.sections.iter().all(|s| s.id != "book/a#agents"));
        let parts = section(&book, "book/a#agents").expect("a bare heading is an id");
        let trails: Vec<String> = parts.iter().map(|s| s.trail.join(" > ")).collect();
        assert_eq!(
            trails,
            [
                "A > Agents",
                "A > Agents > Declaration",
                "A > Agents > Keys"
            ]
        );
        let out = render_section(&book, "book/a#agents").unwrap();
        assert!(
            out.contains("decl text") && out.contains("keys text"),
            "{out}"
        );
        assert!(!out.contains("other"), "{out}");
    }
}
