//! `bynk check --int-overflow` (#5572): list the multiplications that can leave the `Int` range.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use crate::project::int_overflow::IntOverflowSite;
use crate::project::unsafe_html::Form;

/// Check `target` (a project directory) and print the listing to stdout. The check's own
/// diagnostics are reported as `bynk check` reports them, on stderr, and fail the run; an entry in
/// the listing does not.
pub fn run(prog: &str, target: &Path, form: Form, environment: &str) -> ExitCode {
    crate::unsafe_html_cmd::list(prog, "--int-overflow", target, form, environment, |check| {
        render(&check.int_overflow_sites, &check.display_root, form)
    })
}

/// The listing in `form`.
fn render(sites: &[IntOverflowSite], display_root: &Path, form: Form) -> String {
    let at = |s: &IntOverflowSite| {
        let file = display_root.join(&s.file);
        format!("{}:{}:{}", file.display(), s.line, s.column)
    };
    match form {
        Form::Text => render_text(sites, at),
        Form::Short => sites
            .iter()
            .map(|s| format!("{}: int-overflow: {}\n", at(s), s.source))
            .collect(),
        Form::Json => {
            let rows: Vec<_> = sites
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "package": s.package,
                        "file": display_root.join(&s.file).display().to_string(),
                        "line": s.line,
                        "column": s.column,
                        "source": s.source,
                    })
                })
                .collect();
            let doc = serde_json::json!({ "int_overflow": rows });
            let mut out = serde_json::to_string_pretty(&doc).unwrap_or_default();
            out.push('\n');
            out
        }
    }
}

fn render_text(sites: &[IntOverflowSite], at: impl Fn(&IntOverflowSite) -> String) -> String {
    if sites.is_empty() {
        return "no multiplication in this build can pass the `Int` range, by its operands' types\n"
            .to_string();
    }
    let mut groups: BTreeMap<Option<&str>, Vec<&IntOverflowSite>> = BTreeMap::new();
    for s in sites {
        groups.entry(s.package.as_deref()).or_default().push(s);
    }
    let mut out = format!(
        "{} multiplication{} whose operands' types allow a result past ±(2^53 − 1), which faults\n",
        sites.len(),
        if sites.len() == 1 { "" } else { "s" }
    );
    for (package, group) in groups {
        out.push_str(&format!("\n{}\n", package.unwrap_or("this project")));
        for s in group {
            out.push_str(&format!("  {}: {}\n", at(s), s.source));
        }
    }
    out.push_str(
        "\nRefine an operand (`Int where InRange(0, 1000)`) to bound a product and take it off this list.\n\
         Sums are not listed: check any that add up a very large number of large values.\n",
    );
    out
}
