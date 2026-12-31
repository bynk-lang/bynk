//! Bynk's project model (#1113, P4.0): discovery, the unit dependency graph,
//! path resolution, cross-unit consistency checks, and the schema-registry
//! document's read/write halves.
//!
//! Extracted from `bynk-emit/src/project.rs` and its `project/` submodule
//! tree so `bynk-emit` becomes a *dependent* of this crate rather than owning
//! this code directly (`design/tracks/project-model.md` §3, §6 row P4.0).
//! `bynk-check`/`bynk-syntax`/grammar/AST/emitter language surface is
//! untouched — a crate-boundary and internal-representation move, not a
//! language change.
//!
//! What did **not** move (stays in `bynk-emit`, per the slice's own scope):
//! `schema_registry::reconcile` and its helpers (`bynk_check`-coupled via
//! `UnitTable`, pending P4.1's `bynk-check` entry point); `diagnostics::Mode`,
//! `ErrorSink`, `ProjectAnalysis`, `ProjectFailure`, `ContextSequenceInfo`,
//! `ContextBoundaryInfo` (facts about how the pipeline is driven/consumed,
//! not about the project itself); `symbols` (`UnitTable`, `bynk_check`-coupled
//! via `resolver::MethodTable`); `validate`/`tests_emit` (checking and test
//! codegen, not project modelling).
//!
//! The public surface below is enumerated by hand (R10.4-style) — no blanket
//! `pub use module::*`.

// The README's `rust` examples are compiled (and, unless marked `no_run`, run)
// as doctests, so they cannot rot (#1645). `cfg(doctest)` keeps this item out of
// every build and out of the docs.rs front page, which the `//!` docs above own.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

pub mod api_key_agents;
pub mod assets;
pub mod consistency;
pub mod containers;
pub mod contracts_lock;
pub mod dev_ack;
pub mod discovery;
pub mod email_deploy;
pub mod env_protocol;
pub mod envelope_types;
pub mod environment;
pub mod faults;
pub mod graph;
pub mod hyperdrive;
pub mod json;
pub mod lock;
pub mod manifest;
#[cfg(feature = "schema")]
pub mod manifest_schema;
pub mod observability;
pub mod packages;
pub mod parse_cache;
pub mod paths;
pub mod roots;
pub mod schema_registry;
pub mod session_agents;
pub mod snapshots;
pub mod tail_consumers;
pub mod trace_sample;
pub mod vars;
pub mod vectorize;
pub mod worker_groups;
pub mod worker_layout;
pub mod worker_moves;
pub mod worker_tuning;
pub mod workspace;
pub mod wrangler_keys;

mod diagnostics;

pub use consistency::{
    check_directory_kind_consistency, check_directory_name_consistency,
    check_group_kind_consistency, check_group_module_docs, check_path_name_alignment,
};
pub use diagnostics::{AttributedError, LabelFile};
pub use discovery::{
    ParsedFile, RecoveredSources, case_effective_tier, check_file_directory_conflicts,
    discover_bynk_files, discover_project_files, holds_bynk_source, is_project_boundary,
    nested_projects, parse_sources, parse_sources_recovering, read_adapter_binding,
    read_adapter_include, read_source, suite_effective_tier_is_system,
};
pub use graph::{
    detect_consumes_cycles, detect_dependency_cycles, detect_provider_dependency_cycles,
};
pub use json::json_string;
pub use manifest::{
    DependencySource, DependencySpec, PackageConfig, RegistryConfig, WorkspaceConfig,
    read_package_config,
};
pub use packages::{
    GraphProblem, Package, PackageGraph, PackageId, dependency_entry_span, dependency_trees,
    display_names, display_unit_name, manifest_text, resolve_graph, split_canonical,
};
pub use paths::{
    BuildConfig, CheckConfig, ClientConfig, ClientLayout, MANIFEST_MAP_TABLES, MANIFEST_TABLES,
    PG_SCHEMA_FILE, PROFILE_NAMES, ProfileConfig, ProjectPaths, ProjectPathsError, TestPostgres,
    TestTarget, UnstableConfig, WorkersConfig, check_manifest, check_manifest_str, commons_dir_for,
    duplicate_compatibility_flag_warning, is_multi_file_layout, is_unpinned_range, normalize_rel,
    read_check_config, read_test_postgres, read_unstable_config, renamed_unit_name,
    render_package_json, test_postgres_of, try_read_build_config, try_read_build_config_with,
    try_read_mutate_exclude, try_read_profiles, try_read_project_paths,
    try_read_project_paths_with, try_read_test_targets, try_read_unstable_config,
    try_read_unstable_config_with, try_read_workers_config, try_read_workers_config_with,
    ts_output_path, unit_path_matches, worker_dir_name, worker_file_source_path,
    worker_handlers_output_path, worker_handlers_source_path,
};
pub use roots::{Roots, SchemaLock, UnitKind};
pub use workspace::{
    ImplicitWorkspace, ImplicitWorkspaceError, Workspace, find_parent_workspace,
    implicit_workspace, is_workspace_root, load_workspace,
};
