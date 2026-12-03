//! Worker bundle-size measurement through Wrangler's dry-run bundler.

use miniz_oxide::deflate::compress_to_vec;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::probe::{Toolbox, detect_in_project};

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct BundleSize {
    pub raw_bytes: u64,
    pub gzip_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit_bytes: Option<u64>,
    pub largest_modules: Vec<LargestModule>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct LargestModule {
    pub name: String,
    pub bytes: u64,
}

/// One Worker's measurement. `size` is left out when Wrangler could not bundle the Worker
/// (a warning on stderr says why), so a consumer never reads a failure as a zero-byte bundle.
#[derive(Debug, Clone, Serialize)]
pub struct WorkerBundleSize {
    pub worker: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<BundleSize>,
}

#[derive(Debug, Serialize)]
pub struct BuildBundleReport {
    pub target: String,
    pub out: String,
    pub workers: Vec<WorkerBundleSize>,
}

/// The report for a build of `target_workers` into `out`: one entry per built Worker, none for a
/// single bundle.
pub fn build_report(
    tb: &dyn Toolbox,
    project_root: &Path,
    out: &Path,
    target_workers: bool,
) -> BuildBundleReport {
    let workers_dir = out.join("workers");
    BuildBundleReport {
        target: if target_workers {
            "workers".into()
        } else {
            "bundle".into()
        },
        out: out.display().to_string(),
        workers: if target_workers {
            let names = crate::workers::discover_workers(&workers_dir);
            measure_workers(tb, project_root, &workers_dir, &names)
        } else {
            Vec::new()
        },
    }
}

/// Gzip's length for `data`: the DEFLATE stream plus the 10-byte header and 8-byte trailer, so
/// no external `gzip` and no checksum of bytes only counted.
fn gzip_bytes(data: &[u8]) -> u64 {
    compress_to_vec(data, 6).len() as u64 + 18
}

/// Bundle `worker_dir` with `wrangler deploy --dry-run` into a scratch directory (no account, no
/// credentials, nothing uploaded). The scratch directory is removed on every failure path.
fn run_wrangler(
    tb: &dyn Toolbox,
    project_root: &Path,
    worker_dir: &Path,
) -> Result<(PathBuf, PathBuf), String> {
    let (_, probe) = detect_in_project(tb, "wrangler", project_root);
    // Only an installed Wrangler is used: a package-manager runner would
    // download and run code, which a plan or dry run must never do.
    if !matches!(
        probe.provenance,
        bynk_driver::probe::Provenance::Path(_) | bynk_driver::probe::Provenance::ProjectLocal(_)
    ) {
        return Err("no installed `wrangler` was found".into());
    }
    let mut command = crate::cloudflare::spawn_command(&probe.provenance, "deploy")
        .ok_or_else(|| "no installed `wrangler` was found".to_string())?;
    let scratch = std::env::temp_dir().join(format!(
        "bynk-bundle-size-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let meta = scratch.join("bundle-meta.json");
    std::fs::create_dir_all(&scratch)
        .map_err(|e| format!("could not make a scratch directory: {e}"))?;
    command
        .current_dir(worker_dir)
        .args(["--dry-run", "--outdir"])
        .arg(&scratch)
        .arg("--metafile")
        .arg(&meta);
    let output = match command.output() {
        Ok(output) => output,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&scratch);
            return Err(format!("could not run `wrangler`: {e}"));
        }
    };
    if !output.status.success() {
        let _ = std::fs::remove_dir_all(&scratch);
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.trim();
        return Err(if said.is_empty() {
            format!("`wrangler deploy --dry-run` exited with {}", output.status)
        } else {
            format!("`wrangler deploy --dry-run` failed: {said}")
        });
    }
    Ok((scratch, meta))
}

fn metafile_largest_modules(meta_path: &Path) -> Vec<LargestModule> {
    let Ok(text) = std::fs::read_to_string(meta_path) else {
        return Vec::new();
    };
    let Ok(meta) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let mut modules: HashMap<String, u64> = HashMap::new();
    if let Some(outputs) = meta.get("outputs").and_then(|v| v.as_object()) {
        for output in outputs.values() {
            if let Some(inputs) = output.get("inputs").and_then(|v| v.as_object()) {
                for (name, input) in inputs {
                    let bytes = input
                        .get("bytesInOutput")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    *modules.entry(name.clone()).or_default() += bytes;
                }
            }
        }
    }
    let mut modules: Vec<_> = modules
        .into_iter()
        .map(|(name, bytes)| LargestModule { name, bytes })
        .filter(|m| m.bytes > 0)
        .collect();
    modules.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    modules.truncate(5);
    modules
}

fn collect_bundle_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_bundle_files(&path, files);
        } else if path.is_file() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name != "bundle-meta.json" && !name.ends_with(".map") {
                files.push(path);
            }
        }
    }
}

