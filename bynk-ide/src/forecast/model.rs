//! The cost model: what each route and schedule of a project does when it runs, read from the
//! sequence model. It is data, with nothing in it that needs the source to read.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use bynk_check::store_ops;
use bynk_model::{IrHandlerKind, lower_handler_kind_ir};
use bynk_syntax::ast::{
    AgentDecl, CommonsItem, Handler, ProviderDecl, ServiceDecl, ServiceProtocol, SourceUnit,
};
use bynk_syntax::{lexer, parser};
use serde::{Deserialize, Serialize};

use super::assume::Range;
use super::meter;
use crate::sequence::{
    AltBlock, AltKind, HandlerOwner, Message, MessageKind, ParticipantKind, RepeatKind,
    SequenceModel, provider_op_model, sequence_model,
};
use crate::{ContextSequenceInfo, ProjectDiagnostics};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CostModel {
    pub entries: Vec<EntryPoint>,
    /// What the entries' calls run, by the name a [`Step::Run`] gives.
    pub operations: BTreeMap<String, Operation>,
    /// What the model could not follow, in words.
    pub notes: Vec<String>,
}

/// Something outside the project starts it: a request, a schedule, a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntryPoint {
    /// Its name in its section of `forecast.toml`.
    pub key: String,
    pub section: Section,
    /// The schedule as written, for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    /// Whether a run is billed as a Worker request.
    pub billed_request: bool,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Routes,
    Schedules,
    Handlers,
    /// Not an entry point: a capability whose calls `forecast.toml` counts for the month.
    Capabilities,
}

impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Section::Routes => "routes",
            Section::Schedules => "schedules",
            Section::Handlers => "handlers",
            Section::Capabilities => "capabilities",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    /// Whether a call to it is a request to an agent, which is billed and keeps the agent active.
    pub agent: bool,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    /// A known quantity of a meter.
    Use { meter: String, amount: Range },
    /// A call to a platform capability that uses one of a meter.
    Call {
        capability: String,
        op: String,
        meter: String,
    },
    /// A D1 statement: the rows it touches are an assumption.
    Statement {
        capability: String,
        op: String,
        writes: bool,
    },
    /// A call to an entry of [`CostModel::operations`].
    Run { operation: String },
    /// The steps run once per item; `key` names the list in `[loops]`.
    Repeat { key: String, steps: Vec<Step> },
    /// One of these runs.
    OneOf { branches: Vec<Vec<Step>> },
    /// A call to a paid product the price table leaves out.
    NotPriced { product: String },
}

/// Read the cost model of an analysed project. The project must have no errors.
pub fn cost_model(analysis: &ProjectDiagnostics) -> CostModel {
    let units = Units::read(analysis);
    let mut out = Reader {
        analysis,
        units: &units,
        operations: BTreeMap::new(),
        notes: BTreeSet::new(),
        clashing: clashing_owners(analysis),
    };
    let mut entries = Vec::new();
    let mut names: Vec<&String> = analysis.boundary_info.keys().collect();
    names.sort();
    for unit in names {
        if !analysis.unit_sources.contains_key(unit) {
            continue;
        }
        let mut services: Vec<&ServiceDecl> =
            analysis.boundary_info[unit].services.values().collect();
        services.sort_by(|a, b| a.name.name.cmp(&b.name.name));
        for service in services {
            out.service(unit, service, &mut entries);
        }
    }
    qualify_repeated_keys(&mut entries);
    CostModel {
        entries: entries.into_iter().map(|(_, e)| e).collect(),
        operations: out
            .operations
            .into_iter()
            .filter_map(|(name, op)| Some((name, op?)))
            .collect(),
        notes: out.notes.into_iter().collect(),
    }
}

