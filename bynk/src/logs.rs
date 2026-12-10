//! `bynk dev` worker logs (#2474): each line a `wrangler dev` prints, with the
//! stack frames that name generated TypeScript rewritten to the `.bynk` source
//! line they came from.
//!
//! The emitter writes a source-map v3 document beside every generated module
//! (`<file>.ts.map`, ADR 0103/0569). A runtime error in a handler prints frames
//! like `at http_GET (/…/.bynk/dev/workers/shop/handlers.ts:57:11)`; that line
//! is useless to someone who wrote `.bynk`. [`Rewriter`] looks the position up
//! in the module's map and puts the `.bynk` location in its place, so the
//! terminal, and the editor's log view, can link straight to the source.
//!
//! The rewriting is the driver's rather than the editor's so the CLI benefits
//! too. It is line-at-a-time and total: a line it does not understand, a module
//! without a map, or a position the map does not cover is passed through as it
//! came.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// How severe a log line is, as far as `wrangler dev`'s output tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

/// Classifies a stream of log lines. Wrangler tags its own messages
/// (`[ERROR]`, `✘`, `[WARNING]`, `▲`) and prints a thrown error as
/// `Error: …` followed by `    at …` frames, so a frame inherits the level of
/// the line it continues.
#[derive(Debug)]
pub struct Classifier {
    last: LogLevel,
}

impl Default for Classifier {
    fn default() -> Self {
        Classifier {
            last: LogLevel::Info,
        }
    }
}

impl Classifier {
    pub fn classify(&mut self, line: &str) -> LogLevel {
        let text = line.trim_start();
        let level = if text.starts_with("at ") {
            self.last
        } else if text.contains("[ERROR]")
            || text.starts_with('✘')
            || text.starts_with("Uncaught")
            || text.contains("Uncaught (in")
            || is_error_headline(text)
        {
            LogLevel::Error
        } else if text.contains("[WARNING]") || text.starts_with('▲') {
            LogLevel::Warn
        } else {
            LogLevel::Info
        };
        self.last = level;
        level
    }
}

/// `TypeError: x is not a function` — an uncaught error's first line: a
/// capitalised identifier ending `Error`, then a colon.
fn is_error_headline(text: &str) -> bool {
    let Some((name, _)) = text.split_once(':') else {
        return false;
    };
    name.ends_with("Error")
        && name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A decoded source-map v3 document. Only what a frame needs: the `sources`
/// and, per generated line, the segments that carry a source position.
#[derive(Debug, PartialEq, Eq)]
pub struct SourceMap {
    sources: Vec<String>,
    /// Per generated line (0-based), segments in column order.
    lines: Vec<Vec<Segment>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Segment {
    column: u32,
    source: u32,
    line: u32,
    source_column: u32,
}

/// A position in an original source: 1-based line and column, as editors and
/// stack frames count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Original {
    pub source: String,
    pub line: u32,
    pub column: u32,
}

impl SourceMap {
    /// Parse a v3 document; `None` for anything else.
    pub fn parse(json: &str) -> Option<SourceMap> {
        let doc: serde_json::Value = serde_json::from_str(json).ok()?;
        if doc.get("version")?.as_u64()? != 3 {
            return None;
        }
        let root = doc.get("sourceRoot").and_then(|r| r.as_str()).unwrap_or("");
        let sources = doc
            .get("sources")?
            .as_array()?
            .iter()
            .map(|s| {
                let s = s.as_str().unwrap_or("");
                if root.is_empty() || Path::new(s).is_absolute() {
                    s.to_string()
                } else {
                    format!("{}/{s}", root.trim_end_matches('/'))
                }
            })
            .collect();
        let lines = decode_mappings(doc.get("mappings")?.as_str()?)?;
        Some(SourceMap { sources, lines })
    }

    /// The original position of a generated one (1-based line and column): the
    /// last segment on that line at or before the column. A line the map has no
    /// segment for has no original; the emitter maps every generated line a
    /// statement spans, so that is generated glue.
    pub fn original(&self, line: u32, column: u32) -> Option<Original> {
        let segments = self.lines.get(line.checked_sub(1)? as usize)?;
        let column0 = column.saturating_sub(1);
        let seg = segments
            .iter()
            .take_while(|s| s.column <= column0)
            .last()
            .or_else(|| segments.first())?;
        Some(Original {
            source: self.sources.get(seg.source as usize)?.clone(),
            line: seg.line + 1,
            column: seg.source_column + 1,
        })
    }
}

fn decode_mappings(mappings: &str) -> Option<Vec<Vec<Segment>>> {
    let (mut source, mut line, mut source_column) = (0i64, 0i64, 0i64);
    let mut out = Vec::new();
    for generated_line in mappings.split(';') {
        let mut column = 0i64;
        let mut segments = Vec::new();
        for raw in generated_line.split(',').filter(|s| !s.is_empty()) {
            let fields = decode_vlq(raw)?;
            column += *fields.first()?;
            // One field is a generated-only position: nothing to map back to.
            if fields.len() < 4 {
                continue;
            }
            source += fields[1];
            line += fields[2];
            source_column += fields[3];
            segments.push(Segment {
                column: u32::try_from(column).ok()?,
                source: u32::try_from(source).ok()?,
                line: u32::try_from(line).ok()?,
                source_column: u32::try_from(source_column).ok()?,
            });
        }
        out.push(segments);
    }
    Some(out)
}

fn decode_vlq(segment: &str) -> Option<Vec<i64>> {
    const BASE64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut values = Vec::new();
    let (mut value, mut shift) = (0i64, 0u32);
    for byte in segment.bytes() {
        let digit = BASE64.iter().position(|&b| b == byte)? as i64;
        if shift > 40 {
            return None;
        }
        value |= (digit & 0x1f) << shift;
        if digit & 0x20 != 0 {
            shift += 5;
        } else {
            let negative = value & 1 == 1;
            let magnitude = value >> 1;
            values.push(if negative { -magnitude } else { magnitude });
            (value, shift) = (0, 0);
        }
    }
    (shift == 0).then_some(values)
}

/// One stack frame's location, split out of a line.
#[derive(Debug, PartialEq, Eq)]
struct Frame<'a> {
    /// The line up to the location.
    head: &'a str,
    path: &'a str,
    line: u32,
    column: u32,
    /// The line from the end of the location: the closing `)`, if any.
    tail: &'a str,
}

