//! Where each context's generated files go under a Workers build (#3562, G2b).
//!
//! A context is one Worker, and its files go under `workers/<dir>/`, `<dir>`
//! being the dashed context name. A `[deploy.workers.<key>]` group puts several
//! contexts in one Worker, so they share one directory, `workers/<key>/`, and
//! each member's own files carry a prefix (`<member>.handlers.ts`) so two
//! members never write the same file. The files that belong to the Worker as a
//! whole (`index.ts`, `wrangler.toml`) take no prefix.
//!
//! [`WorkerLayout::identity`] is the layout of a project with no group: every
//! context in a directory of its own, every file under its usual name.

use crate::paths::worker_dir_name;
use crate::worker_groups::WorkerGroups;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A context's place in a Worker: the Worker's directory, and the prefix its
/// own files take when other contexts share the directory.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    dir: String,
    /// `Some` when the context is a member of a group: its file prefix.
    prefix: Option<String>,
    /// The Worker's name on Cloudflare: the group's `name`, else its key; a
    /// context's own Worker is named by its dashed name.
    script: String,
}

/// Where each context's generated files go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkerLayout {
    /// The contexts that are members of a group; every other context is
    /// [`Self::place`]d by its dashed name.
    members: BTreeMap<String, Place>,
    /// Each group's members in the order its `contexts` list gives them, by the
    /// group's directory: the order the group's entry tries them in.
    order: BTreeMap<String, Vec<String>>,
    /// #4127: each group's own Workers Logs settings, by the group's directory.
    observability: BTreeMap<String, crate::observability::ObservabilityOverride>,
    /// #4128: each group's own CPU limit and placement, by the group's directory.
    tuning: BTreeMap<String, crate::worker_tuning::WorkerTuningOverride>,
    /// #3883: the `[deploy.email]` mapping, so a Worker's `email()` accepts the address each
    /// environment claims in place of a `from email` service's own.
    email: crate::email_deploy::EmailDeployConfig,
    /// #3517: the project's `[deploy] tail_consumers`, before a group's override.
    tail_consumers: Vec<crate::tail_consumers::TailConsumer>,
    /// #3517: each group's own `tail_consumers`, by the group's directory; they replace the project's.
    group_tail_consumers: BTreeMap<String, Vec<crate::tail_consumers::TailConsumer>>,
    /// #5678: each group's routes and custom domains, by the group's directory.
    attachments: BTreeMap<String, crate::worker_groups::Attachments>,
    /// #3565: the agent-move phase variants the build writes; empty but mid-move.
    moves: crate::worker_moves::MoveVariants,
    /// #3790: the fraction of requests a traced deploy build records, in parts per million
    /// ([`crate::trace_sample::ALWAYS`]); `None` records every request (`bynk dev`).
    trace_sample: Option<u32>,
}

impl WorkerLayout {
    /// #3565: this layout, with the agent-move phase variants the build is to write.
    pub fn with_moves(mut self, moves: crate::worker_moves::MoveVariants) -> Self {
        self.moves = moves;
        self
    }

    /// #3565: the agent-move phase variants the build writes.
    pub fn moves(&self) -> &crate::worker_moves::MoveVariants {
        &self.moves
    }

    /// #3790: this layout, with the sample rate a traced deploy build records requests at.
    pub fn with_trace_sample(mut self, ppm: Option<u32>) -> Self {
        self.trace_sample = ppm;
        self
    }

    /// #3790: the sample rate in parts per million, or `None` to record every request.
    pub fn trace_sample(&self) -> Option<u32> {
        self.trace_sample
    }

    /// The layout of a project with no `[deploy.workers]` group.
    pub fn identity() -> Self {
        Self::default()
    }

    /// The layout a project's build uses, from its `bynk.toml` (with `overlay`
    /// over the files on disk). The one place the build, the checker and the
    /// editor learn where each context's Worker is, so they cannot disagree.
    /// A manifest with no `[deploy.workers]` table, or one that does not read
    /// (the manifest checks report that), is [`Self::identity`].
    pub fn for_project(
        project_root: &std::path::Path,
        overlay: &std::collections::HashMap<PathBuf, String>,
    ) -> Self {
        let mut layout =
            match crate::worker_groups::try_read_worker_groups_with(project_root, overlay) {
                Ok(groups) if !groups.is_empty() => Self::from_groups(&groups),
                _ => Self::identity(),
            };
        layout.email = crate::email_deploy::try_read_email_deploy_with(project_root, overlay)
            .unwrap_or_default();
        layout.tail_consumers =
            crate::tail_consumers::try_read_tail_consumers_with(project_root, overlay)
                .unwrap_or_default();
        layout
    }

