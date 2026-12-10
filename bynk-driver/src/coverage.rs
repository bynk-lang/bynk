//! `bynk test --coverage` — remap V8 line coverage onto `.bynk` source.
//!
//! The test runner already owns the two artefacts a coverage tool needs and a
//! user cannot reconstruct: it launches the `node` process that executes the
//! suite, and it holds the source maps from `.bynk` → emitted `.ts`. This module
//! is the "one genuinely new piece" the coverage proposal (issue #854, ADR
//! recorded at merge) calls out: it reads the raw V8 coverage the runtime writes
//! to `NODE_V8_COVERAGE`, and attributes each executed / unexecuted line back to
//! `.bynk` source through **two** line-level source-map hops:
//!
//! 1. `out-js/**/*.js.map` — tsc's map, `.js` line → emitted `.ts` line. `tsc`
//!    does **not** chain input maps, so this hop only reaches the `.ts`.
//! 2. `out/**/*.ts.map` — the emitter's map (ADR 0103), `.ts` line → `.bynk`
//!    line. Statement-anchored and line-level (generated column always 0).
//!
//! Composed, a covered `.js` line lands on a `.bynk` line. Emitted glue with no
//! `.bynk` origin (codec wrappers, capability injection, the module header) is
//! **unmapped** in hop 2, so it contributes nothing — it is counted as
//! out-of-scope, never as uncovered user code (the proposal's map-fidelity
//! mitigation, for free).
//!
//! **Decisions realised here** (recorded in the ADR): line/statement coverage
//! only, no branch coverage (DECISION B) — a `.bynk` line is *covered* if any
//! generated line mapping to it executed; and the measured set excludes the
//! `tests/` tree and the workers scaffold (DECISION D), filtered once on the
//! `out-js`-relative path of the executed `.js` — the emitted tree's own
//! top-level `tests/`/`workers/` dirs — before the maps are even consulted. The
//! `.bynk` side is deliberately *not* re-filtered, so a user source that merely
//! lives under a dir named `tests`/`workers` is still measured.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

/// Per-`.bynk`-file line coverage, keyed by a project-relative display path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCoverage {
    /// Project-relative `.bynk` path (forward-slashed), e.g. `src/limiter.bynk`.
    pub path: String,
    /// Covered executable lines (1-based count).
    pub covered: u32,
    /// Total executable lines attributed to this file (1-based count).
    pub total: u32,
    /// The uncovered executable lines, 1-based and ascending — the exact set the
    /// proposal's fixtures pin.
    pub uncovered: Vec<u32>,
    /// The covered executable lines, 1-based and ascending (#2104): with
    /// `uncovered`, every executable line, so an editor can mark both.
    pub covered_lines: Vec<u32>,
}

/// A whole-run coverage report: one [`FileCoverage`] per measured `.bynk` file,
/// sorted by path, plus the derived totals.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverageReport {
    pub files: Vec<FileCoverage>,
    /// #5281: how many `system` cases the run included. Their Workers run in process with the
    /// platform's doubles, outside what the runner's own process measures, so the lines they alone
    /// reach read as uncovered; the report says so when this is not zero.
    pub system_cases: u32,
}

impl CoverageReport {
    /// Total covered executable lines across every measured file.
    pub fn total_covered(&self) -> u32 {
        self.files.iter().map(|f| f.covered).sum()
    }

    /// Total executable lines across every measured file.
    pub fn total_lines(&self) -> u32 {
        self.files.iter().map(|f| f.total).sum()
    }

    /// Whole-run percentage (0–100), rounded to the nearest integer. A run that
    /// attributed no executable line is reported as 100% (nothing to cover).
    pub fn total_percent(&self) -> u32 {
        percent(self.total_covered(), self.total_lines())
    }