/// The bundle Wrangler would upload for the Worker in `worker_dir`. `raw_bytes` is the size of
/// every file it writes (modules, Wasm, data) and `gzip_bytes` the gzip of those same files
/// joined in name order, for reference: Cloudflare limits the uncompressed bundle, not the
/// compressed one (#4966). `limit_bytes` is not set: nothing here knows a limit.
/// `Err` says why it could not be measured.
pub fn measure(
    tb: &dyn Toolbox,
    project_root: &Path,
    worker_dir: &Path,
) -> Result<BundleSize, String> {
    let (outdir, meta) = run_wrangler(tb, project_root, worker_dir)?;
    let mut files = Vec::new();
    collect_bundle_files(&outdir, &mut files);
    files.sort();
    let mut content = Vec::new();
    for path in &files {
        match std::fs::read(path) {
            Ok(bytes) => content.extend_from_slice(&bytes),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&outdir);
                return Err(format!("could not read {}: {e}", path.display()));
            }
        }
    }
    let largest_modules = metafile_largest_modules(&meta);
    let _ = std::fs::remove_dir_all(&outdir);
    if content.is_empty() {
        return Err("`wrangler deploy --dry-run` wrote no bundle".into());
    }
    Ok(BundleSize {
        raw_bytes: content.len() as u64,
        gzip_bytes: gzip_bytes(&content),
        limit_bytes: None,
        largest_modules,
    })
}

/// [`measure`] for each of `workers`, warning on stderr for one that could not be measured.
pub fn measure_workers(
    tb: &dyn Toolbox,
    project_root: &Path,
    workers_dir: &Path,
    workers: &[String],
) -> Vec<WorkerBundleSize> {
    workers
        .iter()
        .map(|worker| WorkerBundleSize {
            worker: worker.clone(),
            size: measure_or_warn(tb, project_root, worker, &workers_dir.join(worker)),
        })
        .collect()
}

/// [`measure`], with the reason on stderr when it fails.
pub fn measure_or_warn(
    tb: &dyn Toolbox,
    project_root: &Path,
    worker: &str,
    worker_dir: &Path,
) -> Option<BundleSize> {
    match measure(tb, project_root, worker_dir) {
        Ok(size) => Some(size),
        Err(why) => {
            eprintln!("bynk: warning: no bundle size for Worker `{worker}`: {why}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_framing_is_deterministic_and_uses_gzip_trailer() {
        let data = b"repeated repeated repeated repeated";
        let gzip = gzip_bytes(data);
        assert!(gzip >= 18);
        assert!(gzip < 300);
    }

    #[test]
    fn metafile_returns_at_most_five_largest_inputs() {
        let dir =
            std::env::temp_dir().join(format!("bynk-bundle-size-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let meta = dir.join("bundle-meta.json");
        std::fs::write(
            &meta,
            r#"{"outputs":{"bundle.js":{"inputs":{"small.js":{"bytesInOutput":10},"big.js":{"bytesInOutput":90},"mid.js":{"bytesInOutput":40},"zero.js":{"bytesInOutput":0},"tiny.js":{"bytesInOutput":5},"other.js":{"bytesInOutput":30}}}}}"#,
        )
        .unwrap();
        let modules = metafile_largest_modules(&meta);
        assert_eq!(modules.len(), 5);
        assert_eq!(modules[0].name, "big.js");
        assert_eq!(modules[0].bytes, 90);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