    /// #3883: the project's `[deploy.email]` mapping, as the build read it.
    pub fn email_deploy(&self) -> &crate::email_deploy::EmailDeployConfig {
        &self.email
    }

    /// #3883: the addresses a named environment claims in place of the `from email` address
    /// `source`, sorted. A Worker accepts mail to each beside the source's own.
    pub fn email_aliases(&self, source: &str) -> Vec<String> {
        crate::email_deploy::mapped_addresses(&self.email, source)
    }

    /// The layout of `groups`: a member goes in its group's directory, under a
    /// prefix; every other context is as in [`Self::identity`].
    pub fn from_groups(groups: &WorkerGroups) -> Self {
        let order = groups
            .iter()
            .map(|(key, group)| (key.clone(), group.contexts.clone()))
            .collect();
        let members = groups
            .iter()
            .flat_map(|(key, group)| {
                group.contexts.iter().map(move |ctx| {
                    (
                        ctx.clone(),
                        Place {
                            dir: key.clone(),
                            prefix: Some(worker_dir_name(ctx)),
                            script: group.script_name(key).to_string(),
                        },
                    )
                })
            })
            .collect();
        let observability = groups
            .iter()
            .filter_map(|(key, group)| group.observability.map(|o| (key.clone(), o)))
            .collect();
        let tuning = groups
            .iter()
            .filter_map(|(key, group)| group.tuning.map(|t| (key.clone(), t)))
            .collect();
        let group_tail_consumers = groups
            .iter()
            .filter_map(|(key, group)| group.tail_consumers.clone().map(|t| (key.clone(), t)))
            .collect();
        let attachments = groups
            .iter()
            .map(|(key, group)| {
                let of = group.attachments(crate::email_deploy::DEFAULT_ENVIRONMENT);
                (key.clone(), of)
            })
            .filter(|(_, of)| !of.is_empty())
            .collect();
        Self {
            members,
            order,
            attachments,
            observability,
            tuning,
            tail_consumers: Vec::new(),
            group_tail_consumers,
            email: Default::default(),
            moves: Default::default(),
            trace_sample: None,
        }
    }

    /// #3517: the Tail Worker consumers of the Worker `context` belongs to: its group's list
    /// when the group sets one, otherwise the project's.
    ///
    /// A Worker whose every context the project's list names is itself an observer, so the
    /// project's list gives it no consumers (or it would consume its own events, or two consumers
    /// each other's). A group that mixes a consumer with other contexts is not one: it keeps the
    /// list, and the checker refuses it as its own consumer. A group's own list is explicit and
    /// applies as written.
    pub fn tail_consumers(&self, context: &str) -> &[crate::tail_consumers::TailConsumer] {
        let dir = self.dir(context);
        if let Some(own) = self.group_tail_consumers.get(&dir) {
            return own;
        }
        let listed = |name: &str| {
            self.tail_consumers
                .iter()
                .any(|c| matches!(c, crate::tail_consumers::TailConsumer::Context(n) if n == name))
        };
        let observes = match self.group_members(&dir) {
            Some(members) => members.iter().all(|m| listed(m)),
            None => listed(context),
        };
        if observes { &[] } else { &self.tail_consumers }
    }

    /// #3517: the script names the Worker `context` belongs to names as its Tail Worker
    /// consumers: a context's Worker by its script name (a group's `name`, or the dashed
    /// context name), a foreign Worker as written.
    pub fn tail_consumer_scripts(&self, context: &str) -> Vec<String> {
        self.tail_consumers(context)
            .iter()
            .map(|c| match c {
                crate::tail_consumers::TailConsumer::Context(name) => self.script_name(name),
                crate::tail_consumers::TailConsumer::Foreign(script) => script.clone(),
            })
            .collect()
    }

    /// #5678: the routes and custom domains the Worker `context` belongs to is attached to in the
    /// default environment; `None` when it has neither.
    pub fn attachments(&self, context: &str) -> Option<&crate::worker_groups::Attachments> {
        self.attachments.get(&self.dir(context))
    }

