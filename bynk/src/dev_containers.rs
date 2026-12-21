//! #3477 (slice C3): `bynk dev` and containers.
//!
//! A `Container` runs under Docker on the developer's machine, started by
//! `wrangler dev` when the Worker first asks, so there is no remote call, no
//! `[dev] <kind> = "allow"` acknowledgement and no cost warning of the kind the
//! remote-only bindings print. What `bynk dev` adds:
//!
//! - **`--remote` is refused** for a Worker that has a container: remote
//!   bindings are not documented for containers, so it would be a guess.
//! - **No floor of its own.** The `durable_object` scheduling policy needs
//!   wrangler 4.136.0, and the general floor ([`bynk_emit::WRANGLER_MIN`]) is past
//!   it, so a container Worker needs nothing further.
//! - **Docker.** With a running Docker daemon the container runs for real, and
//!   the first start builds the image, which can take minutes, so a note says
//!   which container is building. Without one, `bynk dev` warns once, naming the
//!   containers, and starts the affected Workers with containers off
//!   (`wrangler dev --enable-containers=false`, which Wrangler 4.136.0 applies to
//!   the `durable_object` policy: `ctx.container` is then absent) and
//!   [`bynk_emit::CONTAINERS_UNAVAILABLE_VAR`] set, so a call to a container
//!   faults with a message that names Docker, rather than failing as an
//!   inscrutable start. Nothing else about the session changes.

use bynk_driver::colour;
use std::collections::BTreeMap;

use crate::probe::Toolbox;

/// The served Workers that have a container, by worker directory, each with its
/// containers' capability names (`Renderer`), from the build's binding model.
pub(crate) type Containers = BTreeMap<String, Vec<String>>;

/// The capability names of the containers `worker` (a Worker directory)
/// declares, from the build's binding model, sorted.
fn capabilities_of(model: &bynk_emit::emit_model::WorkersBuild, worker: &str) -> Vec<String> {
    use bynk_check::worker_bindings::BindingSource;
    let mut names: Vec<String> = model
        .bindings
        .of_worker(worker)
        .iter()
        .filter_map(|binding| {
            if let BindingSource::ContainerInstance { capability, .. } = &binding.source {
                Some(capability.clone())
            } else {
                None
            }
        })
        .collect();
    names.sort();
    names
}

/// The served Workers that declare a container.
pub(crate) fn served_containers(
    model: &bynk_emit::emit_model::WorkersBuild,
    serving: &[String],
) -> Containers {
    serving
        .iter()
        .filter_map(|worker| {
            let names = capabilities_of(model, worker);
            (!names.is_empty()).then(|| (worker.clone(), names))
        })
        .collect()
}