/// Split `    at fn (file:///x/y.ts:12:5)` / `    at /x/y.ts:12:5` into its
/// location. `None` for any line that is not a stack frame.
fn parse_frame(line: &str) -> Option<Frame<'_>> {
    let body = line.trim_start();
    let indent = line.len() - body.len();
    let rest = body.strip_prefix("at ")?;
    let (loc_start, loc_end) = if rest.ends_with(')') {
        let open = rest.rfind(" (")? + 2;
        (indent + 3 + open, line.len() - 1)
    } else {
        let skip = if rest.starts_with("async ") { 6 } else { 0 };
        (indent + 3 + skip, line.len())
    };
    let loc = line.get(loc_start..loc_end)?;
    let (rest, column) = loc.rsplit_once(':')?;
    let (path, ln) = rest.rsplit_once(':')?;
    Some(Frame {
        head: &line[..loc_start],
        path,
        line: ln.parse().ok()?,
        column: column.parse().ok()?,
        tail: &line[loc_end..],
    })
}

/// `line` without ANSI colour sequences (wrangler colours its output under
/// `FORCE_COLOR`): an event carries text, and the editor colours it itself.
pub fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for n in chars.by_ref() {
                if ('@'..='~').contains(&n) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A `file://` URL's path with its `%XX` escapes decoded (a space in the
/// project path arrives as `%20`); other text is unchanged.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `file:///c:/x/y.ts` and `file:///x/y.ts` to a plain path.
fn strip_file_scheme(path: &str) -> String {
    let Some(rest) = path.strip_prefix("file://") else {
        return path.to_string();
    };
    let decoded = percent_decode(rest);
    let rest = decoded.as_str();
    // `file:///c:/x` carries a drive letter; `file:///x` is rooted.
    let drive = rest.strip_prefix('/').filter(|r| {
        let b = r.as_bytes();
        b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
    });
    drive.unwrap_or(rest).to_string()
}

/// A loaded map and the mtime it was read at; `None` for a file that did not parse.
type CachedMap = (SystemTime, Option<std::sync::Arc<SourceMap>>);

/// Rewrites frames against the source maps under a build dir, loading each map
/// on first use and again when it changes: a rebuild rewrites them in place.
pub struct Rewriter {
    build_dir: PathBuf,
    cache: Mutex<HashMap<PathBuf, CachedMap>>,
    /// #5287: the project a deployed Worker was built from, when a run names it: a `.bynk` frame the
    /// runtime already mapped is relative to that Worker's own directory, and is given relative to
    /// the project instead.
    project: Option<PathBuf>,
}

impl Rewriter {
    pub fn new(build_dir: &Path) -> Rewriter {
        Rewriter {
            // Canonical, so a map is only ever read from inside it (see
            // `module_map`).
            build_dir: build_dir
                .canonicalize()
                .unwrap_or_else(|_| build_dir.to_path_buf()),
            cache: Mutex::new(HashMap::new()),
            project: None,
        }
    }

    /// A rewriter for a run over a project's deployed Workers (`bynk tail`): a relative `.bynk` frame
    /// is resolved against the directory the Worker was uploaded from and given relative to
    /// `project_root`.
    pub fn new_for_project(build_dir: &Path, project_root: &Path) -> Rewriter {
        Rewriter {
            project: Some(
                project_root
                    .canonicalize()
                    .unwrap_or_else(|_| project_root.to_path_buf()),
            ),
            ..Rewriter::new(build_dir)
        }
    }

    /// #5287: a `.bynk` path the runtime reported relative to the Worker's uploaded directory,
    /// `<project>/.bynk/deploy/workers/<worker>`, as a path relative to the project root. The
    /// segments are resolved against that directory, as the filesystem would: not stripped by
    /// counting. `None` when no project is named, the path is absolute or not a `.bynk` one, or it
    /// resolves to somewhere outside the project (the frame is then left as it was reported).
    fn project_relative(&self, worker: &str, path: &str) -> Option<String> {
        use std::path::Component;
        let root = self.project.as_ref()?;
        // Only a path that climbs out of the Worker's directory is one of the runtime's: a project
        // source is never inside it. One that does not (`src/a.bynk`, already the answer) is left,
        // so a frame is never rewritten twice.
        if !path.ends_with(".bynk") || !path.starts_with("../") {
            return None;
        }
        let mut resolved = root
            .join(".bynk")
            .join("deploy")
            .join("workers")
            .join(worker);
        for part in Path::new(path).components() {
            match part {
                Component::Normal(name) => resolved.push(name),
                Component::ParentDir => {
                    if !resolved.pop() {
                        return None;
                    }
                }
                Component::CurDir => {}
                Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        let inside = resolved.strip_prefix(root).ok()?;
        let parts: Vec<String> = inside
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        (!parts.is_empty()).then(|| parts.join("/"))
    }

    /// `line`, with its frame location (if it is a frame into generated code
    /// that has a map) replaced by the `.bynk` one. `worker` is the worker dir
    /// the line came from, to resolve a path wrangler printed relative to it.
    pub fn rewrite(&self, worker: &str, line: &str) -> String {
        // A colour-wrapped frame (`FORCE_COLOR`) is parsed uncoloured; if it
        // maps, the rewritten line is the uncoloured one.
        if line.contains('\x1b') {
            let plain = strip_ansi(line);
            let rewritten = self.rewrite(worker, &plain);
            return if rewritten == plain {
                line.to_string()
            } else {
                rewritten
            };
        }
        let Some(frame) = parse_frame(line) else {
            return line.to_string();
        };
        let Some(original) = self
            .module_map(worker, frame.path)
            .and_then(|m| m.original(frame.line, frame.column))
        else {
            // The runtime has already mapped a handler frame to its `.bynk` line (#5287).
            return match self.project_relative(worker, frame.path) {
                Some(path) => format!(
                    "{}{}:{}:{}{}",
                    frame.head, path, frame.line, frame.column, frame.tail
                ),
                None => line.to_string(),
            };
        };
        format!(
            "{}{}:{}:{}{}",
            frame.head, original.source, original.line, original.column, frame.tail
        )
    }

    /// The map for the generated module a frame names, if it has one.
    fn module_map(&self, worker: &str, path: &str) -> Option<std::sync::Arc<SourceMap>> {
        let path = strip_file_scheme(path);
        let map_name = format!("{path}.map");
        let candidates: Vec<PathBuf> = if Path::new(&path).is_absolute() {
            vec![PathBuf::from(&map_name)]
        } else {
            vec![
                self.build_dir.join("workers").join(worker).join(&map_name),
                self.build_dir.join(&map_name),
            ]
        };
        // Worker output is partly the program's own (`console.log` can print
        // anything shaped like a frame), so only maps under the build dir,
        // where the emitter writes them, are ever opened.
        let found = candidates
            .iter()
            .filter_map(|c| c.canonicalize().ok())
            .find(|c| c.starts_with(&self.build_dir) && c.is_file())?;
        self.load(&found)
    }

    fn load(&self, file: &Path) -> Option<std::sync::Arc<SourceMap>> {
        let mtime = std::fs::metadata(file).ok()?.modified().ok()?;
        let mut cache = self.cache.lock().ok()?;
        if let Some((seen, map)) = cache.get(file)
            && *seen == mtime
        {
            return map.clone();
        }
        let map = std::fs::read_to_string(file)
            .ok()
            .and_then(|text| SourceMap::parse(&text))
            .map(std::sync::Arc::new);
        cache.insert(file.to_path_buf(), (mtime, map.clone()));
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map for a four-line module whose lines 2 and 3 are `.bynk` lines 10
    /// and 11 (0-based 9 and 10), with a first column of 4 on line 3.
    const MAP: &str =
        r#"{"version":3,"file":"h.ts","sources":["/p/src/a.bynk"],"mappings":";AASA;IACA"}"#;

    #[test]
    fn decodes_vlq_with_signs_and_continuations() {
        assert_eq!(decode_vlq("A"), Some(vec![0]));
        assert_eq!(decode_vlq("C"), Some(vec![1]));
        assert_eq!(decode_vlq("D"), Some(vec![-1]));
        assert_eq!(decode_vlq("gB"), Some(vec![16]));
        assert_eq!(decode_vlq("AAMA"), Some(vec![0, 0, 6, 0]));
        // A continuation bit with nothing after it is malformed.
        assert_eq!(decode_vlq("g"), None);
        assert_eq!(decode_vlq("!"), None);
    }

    #[test]
    fn looks_up_a_generated_position() {
        let map = SourceMap::parse(MAP).unwrap();
        assert_eq!(
            map.original(2, 1),
            Some(Original {
                source: "/p/src/a.bynk".into(),
                line: 10,
                column: 1
            })
        );
        // Line 3's segment starts at column 5 (0-based 4): an earlier
        // column on the line still takes it, as does a later one.
        assert_eq!(map.original(3, 40).unwrap().line, 11);
        assert_eq!(map.original(3, 40).unwrap().column, 1);
        // No segment on line 1, and no line 9.
        assert_eq!(map.original(1, 1), None);
        assert_eq!(map.original(9, 1), None);
        assert_eq!(map.original(0, 1), None);
    }

    #[test]
    fn rejects_other_documents() {
        assert!(SourceMap::parse("not json").is_none());
        assert!(SourceMap::parse(r#"{"version":2,"sources":[],"mappings":""}"#).is_none());
        assert!(SourceMap::parse(r#"{"version":3,"sources":[],"mappings":"!!"}"#).is_none());
    }

    #[test]
    fn splits_frames_in_both_node_shapes() {
        let f = parse_frame("    at http_GET (file:///w/h.ts:57:11)").unwrap();
        assert_eq!((f.path, f.line, f.column), ("file:///w/h.ts", 57, 11));
        assert_eq!(f.head, "    at http_GET (");
        assert_eq!(f.tail, ")");
        let f = parse_frame("    at async /w/h.ts:3:9").unwrap();
        assert_eq!((f.path, f.line, f.column), ("/w/h.ts", 3, 9));
        assert_eq!(f.tail, "");
        // A Windows drive letter's colon is not a position.
        let f = parse_frame("  at f (C:\\w\\h.ts:1:2)").unwrap();
        assert_eq!(f.path, "C:\\w\\h.ts");
        assert!(parse_frame("GET / 200 OK (5ms)").is_none());
        assert!(parse_frame("    at native").is_none());
        assert!(parse_frame("    at f (<anonymous>)").is_none());
    }

    #[test]
    fn decodes_percent_escapes_in_a_file_url() {
        assert_eq!(
            strip_file_scheme("file:///Users/me/My%20Project/h.ts"),
            "/Users/me/My Project/h.ts"
        );
        assert_eq!(strip_file_scheme("file:///x/100%/h.ts"), "/x/100%/h.ts");
        assert_eq!(strip_file_scheme("file:///x/%e2%9c%98/h.ts"), "/x/✘/h.ts");
    }

    #[test]
    fn strips_colour() {
        assert_eq!(
            strip_ansi("\x1b[31m✘ [ERROR]\x1b[0m boom"),
            "✘ [ERROR] boom"
        );
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn rewrites_a_colour_wrapped_frame() {
        let build = project("colour");
        let rw = Rewriter::new(&build);
        assert_eq!(
            rw.rewrite("shop", "\x1b[90m    at handlers.ts:2:1\x1b[39m"),
            "    at /p/src/a.bynk:10:1"
        );
        // Unmapped, a coloured line keeps its colour.
        let other = "\x1b[90m    at elsewhere.js:2:1\x1b[39m";
        assert_eq!(rw.rewrite("shop", other), other);
        let _ = std::fs::remove_dir_all(&build);
    }

    #[test]
    fn rewrites_through_an_encoded_path_with_a_space() {
        let build = project("space dir");
        let rw = Rewriter::new(&build);
        let abs = build.join("workers/shop/handlers.ts");
        let url = format!("file://{}", abs.display()).replace(' ', "%20");
        assert_eq!(
            rw.rewrite("shop", &format!("    at f ({url}:3:1)")),
            "    at f (/p/src/a.bynk:11:1)"
        );
        let _ = std::fs::remove_dir_all(&build);
    }

    #[test]
    fn opens_no_map_outside_the_build_dir() {
        let build = project("confine");
        let outside =
            std::env::temp_dir().join(format!("bynk-logs-outside-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("x.ts.map"), MAP).unwrap();
        let rw = Rewriter::new(&build);
        for path in [
            outside.join("x.ts").display().to_string(),
            format!(
                "{}/../../{}/x.ts",
                build.join("workers/shop").display(),
                outside.file_name().unwrap().to_string_lossy()
            ),
        ] {
            let line = format!("    at {path}:2:1");
            assert_eq!(rw.rewrite("shop", &line), line, "{path}");
        }
        let _ = std::fs::remove_dir_all(&build);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn strips_the_file_scheme() {
        assert_eq!(strip_file_scheme("file:///w/h.ts"), "/w/h.ts");
        assert_eq!(strip_file_scheme("file:///c:/w/h.ts"), "c:/w/h.ts");
        assert_eq!(strip_file_scheme("/w/h.ts"), "/w/h.ts");
    }

    fn project(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bynk-logs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let worker = dir.join("workers").join("shop");
        std::fs::create_dir_all(&worker).unwrap();
        std::fs::write(worker.join("handlers.ts.map"), MAP).unwrap();
        dir
    }

    #[test]
    fn rewrites_an_absolute_and_a_relative_frame() {
        let build = project("rewrite");
        let rw = Rewriter::new(&build);
        let abs = build.join("workers/shop/handlers.ts");
        let line = format!("    at http_GET (file://{}:2:7)", abs.display());
        assert_eq!(
            rw.rewrite("shop", &line),
            "    at http_GET (/p/src/a.bynk:10:1)"
        );
        // Wrangler prints a path relative to the worker dir, too.
        assert_eq!(
            rw.rewrite("shop", "    at handlers.ts:3:1"),
            "    at /p/src/a.bynk:11:1"
        );
        let _ = std::fs::remove_dir_all(&build);
    }

    /// #5287: the runtime has already source-mapped a handler frame to its `.bynk` line, naming it
    /// relative to the directory the Worker was uploaded from: `<project>/.bynk/deploy/workers/<w>`.
    fn deployed_project(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("bynk-logs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let build = root.join(".bynk").join("tail").join("run-1-0");
        std::fs::create_dir_all(build.join("workers").join("api")).unwrap();
        std::fs::create_dir_all(root.join(".bynk/deploy/workers/api")).unwrap();
        (root, build)
    }

    #[test]
    fn a_relative_bynk_frame_is_given_relative_to_the_project_root() {
        let (root, build) = deployed_project("relative-bynk");
        let rw = Rewriter::new_for_project(&build, &root);
        assert_eq!(
            rw.rewrite(
                "api",
                "    at Object.http_GET_fault (../../../../src/faultprobe.bynk:15:3)"
            ),
            "    at Object.http_GET_fault (src/faultprobe.bynk:15:3)"
        );
        // A bare frame, with no function name, and a coloured one, map the same way.
        assert_eq!(
            rw.rewrite("api", "    at ../../../../src/a.bynk:2:9"),
            "    at src/a.bynk:2:9"
        );
        assert_eq!(
            rw.rewrite(
                "api",
                "\x1b[90m    at f (../../../../src/a.bynk:2:9)\x1b[39m"
            ),
            "    at f (src/a.bynk:2:9)"
        );
        // A path with its own `..` is resolved, not counted.
        assert_eq!(
            rw.rewrite("api", "    at f (../../../../src/x/../a.bynk:2:9)"),
            "    at f (src/a.bynk:2:9)"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_relative_bynk_frame_is_resolved_against_the_deployed_workers_directory() {
        let (root, build) = deployed_project("resolved-not-counted");
        let rw = Rewriter::new_for_project(&build, &root);
        // One level fewer, and the path is `.bynk/src/x.bynk`: where those segments really lead,
        // not `src/x.bynk` as stripping the leading `../` would give.
        assert_eq!(
            rw.rewrite("api", "    at f (../../../src/x.bynk:1:1)"),
            "    at f (.bynk/src/x.bynk:1:1)"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_relative_bynk_frame_that_leaves_the_project_is_left_as_it_was() {
        let (root, build) = deployed_project("leaves-project");
        let rw = Rewriter::new_for_project(&build, &root);
        // Five levels up is the project's parent: not a place `bynk tail` names.
        for line in [
            "    at f (../../../../../elsewhere/x.bynk:1:1)",
            "    at f (../../../../../../../../../../etc/x.bynk:1:1)",
        ] {
            assert_eq!(rw.rewrite("api", line), line);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn other_relative_frames_and_a_run_with_no_project_are_unchanged() {
        let (root, build) = deployed_project("unchanged");
        let rw = Rewriter::new_for_project(&build, &root);
        for line in [
            "    at fault (../../__bynk_runtime/errors.ts:123:13)",
            "    at f (/p/src/a.bynk:10:1)",
            "    at f (src/a.bynk:10:1)",
        ] {
            assert_eq!(rw.rewrite("api", line), line, "{line}");
        }
        // `bynk dev` builds in a directory of its own and names no project to resolve against.
        let line = "    at f (../../../../src/a.bynk:1:1)";
        assert_eq!(Rewriter::new(&build).rewrite("api", line), line);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn leaves_everything_else_alone() {
        let build = project("alone");
        let rw = Rewriter::new(&build);
        for line in [
            "GET / 200 OK (5ms)",
            "Error: boom",
            // No map for this module.
            "    at f (file:///elsewhere/runtime.js:5:5)",
            // A map, but no segment on that line.
            "    at handlers.ts:1:1",
            "    at handlers.ts:400:1",
            "",
        ] {
            assert_eq!(rw.rewrite("shop", line), line);
        }
        let _ = std::fs::remove_dir_all(&build);
    }

    #[test]
    fn reloads_a_map_that_changed() {
        let build = project("reload");
        let rw = Rewriter::new(&build);
        let map = build.join("workers/shop/handlers.ts.map");
        assert!(
            rw.rewrite("shop", "    at handlers.ts:2:1")
                .contains(":10:1")
        );
        // A rebuild rewrites the map (a later mtime, a different line).
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&map, MAP.replace(";AASA;", ";AAeA;")).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&map)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(
            rw.rewrite("shop", "    at handlers.ts:2:1")
                .contains(":16:1")
        );
        let _ = std::fs::remove_dir_all(&build);
    }

    #[test]
    fn classifies_levels_and_lets_frames_inherit() {
        let mut c = Classifier::default();
        assert_eq!(c.classify("GET / 200 OK (5ms)"), LogLevel::Info);
        assert_eq!(
            c.classify("✘ [ERROR] Uncaught (in response) Error: x"),
            LogLevel::Error
        );
        assert_eq!(c.classify("    at f (a.ts:1:1)"), LogLevel::Error);
        assert_eq!(c.classify("▲ [WARNING] heads up"), LogLevel::Warn);
        assert_eq!(c.classify("    at g (a.ts:1:1)"), LogLevel::Warn);
        assert_eq!(
            c.classify("TypeError: x is not a function"),
            LogLevel::Error
        );
        assert_eq!(c.classify("    at h (a.ts:1:1)"), LogLevel::Error);
        assert_eq!(c.classify("hello"), LogLevel::Info);
        // A frame with nothing before it is information.
        assert_eq!(
            Classifier::default().classify("    at h (a.ts:1:1)"),
            LogLevel::Info
        );
    }
}