/// Two entries of a section with one key each take their unit's name in front.
fn qualify_repeated_keys(entries: &mut [(String, EntryPoint)]) {
    let mut seen: HashMap<(Section, String), usize> = HashMap::new();
    for (_, e) in entries.iter() {
        *seen.entry((e.section, e.key.clone())).or_default() += 1;
    }
    for (owner, e) in entries.iter_mut() {
        if seen[&(e.section, e.key.clone())] > 1 {
            e.key = match e.section {
                Section::Routes => format!("{owner} {}", e.key),
                _ => format!("{owner}.{}", e.key),
            };
        }
    }
}

/// The services, agents and helper functions whose names two of the project's units share.
fn clashing_owners(analysis: &ProjectDiagnostics) -> BTreeSet<String> {
    let mut owners: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (unit, info) in &analysis.boundary_info {
        if !analysis.unit_sources.contains_key(unit) {
            continue;
        }
        owners.extend(info.services.keys().map(|s| (s.as_str(), unit.as_str())));
        owners.extend(info.agents.keys().map(|a| (a.as_str(), unit.as_str())));
        let helpers = info.helpers.values().flat_map(|scope| scope.values());
        owners.extend(helpers.map(|h| (h.decl.name.ident().name.as_str(), h.unit.as_str())));
    }
    let names: Vec<&str> = owners.iter().map(|(name, _)| *name).collect();
    names
        .windows(2)
        .filter(|w| w[0] == w[1])
        .map(|w| w[0].to_string())
        .collect()
}

/// The declarations the analysis doesn't keep: each unit's capabilities and providers.
struct Units {
    capabilities: HashMap<(String, String), Declared>,
    providers: HashMap<(String, String), ProviderDecl>,
}

#[derive(Clone)]
enum Declared {
    /// `capability Orders = D1`: the platform capability it is an instance of.
    Instance(String),
    Own,
}

impl Units {
    fn read(analysis: &ProjectDiagnostics) -> Units {
        let mut units = Units {
            capabilities: HashMap::new(),
            providers: HashMap::new(),
        };
        for file in &analysis.files {
            let Ok(tokens) = lexer::tokenize(&file.text) else {
                continue;
            };
            let (unit, items) = match parser::parse_unit_with_recovery(&tokens, &file.text).0 {
                Some(SourceUnit::Context(c)) => (c.name.joined(), c.items),
                Some(SourceUnit::Adapter(a)) => (a.name.joined(), a.items),
                _ => continue,
            };
            for item in items {
                match item {
                    CommonsItem::Capability(c) => {
                        let declared = match c.derived {
                            Some(d) => Declared::Instance(d.base.name),
                            None => Declared::Own,
                        };
                        units
                            .capabilities
                            .insert((unit.clone(), c.name.name), declared);
                    }
                    CommonsItem::Provider(p) => {
                        units
                            .providers
                            .insert((unit.clone(), p.capability.name.clone()), p);
                    }
                    _ => {}
                }
            }
        }
        units
    }
}

/// Where a call to a capability goes.
enum Provided<'a> {
    /// A platform capability, by its own name (`D1`).
    Platform(String),
    /// A provider written in Bynk, in the unit named.
    Bynk(String, &'a ProviderDecl),
    /// An adapter's JavaScript.
    Adapter,
}

impl Units {
    fn resolve(&self, info: &ContextSequenceInfo, unit: &str, cap: &str) -> Provided<'_> {
        let key = (unit.to_string(), cap.to_string());
        if let Some(Declared::Instance(base)) = self.capabilities.get(&key) {
            return Provided::Platform(base.clone());
        }
        if let Some(provider) = self.providers.get(&key).filter(|p| !p.external) {
            return Provided::Bynk(unit.to_string(), provider);
        }
        // Not this unit's: the unit it was consumed from, by its bare name or `given B.Cap`.
        let cross = &info.cross_context;
        let from = cross.flattened_caps.get(cap).or_else(|| {
            let mut units: Vec<&String> = cross
                .consumed_capabilities
                .iter()
                .filter(|(_, caps)| caps.contains_key(cap))
                .map(|(unit, _)| unit)
                .collect();
            units.sort();
            units.first().copied()
        });
        match from {
            Some(from) if from == "bynk" || from.starts_with("bynk.") => {
                Provided::Platform(cap.to_string())
            }
            Some(from) => {
                let key = (from.clone(), cap.to_string());
                if let Some(Declared::Instance(base)) = self.capabilities.get(&key) {
                    return Provided::Platform(base.clone());
                }
                match self.providers.get(&key).filter(|p| !p.external) {
                    Some(provider) => Provided::Bynk(from.clone(), provider),
                    None => Provided::Adapter,
                }
            }
            None => Provided::Adapter,
        }
    }
}