    /// #4128: the CPU limit and placement of the Worker `context` belongs to:
    /// `base` (the project's), with its group's keys laid over it.
    pub fn tuning(
        &self,
        context: &str,
        base: crate::worker_tuning::WorkerTuning,
    ) -> crate::worker_tuning::WorkerTuning {
        self.tuning
            .get(&self.dir(context))
            .map_or(base, |t| t.over(base))
    }

    /// #4127: the Workers Logs settings of the Worker `context` belongs to:
    /// `base` (the project's), with its group's table laid over it.
    pub fn observability(
        &self,
        context: &str,
        base: crate::observability::Observability,
    ) -> crate::observability::Observability {
        self.observability
            .get(&self.dir(context))
            .map_or(base, |o| o.over(base))
    }

    /// Whether `context` is a member of a group, so its entry is one of several
    /// behind the group's dispatcher and marks the requests it does not own.
    pub fn is_member(&self, context: &str) -> bool {
        self.members.contains_key(context)
    }

    fn place(&self, context: &str) -> Place {
        self.members.get(context).cloned().unwrap_or_else(|| Place {
            dir: worker_dir_name(context),
            prefix: None,
            script: worker_dir_name(context),
        })
    }

    /// The directory name, under `workers/`, of the Worker `context` is in.
    pub fn dir(&self, context: &str) -> String {
        self.place(context).dir
    }

    /// The name of the Worker `context` is in on Cloudflare: what a Service
    /// Binding to it, and its own `wrangler.toml`, call it. The group's `name`
    /// or key for a member, the dashed context name otherwise. (The directory
    /// and the names derived for its resources stay the key, the group's
    /// identity, so that renaming a script does not move them.)
    pub fn script_name(&self, context: &str) -> String {
        self.place(context).script
    }

    /// Every group, by its directory (the group's key), with its members in the
    /// order the manifest lists them.
    pub fn groups(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.order
            .iter()
            .map(|(dir, members)| (dir.as_str(), members.as_slice()))
    }

    /// The members of the group whose directory is `dir`, in the order the
    /// manifest lists them; `None` for a context's own Worker.
    pub fn group_members(&self, dir: &str) -> Option<&[String]> {
        self.order.get(dir).map(Vec::as_slice)
    }

    /// The path of a file that belongs to the Worker as a whole (`index.ts`,
    /// `wrangler.toml`): `workers/<dir>/<name>`.
    pub fn worker_file(&self, context: &str, name: &str) -> PathBuf {
        PathBuf::from(format!("workers/{}/{name}", self.dir(context)))
    }

    /// The path of one of `context`'s own files: `workers/<dir>/<name>`, or,
    /// when other contexts share the directory, `workers/<dir>/<member>.<name>`.
    pub fn member_file(&self, context: &str, name: &str) -> PathBuf {
        let place = self.place(context);
        match place.prefix {
            Some(prefix) => PathBuf::from(format!("workers/{}/{prefix}.{name}", place.dir)),
            None => PathBuf::from(format!("workers/{}/{name}", place.dir)),
        }
    }

    /// The import specifier, from a module in `context`'s Worker directory, of
    /// one of its own files: `./<name>` stripped of its extension and given
    /// `.js`, with the member prefix in a group (`./shop-orders.compose.js`).
    pub fn own_module_specifier(&self, context: &str, name: &str) -> String {
        let file = self.member_file(context, name);
        let file = file.file_name().unwrap_or_default().to_string_lossy();
        let stem = file.rsplit_once('.').map_or(&*file, |(stem, _)| stem);
        format!("./{stem}.js")
    }

    /// The project-relative synthetic source path of `context`'s handlers
    /// module, which the emitter's relative-import machinery resolves against.
    pub fn handlers_source_path(&self, context: &str) -> PathBuf {
        self.member_file(context, "handlers.bynk")
    }

    /// The project-relative output path of `context`'s handlers module.
    pub fn handlers_output_path(&self, context: &str) -> PathBuf {
        self.member_file(context, "handlers.ts")
    }

    /// The synthetic source path of one file's module in a context split across
    /// files (#1820): `handlers/<stem>.bynk` beside the handlers barrel.
    pub fn file_source_path(&self, context: &str, source: &std::path::Path) -> PathBuf {
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        self.member_file(context, &format!("handlers/{stem}.bynk"))
    }

    /// The specifier by which one of `context`'s own modules (its compose and
    /// entry) imports its handlers module: `./handlers.js`, or
    /// `./<member>.handlers.js` in a group.
    pub fn own_handlers_specifier(&self, context: &str) -> String {
        format!("./{}", self.handlers_file_stem(context))
    }

