//! Queue-batch-handler track (#3882), slice 6 (#4840): the editor surfaces of `on batch`, over real
//! `diagnose_project` output: hover, completion, semantic tokens and signature help.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use bynk_lsp::hover;

const JOBS: &str = "context ops.jobs\n\
\n\
consumes bynk.cloudflare { Queued, BatchResult, Handle }\n\
\n\
type Job = { id: String, fail: Bool }\n\
\n\
service sweep from queue(\"jobs\") {\n\
\tdelivery { deadLetter: None }\n\
\n\
\ton batch(items: List[Queued[Job]]) -> Effect[BatchResult] by Producer {\n\
\t\tBatchResult { retry: items.filter((i) => i.message.fail).map((i) => i.handle) }\n\
\t}\n\
}\n\
\n\
service single from queue(\"single\") {\n\
\tdelivery { deadLetter: None }\n\
\n\
\ton message(job: Job) -> Effect[QueueResult] by Producer {\n\
\t\tAck\n\
\t}\n\
}\n";

const SUITE: &str = "suite ops.jobs {\n\
\tconsumes bynk.cloudflare { BatchOutcome }\n\
\n\
\tcase \"a batch\" {\n\
\t\tlet r <- sweep.batch([Job { id: \"a\", fail: true }])\n\
\t\texpect r.retried == [0]\n\
\t}\n\
}\n";

struct Fixture {
    top: PathBuf,
    result: bynk_ide::ProjectDiagnostics,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.top);
    }
}

fn fixture(tag: &str) -> Fixture {
    let top =
        std::env::temp_dir().join(format!("bynk_lsp_queue_batch_{}_{tag}", std::process::id()));
    let root = top.join("src");
    fs::create_dir_all(root.join("ops")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("ops").join("jobs.bynk"), JOBS).unwrap();
    fs::write(root.join("tests").join("jobs.test.bynk"), SUITE).unwrap();
    fs::write(
        root.join("bynk.toml"),
        "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let result = bynk_ide::diagnose_project(&root, &sources);
    Fixture { top, result }
}

fn hover_in(f: &Fixture, file: &str, text: &str, offset: usize) -> Option<String> {
    let r = &f.result;
    let rel: PathBuf = r
        .locals
        .keys()
        .find(|p| p.ends_with(file))
        .cloned()
        .unwrap_or_else(|| PathBuf::from(file));
    let snapshots: HashMap<PathBuf, String> = r
        .files
        .iter()
        .map(|x| (x.source_path.clone(), x.text.clone()))
        .collect();
    let root = f.top.join("src");
    hover::hover_content(&hover::HoverInput {
        analysis: Some(hover::HoverAnalysis {
            index: &r.index,
            snapshots: &snapshots,
            locals: &r.locals,
            expr_types: &r.expr_types,
            tys: &r.ty_intern,
            rel: &rel,
            offset,
            capability_paths: &r.capability_paths,
            project_root: &root,
            doc_scope: &r.doc_scope,
            boundary_info: &r.boundary_info,
            context_count: bynk_ide::wire_contract::real_context_count(
                &r.boundary_info,
                &r.unit_sources,
            ),
            analytics: &r.analytics,
        }),
        doc: Some((text, offset)),
        path: None,
        files: Some(&snapshots),
    })
}

fn at(text: &str, needle: &str, within: usize) -> usize {
    text.find(needle).expect("needle in text") + within
}

/// Every word of the `on batch` surface hovers, through the whole hover dispatch.
#[test]
fn the_batch_surface_hovers() {
    let f = fixture("hover");
    let hover = |file: &str, text: &str, needle: &str, within: usize| {
        hover_in(&f, file, text, at(text, needle, within))
            .unwrap_or_else(|| panic!("no hover on `{needle}`"))
    };
    // The handler form, from the keyword (and not the wire contract a request would be).
    let batch = hover("jobs.bynk", JOBS, "batch(items", 1);
    assert!(
        batch.contains("whole batch") && batch.contains("batchSize"),
        "{batch}"
    );
    assert!(!batch.contains("Wire contract"), "{batch}");
    // The prelude types, in the consumes list and in the handler's signature.
    for (needle, expect) in [
        ("Queued, Batch", "One message of a queue consumer's batch"),
        ("BatchResult, Handle", "What an `on batch` handler returns"),
        ("Handle }", "Names one message of one batch"),
        ("Queued[Job]", "One message of a queue consumer's batch"),
        ("BatchResult { retry", "What an `on batch` handler returns"),
    ] {
        let md = hover("jobs.bynk", JOBS, needle, 1);
        assert!(md.contains(expect), "{needle}: {md}");
    }
    // The `retry` field and an element's fields.
    assert!(hover("jobs.bynk", JOBS, "retry:", 1).contains("retry: List[Handle]"));
    assert!(hover("jobs.bynk", JOBS, "i.handle", 3).contains("handle: Handle"));
    assert!(hover("jobs.bynk", JOBS, "i.message", 3).contains("message: T"));
    // The test address and its outcome, from the case that uses them.
    let address = hover("jobs.test.bynk", SUITE, "sweep.batch", 7);
    assert!(
        address.contains("BatchOutcome") && address.contains("deliveries"),
        "{address}"
    );
    let retried = hover("jobs.test.bynk", SUITE, "r.retried", 3);
    assert!(retried.contains("retried: List[Int]"), "{retried}");
    let outcome = hover("jobs.test.bynk", SUITE, "BatchOutcome }", 1);
    assert!(outcome.contains("a test's `svc.batch"), "{outcome}");
}