/// The body being read.
#[derive(Clone, Copy)]
struct Body<'a> {
    unit: &'a str,
    info: &'a ContextSequenceInfo,
    /// What names a list in it: the service, agent or capability, or the helper function the walk
    /// is inside, and that function's unit.
    owner: (&'a str, &'a str),
    /// The agent whose state it writes.
    agent: Option<&'a AgentDecl>,
}

struct Reader<'a> {
    analysis: &'a ProjectDiagnostics,
    units: &'a Units,
    /// `None` while an operation is being read, so that one that calls itself ends.
    operations: BTreeMap<String, Option<Operation>>,
    notes: BTreeSet<String>,
    /// The owners' names that two units share: a list's key then has its unit in front.
    clashing: BTreeSet<String>,
}

impl<'a> Reader<'a> {
    fn service(
        &mut self,
        unit: &'a str,
        service: &'a ServiceDecl,
        entries: &mut Vec<(String, EntryPoint)>,
    ) {
        let name = service.name.name.as_str();
        let kinds: Vec<IrHandlerKind> = service
            .handlers
            .iter()
            .map(|h| lower_handler_kind_ir(&h.kind))
            .collect();
        let started = |k: &IrHandlerKind| {
            !matches!(
                k,
                IrHandlerKind::Call | IrHandlerKind::Rejected | IrHandlerKind::Timer
            )
        };
        let one = kinds.iter().filter(|k| started(k)).count() == 1;
        for (i, (handler, kind)) in service.handlers.iter().zip(&kinds).enumerate() {
            let named = |event: &str| match one {
                true => name.to_string(),
                false => format!("{name}.{event}"),
            };
            let handled = |event| (Section::Handlers, named(event), None);
            let (section, key, cron) = match kind {
                // A timer is an agent's, never a service's.
                IrHandlerKind::Call | IrHandlerKind::Rejected | IrHandlerKind::Timer => continue,
                IrHandlerKind::Http { method, path, .. } => {
                    (Section::Routes, format!("{} {path}", method.as_str()), None)
                }
                IrHandlerKind::Cron { expr } => {
                    let own = match &handler.schedule_const {
                        Some(c) => c.name.name.clone(),
                        None => (i + 1).to_string(),
                    };
                    (Section::Schedules, named(&own), Some(expr.clone()))
                }
                IrHandlerKind::Message => handled("message"),
                IrHandlerKind::Batch => handled("batch"),
                IrHandlerKind::Event => handled("event"),
                IrHandlerKind::Open => handled("open"),
                IrHandlerKind::Close => handled("close"),
                IrHandlerKind::Trace => handled("trace"),
            };
            // A frame of an open WebSocket and a tail's batch are not billed as requests.
            let billed_request = match kind {
                IrHandlerKind::Message => {
                    !matches!(service.protocol, ServiceProtocol::WebSocket { .. })
                }
                IrHandlerKind::Close | IrHandlerKind::Trace => false,
                _ => true,
            };
            let mut steps = self.handler_steps(unit, service, handler);
            match service.protocol {
                ServiceProtocol::Queue { .. } => steps.push(not_priced("Queues")),
                ServiceProtocol::WebSocket { .. } => {
                    self.notes.insert(format!(
                        "`{name}`: the time an agent holds a WebSocket open, and its messages, are not counted"
                    ));
                }
                _ => {}
            }
            entries.push((
                unit.to_string(),
                EntryPoint {
                    key,
                    section,
                    cron,
                    billed_request,
                    steps,
                },
            ));
        }
    }