    /// Whether the report attributed no `.bynk` line at all — an empty measured
    /// set (e.g. an integration-only project whose only executed code is the
    /// workers scaffold DECISION D drops).
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// #5281: what a report says when the run included `system` cases, in both the text table and the
/// JSON `unmeasured.note`: those cases run the Workers in process, where the lines they alone reach
/// are not counted. `None` when no `system` case ran.
pub fn system_cases_note(system_cases: u32) -> Option<String> {
    (system_cases > 0).then(|| {
        let (count, ran) = if system_cases == 1 {
            ("1 `system` case".to_string(), "ran")
        } else {
            (format!("{system_cases} `system` cases"), "ran")
        };
        format!(
            "{count} {ran}: lines reached only through a `system` case's Workers are not counted, so a route tested only at `system` shows as uncovered here"
        )
    })
}

/// Coverage percentage of `covered`/`total`, rounded; `total == 0` → 100. Only a
/// genuinely complete run reads 100%: round-half-up would report `995/1000` as
/// `100%` while lines are still uncovered — self-contradicting in the table and
/// a false green for a CI gate keyed on the JSON `percent` — so a run with any
/// uncovered line is clamped to at most 99.
pub fn percent(covered: u32, total: u32) -> u32 {
    if total == 0 || covered >= total {
        100
    } else {
        let rounded = (covered as u64 * 100 + total as u64 / 2) / total as u64;
        (rounded as u32).min(99)
    }
}

// -- V8 coverage JSON (the `NODE_V8_COVERAGE` output shape) --

#[derive(Deserialize)]
struct V8Document {
    #[serde(default)]
    result: Vec<V8Script>,
}

#[derive(Deserialize)]
struct V8Script {
    url: String,
    #[serde(default)]
    functions: Vec<V8Function>,
}

#[derive(Deserialize)]
struct V8Function {
    #[serde(default)]
    ranges: Vec<V8Range>,
}

#[derive(Deserialize)]
struct V8Range {
    #[serde(rename = "startOffset")]
    start: usize,
    #[serde(rename = "endOffset")]
    end: usize,
    count: i64,
    /// Set after parsing on the first range of a V8 function entry, which is
    /// the whole function's own range; the rest are nested block ranges.
    #[serde(skip)]
    function: bool,
}

/// Collect coverage from a finished run and attribute it to `.bynk` source.
///
/// - `v8_dir` — the directory `NODE_V8_COVERAGE` was pointed at.
/// - `out_js_root` — where the executed `.js` and tsc's `.js.map` live.
/// - `out_root` — where the emitted `.ts` and the emitter's `.ts.map` live.
/// - `source_root` — the project root the `.bynk` paths are relativised against.
///
/// Any file it cannot read or parse is skipped rather than failing the run —
/// coverage is a report *about* a run that already happened, so a partial map
/// should degrade the numbers, never abort. Reading the V8 directory is the one
/// hard error surfaced (it is the runner's own temp dir).
pub fn collect_coverage(
    v8_dir: &Path,
    out_js_root: &Path,
    out_root: &Path,
    source_root: &Path,
) -> std::io::Result<CoverageReport> {
    let canonical_root = source_root.canonicalize().ok();
    // 1. Fold every V8 document into per-script merged ranges. A single-process
    //    run writes one file, but Node may split across several; merging the
    //    ranges (and taking the innermost at lookup time) is correct either way.
    let mut scripts: HashMap<PathBuf, Vec<V8Range>> = HashMap::new();
    for entry in std::fs::read_dir(v8_dir)? {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<V8Document>(&text) else {
            continue;
        };
        for script in doc.result {
            let Some(fs_path) = file_url_to_path(&script.url) else {
                continue;
            };
            let canon = std::fs::canonicalize(&fs_path).unwrap_or(fs_path);
            let ranges = scripts.entry(canon).or_default();
            for func in script.functions {
                let first = ranges.len();
                ranges.extend(func.ranges);
                if let Some(r) = ranges.get_mut(first) {
                    r.function = true;
                }
            }
        }
    }

    let out_js_canon =
        std::fs::canonicalize(out_js_root).unwrap_or_else(|_| out_js_root.to_path_buf());

    // Accumulate per `.bynk` file: the executable lines seen, and which executed.
    let mut acc: BTreeMap<String, FileAcc> = BTreeMap::new();

    for (script_id, (script_path, ranges)) in scripts.iter().enumerate() {
        let Ok(rel) = script_path.strip_prefix(&out_js_canon) else {
            continue;
        };
        // DECISION D: drop the workers scaffold, the emitted test modules, and
        // the runtime — before the maps are consulted. These are the emitted
        // `out-js` paths, so the filter is on the generated tree, not `.bynk`.
        if !is_measurable_emitted(rel) {
            continue;
        }
        let Ok(js_text) = std::fs::read_to_string(script_path) else {
            continue;
        };
        // Hop 1: tsc's `.js.map` sits beside the `.js`.
        let js_map_path = append_ext(script_path, "map");
        let Some(js_map) = std::fs::read_to_string(&js_map_path)
            .ok()
            .and_then(|s| SourceMap::parse(&s))
        else {
            continue;
        };
        // Hop 2: the emitter's `.ts.map`, mirrored under `out/` at the same rel
        // path (tsc's `rootDir: "."`, `outDir: "./out-js"` keeps the tree 1:1).
        let ts_rel = rel.with_extension("ts");
        let ts_map_path = append_ext(&out_root.join(&ts_rel), "map");
        let Some(ts_map) = std::fs::read_to_string(&ts_map_path)
            .ok()
            .and_then(|s| SourceMap::parse(&s))
        else {
            continue;
        };

        let line_reps = line_representatives(&js_text);
        for (js_line, rep_off) in line_reps.iter().enumerate() {
            let Some(off) = rep_off else { continue };
            // The verdict for this generated line is the *innermost* V8 range
            // covering it — see [`innermost_range`]. A generated line covered by
            // no range (the trailing `sourceMappingURL` comments) attributes
            // nothing.
            let Some(hit) = innermost_range(*off, ranges) else {
                continue;
            };
            let Some(js_segs) = js_map.lines.get(js_line) else {
                continue;
            };
            for &(_js_src, ts_line) in js_segs {
                let Some(ts_segs) = ts_map.lines.get(ts_line as usize) else {
                    continue;
                };
                for &(bynk_src, bynk_line) in ts_segs {
                    let Some(bynk_abs) = ts_map.sources.get(bynk_src) else {
                        continue;
                    };
                    if !is_project_source(bynk_abs) {
                        continue;
                    }
                    let disp = relativise(bynk_abs, source_root, canonical_root.as_deref());
                    // DECISION D is enforced once, authoritatively, on the emitted
                    // tree by `is_measurable_emitted` (the `tests/` and `workers/`
                    // top-level dirs of `out-js`). We deliberately do *not* re-filter
                    // on the `.bynk` side: a user source that merely lives under a
                    // dir named `tests`/`workers` (e.g. `src/workers/helpers.bynk`)
                    // is real code whose `.js` already passed the emitted filter, so
                    // dropping it here would silently omit it from coverage.
                    let file = acc.entry(disp).or_default();
                    // Lines are 1-based in every report the user sees. See
                    // [`FileAcc::observe`] for how the generated lines mapping to
                    // one `.bynk` line combine into its verdict.
                    let line1 = bynk_line + 1;
                    file.observe(line1, script_id, hit);
                }
            }
        }
    }

    let files = acc
        .into_iter()
        .map(|(path, a)| {
            let total = a.lines.len() as u32;
            let mut covered_lines = Vec::new();
            let mut uncovered = Vec::new();
            for (&line, verdict) in &a.lines {
                if verdict.covered() {
                    covered_lines.push(line);
                } else {
                    uncovered.push(line);
                }
            }
            FileCoverage {
                path,
                covered: covered_lines.len() as u32,
                total,
                uncovered,
                covered_lines,
            }
        })
        .collect();
    Ok(CoverageReport {
        files,
        system_cases: 0,
    })
}

#[derive(Default)]
struct FileAcc {
    /// Per 1-based `.bynk` line, what the generated lines mapping to it showed.
    /// `BTreeMap` keeps the uncovered list ascending for free.
    lines: BTreeMap<u32, LineVerdict>,
}

#[derive(Default)]
struct LineVerdict {
    /// Executed (`count > 0`) ranges mapping to the line, as `(script, start, end)`.
    executed: Vec<(usize, usize, usize)>,
    /// Never-entered function ranges mapping to the line, in the same form.
    uncalled_fns: Vec<(usize, usize, usize)>,
}

impl LineVerdict {
    /// Covered if some executed range does not strictly contain an uncalled
    /// function that maps to the line. Offsets are only comparable within one
    /// script, hence the script id.
    fn covered(&self) -> bool {
        self.executed.iter().any(|&(es, estart, eend)| {
            !self.uncalled_fns.iter().any(|&(fs, fstart, fend)| {
                es == fs && estart <= fstart && fend <= eend && (fend - fstart) < (eend - estart)
            })
        })
    }
}

impl FileAcc {
    /// Record that a generated position in `script` whose innermost V8 range is
    /// `hit` maps to `line`.
    ///
    /// The line is covered if some generated line mapping to it executed
    /// (ADR 0271 DECISION B), with one exception: an uncalled *function* vetoes
    /// an executed range that strictly contains it. That keeps a hoisted export
    /// (a whole-module range enclosing the function, mapped to its declaration
    /// line) from masking an uncalled function, while an unrelated sibling
    /// function, whatever its size, decides nothing. A not-taken *block* never
    /// vetoes: whether V8 split a block range out depends on which code ran, so
    /// letting it decide made one line's verdict vary with the test subset
    /// (#2270).
    fn observe(&mut self, line: u32, script: usize, hit: Hit) {
        let slot = self.lines.entry(line).or_default();
        let entry = (script, hit.start, hit.end);
        if hit.count > 0 {
            slot.executed.push(entry);
        } else if hit.function {
            slot.uncalled_fns.push(entry);
        }
    }
}

/// A V8 range containing a sampled offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hit {
    start: usize,
    end: usize,
    count: i64,
    /// A whole-function range, as opposed to a nested block range.
    function: bool,
}