/// `... \`Renderer\` of \`shop-render\`, \`Thumbs\` of \`shop-render\``.
fn describe(containers: &Containers) -> String {
    containers
        .iter()
        .flat_map(|(worker, names)| {
            names
                .iter()
                .map(move |name| format!("`{name}` of `{worker}`"))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The refusal `--remote` gets when a served Worker has a container: remote
/// bindings are not documented for containers, so Bynk does not guess. `None`
/// without `--remote` or without a container.
pub(crate) fn remote_refusal(containers: &Containers, remote: bool) -> Option<String> {
    (remote && !containers.is_empty()).then(|| {
        format!(
            "bynk: error: `--remote` is not supported for a Worker with a container ({}): remote bindings are not documented for containers, and `bynk dev` runs them under Docker on this machine. Run `bynk dev` without `--remote`.",
            describe(containers)
        )
    })
}

/// Whether Docker is there to run a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Docker {
    Running,
    /// The CLI is installed but no daemon answers.
    Stopped,
    /// There is no `docker` on the `PATH` (or at `WRANGLER_DOCKER_BIN`).
    Missing,
}

/// Look for Docker the way `bynk doctor` does.
pub(crate) fn docker(tb: &dyn Toolbox) -> Docker {
    let bin = crate::deploy::containers::docker_binary(
        std::env::var("WRANGLER_DOCKER_BIN").ok().as_deref(),
    );
    match crate::deploy::containers::resolve_docker(tb, &bin) {
        None => Docker::Missing,
        Some(path) if tb.docker_daemon_running(&path) => Docker::Running,
        Some(_) => Docker::Stopped,
    }
}

/// The one warning a session prints when containers are off: which containers,
/// why, what a call to one does, and how to get them back. `None` when Docker is
/// running or nothing is served that needs it.
pub(crate) fn docker_warning(docker: Docker, containers: &Containers) -> Option<String> {
    if containers.is_empty() {
        return None;
    }
    let why = match docker {
        Docker::Running => return None,
        Docker::Stopped => "no Docker daemon is running",
        Docker::Missing => "`docker` is not installed",
    };
    Some(format!(
        "bynk dev: warning: {why}, so the containers {} will not start: those Workers run with containers off, and a call to one faults, naming Docker. Start Docker and restart `bynk dev` to run them.",
        describe(containers)
    ))
}

/// The note a session prints when Docker is running: the first start builds each
/// container's image, which takes a while, and rebuilding when a Dockerfile
/// changes is Wrangler's behaviour, not Bynk's.
pub(crate) fn building_note(containers: &Containers) -> Option<String> {
    (!containers.is_empty()).then(|| {
        format!(
            "bynk dev: the containers {} run under Docker. The first start builds each image, which can take minutes; Wrangler decides when a changed Dockerfile is built again.",
            describe(containers)
        )
    })
}

/// What `bynk dev` does about containers once wrangler is resolved: look for
/// Docker. `true` when containers are off for this session (the one warning is
/// printed here), `false` when they will run (the build note is printed).
pub(crate) fn session(tb: &dyn Toolbox, containers: &Containers) -> bool {
    let state = docker(tb);
    if let Some(warning) = docker_warning(state, containers) {
        colour::eprintln(&warning);
    } else if let Some(note) = building_note(containers) {
        colour::eprintln(&note);
    }
    state != Docker::Running && !containers.is_empty()
}

/// The served Workers' containers, or `None` after printing why not: `--remote`
/// with a container is refused ([`remote_refusal`]).
pub(crate) fn for_session(
    model: &bynk_emit::emit_model::WorkersBuild,
    serving: &[crate::dev::Serving],
    wrangler_args: &[String],
) -> Option<Containers> {
    let names: Vec<String> = serving.iter().map(|s| s.worker.clone()).collect();
    let containers = served_containers(model, &names);
    let remote = crate::dev::is_remote(wrangler_args);
    if let Some(refusal) = remote_refusal(&containers, remote) {
        colour::eprintln(&refusal);
        return None;
    }
    Some(containers)
}

/// [`off_args`] for `worker` when containers are off and it has one; none
/// otherwise.
pub(crate) fn off_args_for(off: bool, containers: &Containers, worker: &str) -> Vec<String> {
    if off && containers.contains_key(worker) {
        off_args()
    } else {
        Vec::new()
    }
}

/// The `wrangler dev` arguments for a Worker whose containers are off: the flag
/// that makes wrangler start without Docker, and the variable the generated class
/// reads to fault naming Docker.
pub(crate) fn off_args() -> Vec<String> {
    vec![
        "--enable-containers=false".to_string(),
        "--var".to_string(),
        format!("{}:docker", bynk_emit::CONTAINERS_UNAVAILABLE_VAR),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::path::PathBuf;

    fn containers() -> Containers {
        BTreeMap::from([(
            "shop-render".to_string(),
            vec!["Renderer".to_string(), "Thumbs".to_string()],
        )])
    }

    struct NoDocker;

    impl Toolbox for NoDocker {
        fn on_path(&self, _: &str) -> Option<PathBuf> {
            None
        }
        fn in_dir(&self, _: &Path, _: &str) -> Option<PathBuf> {
            None
        }
        fn version(&self, _: &Path) -> Option<crate::probe::Version> {
            None
        }
        fn npx_available(&self) -> bool {
            false
        }
    }

    #[test]
    fn a_session_without_docker_turns_containers_off_for_the_container_worker_only() {
        let with = containers();
        assert!(session(&NoDocker, &with));
        assert!(!off_args_for(true, &with, "shop-render").is_empty());
        assert!(off_args_for(true, &with, "shop-other").is_empty());
        assert!(!session(&NoDocker, &Containers::new()));
    }

    #[test]
    fn remote_is_recognised_in_its_alias_forms() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for yes in ["--remote", "-r", "--remote=true"] {
            assert!(crate::dev::is_remote(&args(&[yes])), "{yes}");
        }
        assert!(!crate::dev::is_remote(&args(&[
            "--port=1",
            "--remote=false"
        ])));
    }

    #[test]
    fn remote_is_refused_only_with_a_container() {
        let refusal = remote_refusal(&containers(), true).unwrap();
        assert!(refusal.contains("`--remote`") && refusal.contains("`Renderer` of `shop-render`"));
        assert_eq!(remote_refusal(&containers(), false), None);
        assert_eq!(remote_refusal(&Containers::new(), true), None);
    }

    #[test]
    fn docker_is_warned_about_once_and_only_when_it_is_needed() {
        let missing = docker_warning(Docker::Missing, &containers()).unwrap();
        assert!(missing.contains("`docker` is not installed"), "{missing}");
        assert!(missing.contains("`Thumbs` of `shop-render`"), "{missing}");
        assert!(missing.contains("naming Docker"), "{missing}");
        let stopped = docker_warning(Docker::Stopped, &containers()).unwrap();
        assert!(stopped.contains("no Docker daemon is running"), "{stopped}");
        assert_eq!(docker_warning(Docker::Running, &containers()), None);
        assert_eq!(docker_warning(Docker::Missing, &Containers::new()), None);
        // No price, allowance or remote-call wording: containers run locally.
        assert!(!missing.contains('$') && !missing.to_lowercase().contains("billed"));
    }

    #[test]
    fn a_running_docker_notes_the_first_build() {
        let note = building_note(&containers()).unwrap();
        assert!(note.contains("can take minutes"), "{note}");
        assert_eq!(building_note(&Containers::new()), None);
    }

    #[test]
    fn containers_off_is_a_flag_and_a_variable() {
        let args = off_args();
        assert_eq!(args[0], "--enable-containers=false");
        assert_eq!(args[1], "--var");
        assert_eq!(args[2], "BYNK_CONTAINERS_UNAVAILABLE:docker");
    }

    #[test]
    fn the_model_names_the_containers_a_worker_declares() {
        use bynk_check::worker_bindings::{BindingSource, WorkerBinding};
        let container = |capability: &str| WorkerBinding {
            name: format!("CONTAINER_{}", capability.to_uppercase()),
            source: BindingSource::ContainerInstance {
                capability: capability.to_string(),
                class_name: format!("__Container_{capability}"),
                build: "c".to_string(),
                root_from_worker: String::new(),
                port: 8080,
                sleep_after: None,
                instance_type: None,
                forward: Vec::new(),
            },
        };
        let model = bynk_emit::emit_model::WorkersBuild {
            bindings: bynk_emit::emitter::WorkerBindings::of_workers(BTreeMap::from([
                (
                    "shop-render".to_string(),
                    vec![container("Thumbs"), container("Renderer")],
                ),
                ("shop-plain".to_string(), Vec::new()),
            ])),
            layout: bynk_project::worker_layout::WorkerLayout::identity(),
        };
        let found = served_containers(
            &model,
            &[
                "shop-render".to_string(),
                "shop-plain".to_string(),
                "absent".to_string(),
            ],
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found["shop-render"], ["Renderer", "Thumbs"]);
    }
}