    fn handler_steps(
        &mut self,
        unit: &'a str,
        service: &'a ServiceDecl,
        handler: &'a Handler,
    ) -> Vec<Step> {
        let Some(info) = self.analysis.sequence_info.get(unit) else {
            return Vec::new();
        };
        let name = service.name.name.as_str();
        let model = sequence_model(
            handler,
            HandlerOwner::Service(name),
            &service.default_given,
            service.default_by.as_ref(),
            Some(info),
        );
        let body = Body {
            unit,
            info,
            owner: (unit, name),
            agent: None,
        };
        self.steps(body, &model, None)
    }

    /// The steps directly in one branch of a block, or in the body itself.
    fn steps(
        &mut self,
        body: Body<'a>,
        model: &SequenceModel,
        at: Option<(u32, u32)>,
    ) -> Vec<Step> {
        let mut out = Vec::new();
        for m in &model.messages {
            let here = match at {
                None => m.block.is_none(),
                Some((id, _)) => m.block == Some(id),
            };
            if here && in_branch(model, m, at) {
                self.message(body, model, m, &mut out);
            }
        }
        for block in &model.blocks {
            if block.parent.zip(block.parent_branch) == at {
                self.block(body, model, block, &mut out);
            }
        }
        out
    }

    fn block(
        &mut self,
        body: Body<'a>,
        model: &SequenceModel,
        block: &AltBlock,
        out: &mut Vec<Step>,
    ) {
        let mut inside = body;
        let helper: Option<(&'a str, &'a str)> = block.helper.as_ref().and_then(|h| {
            // The helper's own names, which live as long as the analysis does.
            let scope = body.info.helpers.values().flat_map(|s| s.values());
            let found = scope
                .into_iter()
                .find(|f| f.unit == h.unit && f.decl.name.ident().name == h.name)?;
            Some((found.unit.as_str(), found.decl.name.ident().name.as_str()))
        });
        if let Some(owner) = helper {
            inside.owner = owner;
        }
        let mut branches: Vec<Vec<Step>> = (0..block.branches.len())
            .map(|i| self.steps(inside, model, Some((block.id, i as u32))))
            .collect();
        match block.kind {
            AltKind::If | AltKind::Match => {
                // An `if` with no `else` has one branch, and may run nothing.
                if block.kind == AltKind::If && branches.len() == 1 {
                    branches.push(Vec::new());
                }
                if branches.iter().any(|b| !b.is_empty()) {
                    out.push(Step::OneOf { branches });
                }
            }
            AltKind::Loop => {
                let steps: Vec<Step> = branches.into_iter().flatten().collect();
                if !steps.is_empty() {
                    let over = block.loop_over().unwrap_or("items");
                    out.push(Step::Repeat {
                        key: self.loop_key(body, over),
                        steps,
                    });
                }
            }
            // Every branch runs, and a helper's body does.
            AltKind::Par | AltKind::Race | AltKind::Call => {
                out.extend(branches.into_iter().flatten());
            }
            // An early return: the forecast takes each `?` to succeed.
            AltKind::Break => {}
            AltKind::Collapsed => {
                let (unit, name) = body.owner;
                let what = match &block.helper {
                    Some(h) => format!("the calls inside `{}`", h.name),
                    None => "code nested this deep".to_string(),
                };
                self.notes
                    .insert(format!("`{name}` in `{unit}`: {what} is not counted"));
            }
        }
    }

    fn loop_key(&self, body: Body<'a>, over: &str) -> String {
        let (unit, owner) = body.owner;
        match self.clashing.contains(owner) {
            true => format!("{unit}.{owner}.{over}"),
            false => format!("{owner}.{over}"),
        }
    }

