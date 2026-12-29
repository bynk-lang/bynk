//! What an adapter binding imports by a relative path, and whether the build will have
//! a module there (#5481). A binding is copied into the output as one module and
//! nothing beside it is, so an import of a sibling would only fail later, in `tsc`.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use oxc::allocator::Allocator;
use oxc::parser::{ParseOptions, Parser};
use oxc::span::{SourceType, Span};

/// One relative import of a binding: the specifier as written and its 1-based line.
pub(crate) struct RelativeImport {
    pub specifier: String,
    pub line: usize,
}

/// Every `import`, `import type`, `export … from` and literal `import("…")` in `source`
/// whose specifier is relative, in source order. A module that does not parse yields what
/// the parser could read; `tsc` reports the syntax error.
pub(crate) fn relative_imports(source: &str) -> Vec<RelativeImport> {
    let allocator = Allocator::default();
    let options = ParseOptions {
        // Off by default since oxc 0.164, and without it there is no record to read.
        build_module_record: true,
        ..ParseOptions::default()
    };
    let parsed = Parser::new(&allocator, source, SourceType::ts())
        .with_options(options)
        .parse();
    let Some(record) = &parsed.module_record else {
        return Vec::new();
    };
    let text = |span: Span| source.get(span.start as usize..span.end as usize);
    let requested = record
        .requested_modules
        .values()
        .flat_map(|uses| uses.iter().map(|u| u.span));
    let dynamic = record.dynamic_imports.iter().map(|d| d.module_request);
    let mut spans: Vec<Span> = requested.chain(dynamic).collect();
    spans.sort_by_key(|s| s.start);
    spans
        .into_iter()
        .filter_map(|span| {
            // The span covers the quotes; a computed `import(x)` has none.
            let quoted = text(span)?;
            let quote = quoted.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let specifier = quoted.strip_prefix(quote)?.strip_suffix(quote)?;
            (specifier.starts_with("./") || specifier.starts_with("../")).then(|| RelativeImport {
                specifier: specifier.to_string(),
                line: source[..span.start as usize].matches('\n').count() + 1,
            })
        })
        .collect()
}

/// Whether `specifier`, written in the binding emitted at `binding`, names one of the
/// `emitted` modules (output paths without `.ts`) or the runtime.
pub(crate) fn resolves(specifier: &str, binding: &Path, emitted: &HashSet<PathBuf>) -> bool {
    // The runtime is rewritten per module at any depth, and its modules are a directory.
    if matches!(
        specifier.rsplit('/').next(),
        Some("runtime.js" | "runtime.ts")
    ) || specifier.split('/').any(|part| part == "__bynk_runtime")
    {
        return true;
    }
    let stem = specifier
        .strip_suffix(".js")
        .or_else(|| specifier.strip_suffix(".ts"))
        .unwrap_or(specifier);
    let mut target = binding.parent().map(Path::to_path_buf).unwrap_or_default();
    for part in Path::new(stem).components() {
        match part {
            Component::Normal(name) => target.push(name),
            // Climbing above the output root reaches nothing the build wrote.
            Component::ParentDir if !target.pop() => return false,
            _ => {}
        }
    }
    emitted.contains(&target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn specifiers(source: &str) -> Vec<(String, usize)> {
        relative_imports(source)
            .into_iter()
            .map(|i| (i.specifier, i.line))
            .collect()
    }

    #[test]
    fn every_import_form_is_read_and_text_that_only_looks_like_one_is_not() {
        let source = "import { a } from \"./a.js\";\n\
                      import type { B } from '../b.js';\n\
                      export { c } from \"./c.js\";\n\
                      export * from \"./d.js\";\n\
                      import \"./e.js\";\n\
                      const f = await import(\"./f.js\");\n\
                      // import x from \"./comment.js\";\n\
                      const s = 'import y from \"./string.js\"';\n\
                      import { z } from \"zod\";\n";
        let read = specifiers(source);
        let expected = ["./a.js", "../b.js", "./c.js", "./d.js", "./e.js", "./f.js"];
        assert_eq!(read.len(), expected.len(), "{read:?}");
        for (i, spec) in expected.iter().enumerate() {
            assert_eq!(read[i], (spec.to_string(), i + 1));
        }
    }

    #[test]
    fn a_specifier_resolves_from_the_bindings_own_directory() {
        let emitted: HashSet<PathBuf> = ["bynk", "acme/jsonld/jsonld", "acme/jsonld/adder.wasm"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let nested = Path::new("acme/jsonld/jsonld.binding.ts");
        for ok in [
            "./jsonld.js",
            "../../bynk.js",
            "./adder.wasm.js",
            "./runtime.js",
            "../../runtime.js",
            "../../__bynk_runtime/result.js",
        ] {
            assert!(resolves(ok, nested, &emitted), "{ok}");
        }
        for bad in ["./data.js", "./bynk.js", "./data.json", "../../../bynk.js"] {
            assert!(!resolves(bad, nested, &emitted), "{bad}");
        }
    }
}