/// The **innermost** (smallest-span) V8 range containing `off`. V8 block coverage
/// nests a not-taken block's `count: 0` range inside
/// its enclosing function's `count: N` range, so the smallest containing range
/// is the precise verdict for that position. `None` if no range contains `off`.
fn innermost_range(off: usize, ranges: &[V8Range]) -> Option<Hit> {
    let mut best: Option<Hit> = None;
    for r in ranges {
        if r.start <= off && off < r.end {
            let span = r.end - r.start;
            match best {
                Some(b)
                    if span > b.end - b.start
                        || (span == b.end - b.start && r.count <= b.count) => {}
                _ => {
                    best = Some(Hit {
                        start: r.start,
                        end: r.end,
                        count: r.count,
                        function: r.function,
                    })
                }
            }
        }
    }
    best
}

/// For each generated line, the **UTF-16 offset** of its first non-whitespace
/// char — the position sampled against the V8 ranges. `None` for a blank line
/// (nothing to attribute; such lines carry no mapping anyway).
///
/// #2146: a leading `export ` is skipped. The runner compiles to ES modules, so
/// a function line reads `export function f(…) {`, and V8's range for `f`
/// starts at `function`: sampling the `export` keyword would land in the
/// module's range, which ran at load, and count an uncalled function's
/// declaration line as covered.
///
/// V8 coverage `startOffset`/`endOffset` index the source as a JS string, i.e.
/// in UTF-16 code units, not UTF-8 bytes (the same space `v8-to-istanbul`/`c8`
/// use). For ASCII-only output the two coincide, but a single non-ASCII char
/// earlier in the file (a Unicode `.bynk` string literal carried into the `.js`)
/// shifts every later byte offset relative to V8's counting, which would select
/// the wrong range. So offsets are accumulated in UTF-16 units to match.
fn line_representatives(text: &str) -> Vec<Option<usize>> {
    let mut out = Vec::new();
    let mut u16_off = 0usize;
    for line in text.split_inclusive('\n') {
        let mut rep = None;
        let mut o = u16_off;
        for c in line.chars() {
            if c.is_whitespace() {
                o += c.len_utf16();
            } else {
                rep = Some(o);
                break;
            }
        }
        if let Some(start) = rep {
            let rest = line.trim_start();
            if let Some(after) = rest.strip_prefix("export ")
                && !after.trim().is_empty()
            {
                // `export ` and the spaces after it are ASCII, so the bytes
                // skipped are as many UTF-16 units.
                rep = Some(start + rest.len() - after.trim_start().len());
            }
        }
        out.push(rep);
        u16_off += line.chars().map(char::len_utf16).sum::<usize>();
    }
    out
}