    fn message(&mut self, body: Body<'a>, model: &SequenceModel, m: &Message, out: &mut Vec<Step>) {
        let step = match m.kind {
            MessageKind::Return => None,
            MessageKind::StateWrite => body
                .agent
                .and_then(|agent| rows_written(agent, &m.label))
                .map(|amount| Step::Use {
                    meter: meter::AGENT_ROWS_WRITTEN.to_string(),
                    amount,
                }),
            MessageKind::Call | MessageKind::Send => self.call(body, model, m),
        };
        let Some(step) = step else { return };
        // A helper that calls itself: once per level, which no list's size gives.
        match &m.repeated {
            Some(r) if r.kind == RepeatKind::Recursion => out.push(Step::Repeat {
                key: self.loop_key(body, "recursion"),
                steps: vec![step],
            }),
            _ => out.push(step),
        }
    }

    fn call(&mut self, body: Body<'a>, model: &SequenceModel, m: &Message) -> Option<Step> {
        let target = model.participants.iter().find(|p| p.id == m.to)?;
        if let Some(callee) = &m.callee {
            return match &callee.method {
                Some(method) => Some(self.agent_operation(body, &callee.owner, method)),
                None => self.consumed_service(callee.unit.as_deref()?, &callee.owner),
            };
        }
        if target.kind != ParticipantKind::Capability {
            return None;
        }
        let op = m.head.as_deref()?;
        let cap = target.name.as_str();
        match self.units.resolve(body.info, body.unit, cap) {
            Provided::Platform(base) => platform_step(&base, cap, op),
            Provided::Bynk(unit, provider) => Some(self.provider_operation(&unit, provider, op)),
            Provided::Adapter => {
                self.notes.insert(format!(
                    "`{cap}` is an adapter: anything its JavaScript uses is not counted"
                ));
                None
            }
        }
    }

    /// Read an operation once, and name it.
    fn run(
        &mut self,
        name: String,
        agent: bool,
        read: impl FnOnce(&mut Self) -> Vec<Step>,
    ) -> Step {
        if !self.operations.contains_key(&name) {
            self.operations.insert(name.clone(), None);
            let steps = read(self);
            self.operations
                .insert(name.clone(), Some(Operation { agent, steps }));
        }
        Step::Run { operation: name }
    }

    fn agent_operation(&mut self, body: Body<'a>, agent: &str, method: &str) -> Step {
        let name = format!("{}.{agent}.{method}", body.unit);
        self.run(name, true, |this| {
            let Some(decl) = body.info.agents.get(agent) else {
                return Vec::new();
            };
            let Some(handler) = decl
                .handlers
                .iter()
                .find(|h| h.method_name.as_ref().is_some_and(|m| m.name == method))
            else {
                return Vec::new();
            };
            let owner = decl.name.name.as_str();
            let model = sequence_model(
                handler,
                HandlerOwner::Agent(owner),
                &[],
                None,
                Some(body.info),
            );
            let inside = Body {
                owner: (body.unit, owner),
                agent: Some(decl),
                ..body
            };
            let mut steps = this.steps(inside, &model, None);
            // An operation that can write commits once, whichever branch ran, and the commit
            // writes the agent's own record (ADR 0785).
            if model
                .messages
                .iter()
                .any(|m| m.kind == MessageKind::StateWrite)
            {
                steps.push(Step::Use {
                    meter: meter::AGENT_ROWS_WRITTEN.to_string(),
                    amount: Range::exact(1.0),
                });
            }
            steps
        })
    }

    fn consumed_service(&mut self, unit: &str, service: &str) -> Option<Step> {
        let (unit, info) = self.analysis.boundary_info.get_key_value(unit)?;
        let decl = info.services.get(service)?;
        let handler = decl
            .handlers
            .iter()
            .find(|h| matches!(lower_handler_kind_ir(&h.kind), IrHandlerKind::Call))?;
        Some(self.run(format!("{unit}.{service}"), false, |this| {
            this.handler_steps(unit, decl, handler)
        }))
    }