    fn handlers_file_stem(&self, context: &str) -> String {
        let file = self.handlers_output_path(context);
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        format!("{}.js", name.trim_end_matches(".ts"))
    }

    /// The import specifier, from a module in `from`'s Worker directory, of
    /// `to`'s handlers module: `../<dir>/handlers.js` across Workers,
    /// `./<member>.handlers.js` within one.
    pub fn handlers_specifier(&self, from: &str, to: &str) -> String {
        let name = self.handlers_file_stem(to);
        // A context naming its own handlers from a module one directory down
        // (a split context's) goes up and back in, as it always has.
        if from != to && self.dir(from) == self.dir(to) {
            format!("./{name}")
        } else {
            format!("../{}/{name}", self.dir(to))
        }
    }
}

/// #5281: whether `path` (relative to the output tree, `.ts` or `.js`) is a context's handlers
/// module: the one file of a Worker that holds the context's own code, as against its entry and
/// wiring. These are the names [`WorkerLayout::handlers_output_path`] and
/// [`WorkerLayout::file_source_path`] give, read back: `workers/<dir>/handlers.<ext>`, a group
/// member's `workers/<dir>/<member>.handlers.<ext>`, and, for a context split across files
/// (#1820), each file's module under `workers/<dir>/handlers/` or `workers/<dir>/<member>.handlers/`.
/// The test below keeps the two in step.
pub fn is_handlers_output(path: &std::path::Path) -> bool {
    let parts: Vec<&str> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(c) => c.to_str(),
            _ => None,
        })
        .collect();
    let is_module = |file: &str| matches!(file.rsplit_once('.'), Some((_, "ts" | "js")));
    let stem_of = |file: &str| {
        file.rsplit_once('.')
            .map_or(file, |(stem, _)| stem)
            .to_string()
    };
    match parts.as_slice() {
        ["workers", _dir, file] if is_module(file) => {
            let stem = stem_of(file);
            stem == "handlers" || stem.ends_with(".handlers")
        }
        ["workers", _dir, folder, file] if is_module(file) => {
            *folder == "handlers" || folder.ends_with(".handlers")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker_groups::WorkerGroup;

    fn groups() -> WorkerGroups {
        WorkerGroups::from([(
            "core".to_string(),
            WorkerGroup {
                contexts: vec!["shop.orders".to_string(), "shop.pricing".to_string()],
                ..WorkerGroup::default()
            },
        )])
    }

    /// With no group, a context's files are where they have always been.
    #[test]
    fn identity_is_one_directory_per_context() {
        let layout = WorkerLayout::identity();
        assert_eq!(layout.dir("shop.orders"), "shop-orders");
        assert_eq!(
            layout.worker_file("shop.orders", "wrangler.toml"),
            PathBuf::from("workers/shop-orders/wrangler.toml")
        );
        assert_eq!(
            layout.member_file("shop.orders", "compose.ts"),
            PathBuf::from("workers/shop-orders/compose.ts")
        );
    }

    /// A group's members share its directory, each under its own prefix; a
    /// Worker-wide file takes none.
    #[test]
    fn members_share_the_groups_directory_under_a_prefix() {
        let layout = WorkerLayout::from_groups(&groups());
        assert_eq!(layout.dir("shop.pricing"), "core");
        assert_eq!(
            layout.member_file("shop.orders", "compose.ts"),
            PathBuf::from("workers/core/shop-orders.compose.ts")
        );
        assert_eq!(
            layout.member_file("shop.pricing", "compose.ts"),
            PathBuf::from("workers/core/shop-pricing.compose.ts")
        );
        assert_eq!(
            layout.worker_file("shop.pricing", "index.ts"),
            PathBuf::from("workers/core/index.ts")
        );
    }

    /// Only a member of a group is a member: a project with no group has none.
    #[test]
    fn only_a_group_member_is_a_member() {
        assert!(!WorkerLayout::identity().is_member("shop.orders"));
        let layout = WorkerLayout::from_groups(&groups());
        assert!(layout.is_member("shop.orders"));
        assert!(!layout.is_member("shop.payment"));
    }

    /// A Worker's name on Cloudflare is the group's `name`, else its key; a
    /// context's own is its dashed name. A member's own modules are imported under
    /// its prefix, and a group lists its members in manifest order.
    #[test]
    fn a_groups_script_name_modules_and_members() {
        let mut named = groups();
        named.get_mut("core").unwrap().name = Some("acme-core".to_string());
        let layout = WorkerLayout::from_groups(&named);
        assert_eq!(layout.script_name("shop.orders"), "acme-core");
        assert_eq!(layout.dir("shop.orders"), "core");
        assert_eq!(layout.script_name("shop.payment"), "shop-payment");
        assert_eq!(
            layout.own_module_specifier("shop.pricing", "compose.ts"),
            "./shop-pricing.compose.js"
        );
        assert_eq!(
            WorkerLayout::identity().own_module_specifier("shop.pricing", "events_fanout.ts"),
            "./events_fanout.js"
        );
        assert_eq!(
            layout.group_members("core"),
            Some(["shop.orders".to_string(), "shop.pricing".to_string()].as_slice())
        );
        assert_eq!(layout.group_members("shop-payment"), None);
    }

    /// A context in no group stays as in the identity layout.
    #[test]
    fn an_ungrouped_context_is_unchanged() {
        let layout = WorkerLayout::from_groups(&groups());
        assert_eq!(layout.dir("shop.payment"), "shop-payment");
        assert_eq!(
            layout.member_file("shop.payment", "compose.ts"),
            PathBuf::from("workers/shop-payment/compose.ts")
        );
    }

    /// Without a group the handlers paths and specifiers are the ones every
    /// Workers build has always used.
    #[test]
    fn identity_handlers_paths_are_unchanged() {
        let layout = WorkerLayout::identity();
        assert_eq!(
            layout.handlers_source_path("shop.orders"),
            PathBuf::from("workers/shop-orders/handlers.bynk")
        );
        assert_eq!(
            layout.handlers_output_path("shop.orders"),
            PathBuf::from("workers/shop-orders/handlers.ts")
        );
        assert_eq!(
            layout.file_source_path(
                "shop.orders",
                std::path::Path::new("shop/orders/place.bynk")
            ),
            PathBuf::from("workers/shop-orders/handlers/place.bynk")
        );
        assert_eq!(
            layout.own_handlers_specifier("shop.orders"),
            "./handlers.js"
        );
        assert_eq!(
            layout.handlers_specifier("shop.orders", "shop.pricing"),
            "../shop-pricing/handlers.js"
        );
    }

    /// In a group a member's handlers sit beside its siblings' under its prefix,
    /// and an import within the Worker is local; one out of it is not.
    #[test]
    fn members_handlers_are_prefixed_and_imported_locally() {
        let layout = WorkerLayout::from_groups(&groups());
        assert_eq!(
            layout.handlers_output_path("shop.pricing"),
            PathBuf::from("workers/core/shop-pricing.handlers.ts")
        );
        assert_eq!(
            layout.file_source_path("shop.orders", std::path::Path::new("o/place.bynk")),
            PathBuf::from("workers/core/shop-orders.handlers/place.bynk")
        );
        assert_eq!(
            layout.handlers_specifier("shop.orders", "shop.pricing"),
            "./shop-pricing.handlers.js"
        );
        assert_eq!(
            layout.handlers_specifier("shop.orders", "billing"),
            "../billing/handlers.js"
        );
    }

    /// A context importing its own handlers (a split context's agent deps) keeps
    /// the specifier it has always had, so a build without groups is unchanged.
    #[test]
    fn a_contexts_own_handlers_import_keeps_its_spelling() {
        assert_eq!(
            WorkerLayout::identity().handlers_specifier("shop.orders", "shop.orders"),
            "../shop-orders/handlers.js"
        );
    }

    /// #5281: coverage's rule for a handlers module reads back the names the layout gives, in a
    /// Worker of its own and in a group, whole and split per file; the entry and wiring are not.
    #[test]
    fn the_handlers_rule_reads_back_the_layouts_names() {
        let identity = WorkerLayout::from_groups(&WorkerGroups::new());
        let grouped = WorkerLayout::from_groups(&groups());
        let js = |p: PathBuf| p.with_extension("js");
        for (layout, context) in [
            (&identity, "shop.orders"),
            (&grouped, "shop.orders"),
            (&grouped, "shop.pricing"),
        ] {
            assert!(
                is_handlers_output(&js(layout.handlers_output_path(context))),
                "{context}: the handlers module"
            );
            assert!(
                is_handlers_output(&layout.handlers_output_path(context)),
                "{context}: `.ts` too"
            );
            let split = layout.file_source_path(context, std::path::Path::new("o/place.bynk"));
            assert!(
                is_handlers_output(&js(split.clone())),
                "{context}: a split file's module {split:?}"
            );
            for scaffold in ["index.ts", "compose.ts", "wrangler.toml"] {
                assert!(
                    !is_handlers_output(&js(layout.member_file(context, scaffold))),
                    "{context}: {scaffold} is scaffold"
                );
                assert!(
                    !is_handlers_output(&js(layout.worker_file(context, scaffold))),
                    "{context}: {scaffold} is scaffold"
                );
            }
        }
        for not in [
            "handlers.js",
            "src/handlers.js",
            "workers/api/handlers.json",
            "workers/api/handlersx.js",
            "workers/api/sub/dir/handlers.js",
        ] {
            assert!(!is_handlers_output(std::path::Path::new(not)), "{not}");
        }
    }
}

#[cfg(test)]
mod email_alias_tests {
    use super::*;

    /// #3883: the layout a project's build uses carries its `[deploy.email]` mapping, with or
    /// without a `[deploy.workers]` group.
    #[test]
    fn the_project_layout_carries_the_email_mapping() {
        let toml = "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[deploy.email.\"support@shop.example\"]\naddress = { staging = \"support@staging.shop.example\" }\n";
        let root = std::path::Path::new("/project");
        let overlay = std::collections::HashMap::from([(root.join("bynk.toml"), toml.to_string())]);
        let layout = WorkerLayout::for_project(root, &overlay);
        assert_eq!(
            layout.email_aliases("Support@Shop.example"),
            ["support@staging.shop.example"]
        );
        assert!(layout.email_aliases("sales@shop.example").is_empty());
    }
}

#[cfg(test)]
mod tail_consumer_tests {
    use super::*;

    fn layout(manifest: &str) -> WorkerLayout {
        let root = std::path::Path::new("/project");
        let overlay =
            std::collections::HashMap::from([(root.join("bynk.toml"), manifest.to_string())]);
        WorkerLayout::for_project(root, &overlay)
    }

    const HEAD: &str = "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n";

    /// #3517: a project's `[deploy] tail_consumers` reaches every Worker, a context by its Worker's
    /// script name, a foreign Worker as written.
    #[test]
    fn the_project_list_names_each_workers_consumers_by_script() {
        let l = layout(&format!(
            "{HEAD}[deploy]\ntail_consumers = [\"ops.logs\", \"foreign(\\\"audit-sink\\\")\"]\n"
        ));
        assert_eq!(
            l.tail_consumer_scripts("shop.orders"),
            ["ops-logs", "audit-sink"]
        );
    }

    /// #3517: a group's list replaces the project's for its Worker, an empty list turns them off,
    /// and a consumer that is a group's member is named by the group's script name.
    #[test]
    fn a_groups_list_replaces_the_projects() {
        let l = layout(&format!(
            "{HEAD}[deploy]\ntail_consumers = [\"ops.logs\"]\n\n\
             [deploy.workers.core]\ncontexts = [\"shop.orders\"]\ntail_consumers = [\"ops.audit\"]\n\n\
             [deploy.workers.quiet]\ncontexts = [\"shop.pricing\"]\ntail_consumers = []\n\n\
             [deploy.workers.obs]\ncontexts = [\"ops.audit\"]\nname = \"acme-obs\"\n"
        ));
        // `shop.orders` is in `core`, which names `ops.audit`, a member of the group named `acme-obs`.
        assert_eq!(l.tail_consumer_scripts("shop.orders"), ["acme-obs"]);
        assert!(l.tail_consumer_scripts("shop.pricing").is_empty());
        // An ungrouped context takes the project's.
        assert_eq!(l.tail_consumer_scripts("shop.other"), ["ops-logs"]);
    }

    /// #3517: the consumer the project's list names does not consume its own (or the other
    /// consumers') events.
    #[test]
    fn a_project_listed_consumer_has_no_consumers_of_its_own() {
        let l = layout(&format!(
            "{HEAD}[deploy]\ntail_consumers = [\"ops.logs\", \"ops.audit\"]\n"
        ));
        assert!(l.tail_consumer_scripts("ops.logs").is_empty());
        assert!(l.tail_consumer_scripts("ops.audit").is_empty());
        assert_eq!(
            l.tail_consumer_scripts("shop.orders"),
            ["ops-logs", "ops-audit"]
        );
    }
}