/// #5268: whether a source-map source is one of the project's own files, the only ones measured.
///
/// The emitter records a project file by its absolute path on disk. The standard library's units
/// run under a project that consumes them too, but they are embedded in the compiler, so their
/// maps name them by an embedded path (`bynk.bynk`, `bynk/cloudflare.bynk`): not a file on disk,
/// and so not absolute. Those are lines a project can neither cover nor act on, so they are
/// neither listed nor counted in the total.
fn is_project_source(map_source: &str) -> bool {
    Path::new(map_source).is_absolute()
}

/// Whether an emitted `out-js`-relative path is a file we measure: not the
/// `tests/` tree, not the `workers/` scaffold, not the shared runtime, and a
/// `.js` module (DECISION D).
fn is_measurable_emitted(rel: &Path) -> bool {
    if rel.extension().and_then(|e| e.to_str()) != Some("js") {
        return false;
    }
    let mut comps = rel.components();
    match comps.next() {
        Some(Component::Normal(c)) if c == "tests" || c == "workers" => return false,
        _ => {}
    }
    // The runtime helpers are framework code, never user source: the whole
    // `__bynk_runtime/` tree (ADR 0615). Only the first path component is
    // matched, so a user path that merely contains the name is still measured.
    if matches!(rel.components().next(), Some(Component::Normal(c)) if c == "__bynk_runtime") {
        return false;
    }
    true
}

/// Relativise an absolute `.bynk` source path against the project root, forward-
/// slashed. Falls back to the file name, then the path verbatim, so an
/// out-of-tree source (a synthetic unit) still renders something legible.
///
/// `canonical_root` is `source_root` canonicalised (#2104): a relative root
/// (`bynk test .`) never prefixes an absolute map source, which collapsed
/// `src/window.bynk` to `window.bynk`, so the absolute form is tried too.
fn relativise(abs: &str, source_root: &Path, canonical_root: Option<&Path>) -> String {
    let p = Path::new(abs);
    for root in std::iter::once(source_root).chain(canonical_root) {
        if let Ok(rel) = p.strip_prefix(root) {
            return forward_slash(rel);
        }
    }
    // The map source is stored forward-slashed absolute; the root may be a
    // different textual form of the same dir. Fall back to the file name.
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| abs.to_string())
}

fn forward_slash(p: &Path) -> String {
    p.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Convert a `file://` URL to a filesystem path, minimally percent-decoding.
/// Returns `None` for a non-`file:` URL (e.g. `node:internal/...`).
fn file_url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // `file:///abs` → `/abs`; a host part is not expected for local coverage.
    let path = rest
        .strip_prefix('/')
        .map(|r| format!("/{r}"))
        .unwrap_or_else(|| rest.to_string());
    Some(PathBuf::from(percent_decode(&path)))
}

/// Minimal `%XX` percent-decoding — enough for paths with spaces in a temp dir.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Append `.ext` to a path's file name (`foo.js` + `map` → `foo.js.map`), unlike
/// [`Path::with_extension`] which would replace `js`.
fn append_ext(path: &Path, ext: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".");
    name.push(ext);
    path.with_file_name(name)
}

// -- Source-map v3 (the subset needed for line attribution) --

/// A decoded source-map: its `sources` list and, per generated line (0-based),
/// the segments on that line as `(source_index, source_line_0based)`. Generated
/// and source columns are decoded to keep the VLQ deltas honest, then dropped —
/// attribution is line-level on both hops.
pub(crate) struct SourceMap {
    pub(crate) sources: Vec<String>,
    lines: Vec<Vec<(usize, u32)>>,
}