    fn provider_operation(&mut self, unit: &str, provider: &'a ProviderDecl, op: &str) -> Step {
        let cap = provider.capability.name.as_str();
        self.run(format!("{unit}.{cap}.{op}"), false, |this| {
            let analysis = this.analysis;
            let (Some((unit, info)), Some(op)) = (
                analysis.sequence_info.get_key_value(unit),
                provider.ops.iter().find(|o| o.name.name == op),
            ) else {
                return Vec::new();
            };
            let body = Body {
                unit,
                info,
                owner: (unit, cap),
                agent: None,
            };
            this.steps(body, &provider_op_model(provider, op, info), None)
        })
    }
}

/// Whether `m`, in the block `at` names, is in that branch of it.
fn in_branch(model: &SequenceModel, m: &Message, at: Option<(u32, u32)>) -> bool {
    let Some((block, branch)) = at else {
        return true;
    };
    model.blocks[block as usize].branches[branch as usize]
        .message_ids
        .iter()
        .any(|&i| std::ptr::eq(&model.messages[i], m))
}

fn not_priced(product: &str) -> Step {
    Step::NotPriced {
        product: product.to_string(),
    }
}

/// What a call to a platform capability uses. `None` for one Cloudflare doesn't charge for.
fn platform_step(base: &str, cap: &str, op: &str) -> Option<Step> {
    let one = |meter: &str| {
        Some(Step::Call {
            capability: cap.to_string(),
            op: op.to_string(),
            meter: meter.to_string(),
        })
    };
    match (base, op) {
        ("D1", _) => Some(Step::Statement {
            capability: cap.to_string(),
            op: op.to_string(),
            writes: matches!(op, "run" | "batch"),
        }),
        ("Kv", "delete") => one(meter::KV_DELETES),
        ("Kv", "list" | "listPage") => one(meter::KV_LISTS),
        ("Kv", _) if op.starts_with("put") => one(meter::KV_WRITES),
        ("Kv", _) => one(meter::KV_READS),
        ("Email", _) => one(meter::EMAILS),
        // Answered inside the Worker, or a binding with no charge of its own.
        (
            "Clock" | "Random" | "Logger" | "Fetch" | "Upstream" | "Secrets" | "Locale" | "Crypto"
            | "Service" | "RateLimit" | "EdgeCache" | "Version" | "StoredSecret"
            | "MtlsCertificate" | "Tcp",
            _,
        ) => None,
        ("Events" | "Queue", _) => Some(not_priced("Queues")),
        ("Postgres" | "MySql", _) => Some(not_priced("the database behind Hyperdrive")),
        _ => Some(not_priced(base)),
    }
}

/// The rows a write to an agent's state stores beyond the agent's own record, from the frozen
/// layout (ADR 0785): the entry, its count record when the size changes, and a posting for each
/// index. A deleted row is billed as a written one. `None` when there are none: a `Cell` is in the
/// agent's record.
fn rows_written(agent: &AgentDecl, label: &str) -> Option<Range> {
    let (field, rest) = label.split_once('.')?;
    let (op, _) = rest.split_once('(')?;
    let field = agent.store_fields.iter().find(|f| f.name.name == field)?;
    let kind = field.kind.head.name.as_str();
    if !store_ops::is_mutating(kind, op) {
        return None;
    }
    let indexes = field
        .annotations
        .iter()
        .filter(|a| a.name.name == "indexed")
        .count() as f64;
    let (low, high) = match (kind, op) {
        // A new entry and the count, or the same entry with its postings moved.
        ("Map", "remove") => (0.0, 2.0 + indexes),
        ("Map", _) => (1.0, (2.0 + indexes).max(1.0 + 2.0 * indexes)),
        // An entry has an expiry row too.
        ("Cache", "remove") => (0.0, 3.0 + indexes),
        ("Cache", _) => (2.0, 3.0 + 2.0 * indexes),
        ("Set", _) => (0.0, 2.0),
        // A bounded log also drops its oldest.
        ("Log", _) => (2.0, 3.0),
        _ => return None,
    };
    Some(Range { low, high })
}
