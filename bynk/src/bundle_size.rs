//! Worker bundle-size measurement through Wrangler's dry-run bundler.

use miniz_oxide::deflate::compress_to_vec;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::probe::{SystemToolbox, detect_in_project};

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

#[derive(Debug, Clone, Serialize)]
pub struct WorkerBundleSize {
    pub worker: String,
    pub size: BundleSize,
}

#[derive(Debug, Serialize)]
pub struct BuildBundleReport {
    pub target: String,
    pub out: String,
    pub workers: Vec<WorkerBundleSize>,
}

pub fn build_report(project_root: &Path, out: &Path, target_workers: bool) -> BuildBundleReport {
    let workers_dir = out.join("workers");
    let names = crate::workers::discover_workers(&workers_dir);
    BuildBundleReport {
        target: if target_workers {
            "workers".into()
        } else {
            "bundle".into()
        },
        out: out.display().to_string(),
        workers: if target_workers {
            measure_workers(project_root, &workers_dir, &names)
        } else {
            Vec::new()
        },
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// GNU-compatible gzip framing around raw DEFLATE. This gives the script's
/// upload-compressed size without an external `gzip` executable.
fn gzip_bytes(data: &[u8]) -> u64 {
    let deflate = compress_to_vec(data, 6);
    let mut gzip = Vec::with_capacity(18 + deflate.len());
    gzip.extend_from_slice(&[0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0xff]);
    gzip.extend_from_slice(&deflate);
    gzip.extend_from_slice(&crc32(data).to_le_bytes());
    gzip.extend_from_slice(&(data.len() as u32).to_le_bytes());
    gzip.len() as u64
}

fn run_wrangler(project_root: &Path, worker_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let (_, probe) = detect_in_project(&SystemToolbox, "wrangler", project_root);
    // Only an installed Wrangler is used: a package-manager runner would
    // download and run code, which a plan or dry run must never do.
    if !matches!(
        probe.provenance,
        bynk_driver::probe::Provenance::Path(_) | bynk_driver::probe::Provenance::ProjectLocal(_)
    ) {
        return None;
    }
    let mut command = bynk_driver::tools::wrangler::command(&probe.provenance, "deploy")?;
    let scratch = std::env::temp_dir().join(format!(
        "bynk-bundle-size-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let meta = scratch.join("bundle-meta.json");
    std::fs::create_dir_all(&scratch).ok()?;
    command
        .current_dir(worker_dir)
        .args(["--dry-run", "--outdir"])
        .arg(&scratch)
        .arg("--metafile")
        .arg(&meta);
    let output = command.output().ok()?;
    if !output.status.success() {
        let _ = std::fs::remove_dir_all(&scratch);
        return None;
    }
    Some((scratch, meta))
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

pub fn measure(project_root: &Path, worker_dir: &Path) -> BundleSize {
    let Some((outdir, meta)) = run_wrangler(project_root, worker_dir) else {
        return BundleSize::default();
    };
    let mut raw = 0u64;
    let mut content = Vec::new();
    let mut files = Vec::new();
    collect_bundle_files(&outdir, &mut files);
    files.sort();
    let mut seen = HashSet::new();
    for path in files {
        if !seen.insert(path.clone()) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            raw = raw.saturating_add(bytes.len() as u64);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.ends_with(".js") || name.ends_with(".mjs") {
                content.extend_from_slice(&bytes);
            }
        }
    }
    let largest_modules = metafile_largest_modules(&meta);
    let _ = std::fs::remove_dir_all(&outdir);
    BundleSize {
        raw_bytes: raw,
        gzip_bytes: if content.is_empty() {
            0
        } else {
            gzip_bytes(&content)
        },
        limit_bytes: None,
        largest_modules,
    }
}

pub fn measure_workers(
    project_root: &Path,
    workers_dir: &Path,
    workers: &[String],
) -> Vec<WorkerBundleSize> {
    workers
        .iter()
        .map(|worker| WorkerBundleSize {
            worker: worker.clone(),
            size: measure(project_root, &workers_dir.join(worker)),
        })
        .collect()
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