impl SourceMap {
    /// #3068: the source file name and 0-based source line of the nearest
    /// mapped generated line at or before `gen_line` (0-based) — ADR 0103 D2's
    /// "enclosing statement" rule read backwards, for a `tsc` error position.
    pub(crate) fn resolve(&self, gen_line: usize) -> Option<(&str, u32)> {
        let upto = gen_line.min(self.lines.len().checked_sub(1)?);
        self.lines[..=upto]
            .iter()
            .rev()
            .find_map(|segs| segs.first())
            .and_then(|&(src, line)| Some((self.sources.get(src)?.as_str(), line)))
    }

    pub(crate) fn parse(json: &str) -> Option<SourceMap> {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default)]
            sources: Vec<String>,
            #[serde(default)]
            mappings: String,
        }
        let raw: Raw = serde_json::from_str(json).ok()?;
        Some(SourceMap {
            sources: raw.sources,
            lines: decode_line_mappings(&raw.mappings),
        })
    }
}

/// Decode a v3 `mappings` string into, per generated line, its `(src_idx,
/// src_line)` segments (both 0-based). Follows the VLQ delta rules: the source
/// index/line/column deltas persist across segments *and* lines; the generated
/// column resets at each line boundary. A one-field segment (generated column
/// only, no source) carries no attribution and is skipped.
fn decode_line_mappings(mappings: &str) -> Vec<Vec<(usize, u32)>> {
    let mut lines = Vec::new();
    // Source index and source line are independent running totals that persist
    // across segments and lines (the source column would be a third, but line
    // attribution never needs it). The generated column resets each line and is
    // irrelevant here, so it is decoded but discarded.
    let (mut src, mut src_line) = (0i64, 0i64);
    for seg_line in mappings.split(';') {
        let mut segs = Vec::new();
        for seg in seg_line.split(',') {
            if seg.is_empty() {
                continue;
            }
            let fields = vlq_decode(seg);
            if fields.len() >= 4 {
                src += fields[1];
                src_line += fields[2];
                if src >= 0 && src_line >= 0 {
                    segs.push((src as usize, src_line as u32));
                }
            }
        }
        lines.push(segs);
    }
    lines
}

/// Base64-VLQ-decode one segment into its signed fields.
fn vlq_decode(seg: &str) -> Vec<i64> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut shift, mut acc) = (0u32, 0i64);
    for &c in seg.as_bytes() {
        let Some(d) = B64.iter().position(|&b| b == c).map(|p| p as i64) else {
            continue;
        };
        acc += (d & 0b11111) << shift;
        if d & 0b100000 != 0 {
            shift += 5;
        } else {
            let value = if acc & 1 == 1 { -(acc >> 1) } else { acc >> 1 };
            out.push(value);
            shift = 0;
            acc = 0;
        }
    }
    out
}

// -- Rich rendering --

/// Render the human coverage summary — a per-file bar, percentage, covered/total
/// line count, and the uncovered-line ranges — plus a total row. Trailing
/// newline. An empty report renders a single "no coverage attributed" note.
/// With `colour`, each bar and percentage is red, amber or green by
/// [`crate::colour::coverage_style`], and the uncovered ranges red.
pub fn render_rich(report: &CoverageReport, colour: bool) -> String {
    use crate::colour::{Style, coverage_style, paint};
    let mut out = String::new();
    out.push_str(&format!("\n{}\n", paint(colour, Style::Bold, "Coverage")));
    let note = |out: &mut String| {
        if let Some(note) = system_cases_note(report.system_cases) {
            out.push_str(&format!("  note: {}\n", paint(colour, Style::Dim, &note)));
        }
    };
    if report.is_empty() {
        out.push_str("  (no executable `.bynk` lines were attributed)\n");
        note(&mut out);
        return out;
    }
    let name_w = report
        .files
        .iter()
        .map(|f| f.path.len())
        .max()
        .unwrap_or(0)
        .max(5);
    // The bar and the right-aligned percentage, painted as one.
    let gauge = |covered: u32, total: u32, pct: u32| {
        paint(
            colour,
            coverage_style(pct),
            &format!("{}  {:>3}%", bar(covered, total), pct),
        )
    };
    for f in &report.files {
        let pct = percent(f.covered, f.total);
        out.push_str(&format!(
            "  {:<name_w$}  {}   ({}/{} lines)",
            f.path,
            gauge(f.covered, f.total, pct),
            f.covered,
            f.total,
        ));
        if !f.uncovered.is_empty() {
            out.push_str(&format!(
                "  uncovered: {}",
                paint(colour, Style::Red, &format_ranges(&f.uncovered))
            ));
        }
        out.push('\n');
    }
    let dashes = "─".repeat(name_w + 24);
    out.push_str(&format!("  {}\n", paint(colour, Style::Dim, &dashes)));
    out.push_str(&format!(
        "  {}  {}   ({}/{} lines)\n",
        paint(colour, Style::Bold, &format!("{:<name_w$}", "total")),
        gauge(
            report.total_covered(),
            report.total_lines(),
            report.total_percent()
        ),
        report.total_covered(),
        report.total_lines(),
    ));
    note(&mut out);
    out
}

/// An 8-cell coverage bar: filled `▓` proportional to the covered fraction, the
/// remainder `·`.
fn bar(covered: u32, total: u32) -> String {
    const CELLS: u32 = 8;
    let filled = if total == 0 {
        CELLS
    } else {
        (covered as u64 * CELLS as u64 / total as u64) as u32
    };
    let mut s = String::new();
    for _ in 0..filled {
        s.push('▓');
    }
    for _ in filled..CELLS {
        s.push('·');
    }
    s
}

/// Compress a sorted line list into comma-separated ranges: `[6,7,8,51]` →
/// `"6-8, 51"`.
pub fn format_ranges(lines: &[u32]) -> String {
    let mut parts = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let start = lines[i];
        let mut end = start;
        while i + 1 < lines.len() && lines[i + 1] == end + 1 {
            end += 1;
            i += 1;
        }
        if start == end {
            parts.push(format!("{start}"));
        } else {
            parts.push(format!("{start}-{end}"));
        }
        i += 1;
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    /// The rich table is plain without colour, and with it each gauge is red,
    /// amber or green by its percentage, and the uncovered lines red.
    #[test]
    fn render_rich_colours_by_percentage() {
        use super::{CoverageReport, FileCoverage, render_rich};
        let file = |path: &str, covered: u32, total: u32| FileCoverage {
            path: path.to_string(),
            covered,
            total,
            uncovered: (covered + 1..=total).collect(),
            covered_lines: (1..=covered).collect(),
        };
        let report = CoverageReport {
            files: vec![
                file("src/a.bynk", 9, 10),
                file("src/b.bynk", 6, 10),
                file("src/c.bynk", 1, 10),
            ],
            system_cases: 0,
        };
        let plain = render_rich(&report, false);
        assert!(!plain.contains('\x1b'), "{plain}");
        assert!(
            plain.contains("  src/a.bynk  ▓▓▓▓▓▓▓·   90%   (9/10 lines)  uncovered: 10\n"),
            "{plain}"
        );
        let coloured = render_rich(&report, true);
        assert!(
            coloured.contains("\x1b[32m▓▓▓▓▓▓▓·   90%\x1b[39m"),
            "{coloured}"
        );
        assert!(
            coloured.contains("\x1b[33m▓▓▓▓····   60%\x1b[39m"),
            "{coloured}"
        );
        assert!(
            coloured.contains("\x1b[31m········   10%\x1b[39m"),
            "{coloured}"
        );
        assert!(
            coloured.contains("uncovered: \x1b[31m10\x1b[39m"),
            "{coloured}"
        );
        // The total is 16/30, 53%: amber.
        assert!(
            coloured.contains("\x1b[33m▓▓▓▓····   53%\x1b[39m"),
            "{coloured}"
        );
    }

    /// #5281: the text report ends with a note when `system` cases ran, also over a report that
    /// attributed no line, and says nothing when none did.
    #[test]
    fn render_rich_notes_that_system_cases_are_not_measured() {
        use super::{CoverageReport, FileCoverage, render_rich};
        let file = FileCoverage {
            path: "src/a.bynk".to_string(),
            covered: 1,
            total: 2,
            uncovered: vec![2],
            covered_lines: vec![1],
        };
        let with = |files: Vec<FileCoverage>, system_cases: u32| {
            render_rich(
                &CoverageReport {
                    files,
                    system_cases,
                },
                false,
            )
        };
        let one = with(vec![file.clone()], 1);
        assert!(
            one.ends_with("shows as uncovered here\n")
                && one.contains("  note: 1 `system` case ran: "),
            "{one}"
        );
        assert!(
            with(vec![file.clone()], 3).contains("  note: 3 `system` cases ran: "),
            "the note counts the cases"
        );
        let empty = with(Vec::new(), 2);
        assert!(
            empty.contains("no executable `.bynk` lines")
                && empty.contains("note: 2 `system` cases ran"),
            "{empty}"
        );
        let none = with(vec![file], 0);
        assert!(
            !none.contains("note:") && !none.contains("`system`"),
            "{none}"
        );
    }

    /// #3068: `resolve` reads ADR 0103's "enclosing statement" rule backwards: an
    /// error on an unmapped generated line (a closing brace) takes the nearest
    /// mapped line at or before it.
    #[test]
    fn resolve_takes_the_nearest_mapped_line_at_or_before() {
        // Generated line 1 maps to source line 2; lines 0, 2 and 3 carry nothing.
        let m = SourceMap::parse(r#"{"sources":["a.bynk"],"mappings":";AAEA;;;"}"#).unwrap();
        assert_eq!(m.resolve(0), None);
        assert_eq!(m.resolve(1), Some(("a.bynk", 2)));
        assert_eq!(m.resolve(3), Some(("a.bynk", 2)));
        // Past the end of the map is the last mapped line too.
        assert_eq!(m.resolve(99), Some(("a.bynk", 2)));
    }

    use super::*;

    #[test]
    fn a_relative_root_still_relativises_through_its_canonical_form() {
        // #2104: `bynk test .` hands a relative root; the map's sources are
        // absolute, so only the canonical root prefixes them.
        let abs = "/work/shop/src/window.bynk";
        assert_eq!(
            relativise(abs, Path::new("."), Some(Path::new("/work/shop"))),
            "src/window.bynk"
        );
        assert_eq!(
            relativise(abs, Path::new("/work/shop"), None),
            "src/window.bynk"
        );
        // Outside the root: the file name, as before.
        assert_eq!(
            relativise(abs, Path::new("."), Some(Path::new("/elsewhere"))),
            "window.bynk"
        );
    }

    #[test]
    fn only_an_absolute_map_source_is_a_project_file() {
        // #5268: a project file is named by its absolute path; the library's embedded units by
        // a path that is not one.
        // Built from a platform-absolute base: a path with no drive letter is not absolute on Windows.
        let base = std::env::temp_dir().join("shop");
        for project in ["src/window.bynk", "src/bynk/cloudflare.bynk"] {
            let abs = base.join(project);
            assert!(is_project_source(&abs.to_string_lossy()), "{abs:?}");
        }
        for library in [
            "bynk.bynk",
            "bynk/cloudflare.bynk",
            "bynk/locale/types.bynk",
            "types.bynk",
        ] {
            assert!(!is_project_source(library), "{library}");
        }
    }

    #[test]
    fn vlq_decodes_signed_fields() {
        // "AAAA" → [0,0,0,0]; "AAEA" → [0,0,2,0]; "AACE" → [0,0,1,2]; "D" → [-1].
        assert_eq!(vlq_decode("AAAA"), vec![0, 0, 0, 0]);
        assert_eq!(vlq_decode("AAEA"), vec![0, 0, 2, 0]);
        assert_eq!(vlq_decode("AACE"), vec![0, 0, 1, 2]);
        assert_eq!(vlq_decode("D"), vec![-1]);
    }

    #[test]
    fn line_mappings_track_running_source_line() {
        // The emitter's `.ts.map` for the two-fn spike: 5 blank lines, then
        // src lines 2,3,3,6,7,8 (0-based) — running deltas across lines.
        let m = ";;;;;AAEA;AACE;AAAA;AAGF;AACE;AACA";
        let lines = decode_line_mappings(m);
        assert_eq!(lines[0], vec![]);
        assert_eq!(lines[5], vec![(0, 2)]);
        assert_eq!(lines[6], vec![(0, 3)]);
        assert_eq!(lines[7], vec![(0, 3)]);
        assert_eq!(lines[8], vec![(0, 6)]);
        assert_eq!(lines[9], vec![(0, 7)]);
        assert_eq!(lines[10], vec![(0, 8)]);
    }

    #[test]
    fn innermost_range_prefers_the_tightest_span() {
        // A module range (count 1) with a nested uncalled-fn range (count 0):
        // a position inside the fn is uncovered, one outside it is covered.
        let ranges = vec![
            V8Range {
                start: 0,
                end: 100,
                count: 1,
                function: true,
            },
            V8Range {
                start: 40,
                end: 60,
                count: 0,
                function: true,
            },
        ];
        let hit = |start, end, count| Hit {
            start,
            end,
            count,
            function: true,
        };
        assert_eq!(innermost_range(10, &ranges), Some(hit(0, 100, 1)));
        assert_eq!(innermost_range(50, &ranges), Some(hit(40, 60, 0)));
        assert_eq!(innermost_range(200, &ranges), None); // outside every range
    }

    fn hit(start: usize, end: usize, count: i64, function: bool) -> Hit {
        Hit {
            start,
            end,
            count,
            function,
        }
    }

    #[test]
    fn file_acc_lets_an_uncalled_function_veto_the_executed_range_enclosing_it() {
        // The hoisted-export hazard: a `.bynk` line reached both by a wide
        // module range that ran (the `exports.f = f;` line) and the function
        // range inside it that did not (the never-called body). → uncovered.
        let mut acc = FileAcc::default();
        acc.observe(7, 0, hit(0, 352, 1, true));
        acc.observe(7, 0, hit(100, 161, 0, true));
        assert!(!acc.lines[&7].covered());
    }

    #[test]
    fn file_acc_does_not_let_an_unrelated_uncalled_function_veto() {
        // #2270 review: two sibling helpers anchored to one line. Whatever their
        // relative sizes, an uncalled one does not veto a called one.
        for (called, uncalled) in [((0, 200), (300, 350)), ((0, 50), (300, 600))] {
            let mut acc = FileAcc::default();
            acc.observe(5, 0, hit(called.0, called.1, 2, true));
            acc.observe(5, 0, hit(uncalled.0, uncalled.1, 0, true));
            assert!(acc.lines[&5].covered(), "{called:?} vs {uncalled:?}");
        }
        // The same ranges in different scripts are never nested.
        let mut acc = FileAcc::default();
        acc.observe(5, 0, hit(0, 500, 1, true));
        acc.observe(5, 1, hit(10, 20, 0, true));
        assert!(acc.lines[&5].covered());
    }

    #[test]
    fn file_acc_ignores_a_not_taken_block_on_an_executed_line() {
        // #2270: a not-taken block range (a guard's `throw`, an unused arm)
        // mapping to a line that also ran does not make the line uncovered.
        let mut acc = FileAcc::default();
        acc.observe(5, 0, hit(0, 671, 2, true));
        acc.observe(5, 0, hit(10, 59, 0, false));
        acc.observe(5, 0, hit(100, 214, 2, false));
        assert!(acc.lines[&5].covered());
        // With only the not-taken block, the line is uncovered.
        let mut only = FileAcc::default();
        only.observe(5, 0, hit(10, 59, 0, false));
        assert!(!only.lines[&5].covered());
    }

    #[test]
    fn file_acc_covers_a_line_when_an_executed_range_is_inside_an_uncalled_function() {
        // The executed range is narrower than the uncalled function and nested
        // in it (a count-N block inside a count-0 function cannot happen in V8,
        // but equal spans must not veto either): covered.
        let mut acc = FileAcc::default();
        acc.observe(3, 0, hit(10, 20, 1, false));
        acc.observe(3, 0, hit(0, 100, 0, true));
        assert!(acc.lines[&3].covered());
        let mut tie = FileAcc::default();
        tie.observe(3, 0, hit(0, 100, 1, true));
        tie.observe(3, 0, hit(0, 100, 0, true));
        assert!(tie.lines[&3].covered());
    }

    #[test]
    fn line_representatives_pick_first_nonspace() {
        let reps = line_representatives("ab\n    cd\n\n  \nx");
        assert_eq!(reps[0], Some(0)); // "ab"
        assert_eq!(reps[1], Some(7)); // "    cd" → 'c' at 3+4
        assert_eq!(reps[2], None); // blank
        assert_eq!(reps[3], None); // whitespace-only
        assert_eq!(reps[4], Some(14)); // "x"
    }

    #[test]
    fn line_representatives_skip_a_leading_export() {
        // #2146: an ES module's `export function f() {` samples at `function`,
        // where V8's range for `f` starts, not at `export` (the module range).
        let reps = line_representatives("export function f() {\n  export  const x = 1;\nexport\n");
        assert_eq!(reps[0], Some(7)); // "function"
        assert_eq!(reps[1], Some(32)); // 22 + 2 indent + "export  " → 'c'
        assert_eq!(reps[2], Some(45)); // a bare `export` keeps its own offset
    }

    #[test]
    fn line_representatives_count_utf16_units_not_bytes() {
        // An em-dash (`—`, U+2014: 3 UTF-8 bytes, 1 UTF-16 unit) on line 0 must
        // not shift line 1's offset — V8 counts UTF-16 units, so a byte-based
        // accumulator would report 9 (7 + 2) here and mis-sample the ranges.
        let reps = line_representatives("a — b\nx");
        assert_eq!(reps[0], Some(0)); // "a — b"
        // "a — b\n" = 6 UTF-16 units (byte length would be 8: '—' is 3 bytes).
        assert_eq!(reps[1], Some(6)); // "x" at UTF-16 offset 6, not byte 8
        // An astral char (`🎉`, 2 UTF-16 units) shifts by 2, matching V8.
        let reps = line_representatives("🎉\ny");
        assert_eq!(reps[0], Some(0));
        assert_eq!(reps[1], Some(3)); // 🎉(2) + '\n'(1) = 3
    }

    #[test]
    fn format_ranges_compresses_runs() {
        assert_eq!(format_ranges(&[6, 7, 8, 51]), "6-8, 51");
        assert_eq!(format_ranges(&[3]), "3");
        assert_eq!(format_ranges(&[1, 2, 4, 5, 6]), "1-2, 4-6");
        assert_eq!(format_ranges(&[]), "");
    }

    #[test]
    fn percent_rounds_and_guards_zero() {
        assert_eq!(percent(0, 0), 100);
        assert_eq!(percent(42, 49), 86);
        assert_eq!(percent(2, 5), 40);
        assert_eq!(percent(11, 11), 100);
    }

    #[test]
    fn percent_never_reports_100_for_an_incomplete_run() {
        // Round-half-up would give 100 here; a run with any uncovered line must
        // read at most 99 so the table and the JSON `percent` never falsely green.
        assert_eq!(percent(995, 1000), 99);
        assert_eq!(percent(199, 200), 99);
        assert_eq!(percent(1000, 1000), 100); // genuinely complete
        assert_eq!(percent(0, 5), 0);
    }

    #[test]
    fn measurable_filter_drops_tests_workers_runtime() {
        assert!(is_measurable_emitted(Path::new("src/limiter.js")));
        assert!(is_measurable_emitted(Path::new("limiter.js")));
        assert!(!is_measurable_emitted(Path::new("tests/main.js")));
        assert!(!is_measurable_emitted(Path::new("workers/api/handlers.js")));
        assert!(!is_measurable_emitted(Path::new(
            "__bynk_runtime/result.js"
        )));
        assert!(is_measurable_emitted(Path::new("src/__bynk_runtime/x.js")));
        assert!(!is_measurable_emitted(Path::new("src/limiter.js.map")));
    }

    #[test]
    fn file_url_round_trips_to_path() {
        assert_eq!(
            file_url_to_path("file:///private/tmp/a%20b/out-js/m.js"),
            Some(PathBuf::from("/private/tmp/a b/out-js/m.js"))
        );
        assert_eq!(file_url_to_path("node:internal/modules"), None);
    }
}
