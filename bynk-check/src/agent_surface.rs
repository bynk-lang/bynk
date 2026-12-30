//! #5129 (gradual deployments, slice 2b): the surface of an agent class, as one hash.
//!
//! Two builds of a Worker meet on one Durable Object during a gradual deployment
//! (`design/tracks/gradual-deployments.md` §2.3), so what matters is whether one build can
//! safely read or write state the other wrote and call the methods the other serves. This
//! hash answers that and nothing more; a build that differs only in a handler body hashes the
//! same. Like [`crate::contract::contract_hash`] it is a skew detector, not a security control.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use bynk_syntax::ast::{AgentDecl, Annotation, HandlerKind, MigrateItem, TypeDecl, TypeRef};
use bynk_syntax::print::expr_to_string;

use crate::contract_compat::{ServiceShape, Shape, shape_of_type};
use crate::schema_registry::agent_snapshot;

/// `<Agent>` → surface hash, for every agent `agents` declares. `state_types` is the namespace
/// the schema lock renders `store` types in; `wire_types` the one contract hashes are computed in.
pub fn own_agent_surfaces(
    agents: &HashMap<String, Arc<AgentDecl>>,
    state_types: &HashMap<String, Arc<TypeDecl>>,
    wire_types: &HashMap<String, Arc<TypeDecl>>,
) -> BTreeMap<String, String> {
    agents
        .iter()
        .map(|(name, agent)| {
            (
                name.clone(),
                agent_surface_hash(agent, state_types, wire_types),
            )
        })
        .collect()
}

/// The hash of [`agent_surface_text`].
pub fn agent_surface_hash(
    agent: &AgentDecl,
    state_types: &HashMap<String, Arc<TypeDecl>>,
    wire_types: &HashMap<String, Arc<TypeDecl>>,
) -> String {
    crate::contract::contract_hash(&agent_surface_text(agent, state_types, wire_types))
}

/// The canonical text of an agent's surface. See `design/tracks/gradual-deployments.md` §13
/// item 7 for what is in and what is out, and why.
pub fn agent_surface_text(
    agent: &AgentDecl,
    state_types: &HashMap<String, Arc<TypeDecl>>,
    wire_types: &HashMap<String, Arc<TypeDecl>>,
) -> String {
    let wire = |t: &TypeRef| shape_of_type(t, wire_types);
    // A one-parameter service renders a type exactly as a contract does.
    let typed = |label: &str, t: &TypeRef| {
        ServiceShape {
            name: label.to_string(),
            params: vec![("v".to_string(), wire(t))],
            ret: Shape::Unit,
        }
        .normal_form()
    };
    let mut out = format!("agent {}\n", agent.name.name);
    let _ = writeln!(out, "{}", typed("key", &agent.key_type));

    // State: the `store` fields as the schema lock would record them (kind, structural type,
    // refinements, per-path nodes, renames), sorted by name, plus each field's annotations. The
    // storage layout check (`STORAGE_LAYOUT`) is one global number and does not cover
    // `@indexed`/`@ttl`/`@retain`/`@bounded`, which decide what the build keeps beside the value
    // (an index a build stops maintaining goes stale), so they are part of the surface.
    // The fresh-key initialiser is in too: a field never written reads each build's own default,
    // so an object moving between builds would see its value change underneath it.
    let mut annotations: BTreeMap<&str, String> = BTreeMap::new();
    for f in &agent.store_fields {
        let mut rendered: Vec<String> = f.annotations.iter().map(annotation).collect();
        if let Some(init) = &f.init {
            rendered.push(format!("= {}", expr_to_string(init)));
        }
        annotations.insert(&f.name.name, rendered.join(" "));
    }
    for shape in agent_snapshot(agent, state_types) {
        let note = annotations
            .get(shape.name.as_str())
            .cloned()
            .unwrap_or_default();
        let json = serde_json::to_string(&shape).unwrap_or_default();
        let _ = writeln!(out, "store {json} {note}");
    }

    // Invariants and transitions decide which states a build accepts, as refinements do.
    let mut predicates: Vec<String> = agent
        .invariants
        .iter()
        .map(|i| {
            format!(
                "invariant {}: {}",
                i.name.name,
                expr_to_string(&i.predicate)
            )
        })
        .chain(agent.transitions.iter().map(|t| {
            format!(
                "transition {}: {}",
                t.name.name,
                expr_to_string(&t.predicate)
            )
        }))
        .collect();
    predicates.sort();
    for p in predicates {
        let _ = writeln!(out, "{p}");
    }

    // The migrate chain, bodies included: two builds that carry an old record forward differently
    // leave objects that quietly diverge. Rendered from the AST, so comments and layout are not in it.
    let mut steps: Vec<(i64, String)> = agent
        .migrations
        .iter()
        .map(|m| {
            let mut text = format!("migrate from {}", m.from);
            if let Some(old) = &m.old {
                let _ = write!(text, " {}", typed(&old.name.name, &old.type_ref));
            }
            for item in &m.items {
                match item {
                    MigrateItem::Let(l) => {
                        let _ =
                            write!(text, "; let {} = {}", l.name.name, expr_to_string(&l.value));
                    }
                    MigrateItem::Assign(a) => {
                        let _ = write!(text, "; {} := {}", a.target.name, expr_to_string(&a.value));
                    }
                    MigrateItem::Drop(d) => {
                        let _ = write!(text, "; drop {}", d.field.name);
                    }
                }
            }
            (m.from, text)
        })
        .collect();
    steps.sort();
    for (_, text) in steps {
        let _ = writeln!(out, "{text}");
    }

    // Handlers: name, parameter names and wire shapes, return shape. Bodies, `given` lists and
    // handler annotations are behaviour, not wire.
    let mut handlers: Vec<String> = agent
        .handlers
        .iter()
        .filter(|h| matches!(h.kind, HandlerKind::Call))
        .filter_map(|h| {
            let name = h.method_name.as_ref()?;
            Some(
                ServiceShape {
                    name: name.name.clone(),
                    params: h
                        .params
                        .iter()
                        .map(|p| (p.name.name.clone(), wire(&p.type_ref)))
                        .collect(),
                    ret: wire(&h.return_type),
                }
                .normal_form(),
            )
        })
        .collect();
    handlers.sort();
    for h in handlers {
        let _ = writeln!(out, "call {h}");
    }

    // #5733: a timer one build scheduled may be run by the other, which reads its payload back.
    let mut timers: Vec<String> = agent
        .timers()
        .filter_map(|h| {
            Some(
                ServiceShape {
                    name: h.method_name.as_ref()?.name.clone(),
                    params: h
                        .params
                        .iter()
                        .map(|p| (p.name.name.clone(), wire(&p.type_ref)))
                        .collect(),
                    ret: Shape::Unit,
                }
                .normal_form(),
            )
        })
        .collect();
    timers.sort();
    for t in timers {
        let _ = writeln!(out, "timer {t}");
    }
    out
}

fn annotation(a: &Annotation) -> String {
    let args: Vec<String> = a
        .args
        .iter()
        .map(|arg| match &arg.label {
            Some(l) => format!("{}: {}", l.name, expr_to_string(&arg.value)),
            None => expr_to_string(&arg.value),
        })
        .collect();
    format!("@{}({})", a.name.name, args.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bynk_syntax::ast::{CommonsItem, SourceUnit};

    const BASE: &str = "context shop

type CartV1 = { owner: String, total: Int }
type Line = { sku: String, qty: Int }

agent Cart {
    key id: String
    store ownerName: Cell[String]
    store totalCents: Cell[Int] @ttl(5.minutes)
    store lines: List[Line]

    invariant non_negative: totalCents >= 0

    migrate from 1 (old: CartV1) {
        // carry the owner across
        ownerName := old.owner
        totalCents := old.total * 100
    }

    on call cents() -> Effect[Int] {
        totalCents
    }

    on call add(sku: String, qty: Int) -> Effect[()] {
        totalCents := totalCents + qty
        Effect.pure(())
    }
}
";

    fn hash_of(src: &str) -> String {
        let tokens = bynk_syntax::lexer::tokenize(src).expect("lex");
        let units = bynk_syntax::parser::parse_units(&tokens, src).expect("parse");
        let SourceUnit::Context(ctx) = &units[0] else {
            panic!("a context");
        };
        let types: HashMap<String, Arc<TypeDecl>> = ctx
            .items
            .iter()
            .filter_map(|i| match i {
                CommonsItem::Type(t) => Some((t.name.name.clone(), Arc::new(t.clone()))),
                _ => None,
            })
            .collect();
        let agent = ctx
            .items
            .iter()
            .find_map(|i| match i {
                CommonsItem::Agent(a) => Some(a),
                _ => None,
            })
            .expect("an agent");
        agent_surface_hash(agent, &types, &types)
    }

    fn changed(from: &str, to: &str) -> bool {
        assert!(BASE.contains(from), "{from}");
        hash_of(BASE) != hash_of(&BASE.replace(from, to))
    }

    #[test]
    fn the_hash_is_sixteen_hex_digits_and_stable() {
        let h = hash_of(BASE);
        assert_eq!(h.len(), 16);
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(h, hash_of(BASE));
    }

    #[test]
    fn a_renamed_handler_moves_it() {
        assert!(changed("on call cents()", "on call total()"));
    }

    #[test]
    fn a_changed_parameter_type_moves_it() {
        assert!(changed(
            "qty: Int) -> Effect[()]",
            "qty: Int64) -> Effect[()]"
        ));
    }

    #[test]
    fn a_timer_and_its_payload_move_it() {
        let with = |params: &str| {
            let timer = format!(
                "    on timer expire({params}) -> Effect[()] {{\n        Effect.pure(())\n    }}\n}}\n"
            );
            let end = BASE.rfind("}\n").expect("the agent's end");
            hash_of(&[&BASE[..end], &timer].concat())
        };
        assert_ne!(with(""), hash_of(BASE));
        assert_ne!(with(""), with("sku: String"));
        assert_ne!(with("sku: String"), with("sku: Int"));
        assert_eq!(with("sku: String"), with("sku: String"));
    }

    #[test]
    fn a_renamed_parameter_moves_it() {
        assert!(changed("sku: String, qty", "code: String, qty"));
    }

    #[test]
    fn a_changed_return_type_moves_it() {
        assert!(changed(
            "cents() -> Effect[Int]",
            "cents() -> Effect[String]"
        ));
    }

    #[test]
    fn a_changed_state_field_moves_it() {
        assert!(changed(
            "store ownerName: Cell[String]",
            "store ownerName: Cell[Int]"
        ));
        assert!(changed("store ownerName", "store owner"));
    }

    #[test]
    fn a_changed_key_type_moves_it() {
        assert!(changed("key id: String", "key id: Int"));
    }

    #[test]
    fn a_changed_storage_annotation_moves_it() {
        assert!(changed("@ttl(5.minutes)", "@ttl(10.minutes)"));
    }

    #[test]
    fn a_migrate_body_edit_moves_it() {
        assert!(changed("old.total * 100", "old.total * 10"));
        assert!(changed("migrate from 1", "migrate from 2"));
    }

    #[test]
    fn an_invariant_edit_moves_it() {
        assert!(changed("totalCents >= 0", "totalCents >= 1"));
    }

    #[test]
    fn a_handler_body_edit_does_not_move_it() {
        assert!(!changed(
            "totalCents := totalCents + qty",
            "totalCents := totalCents + qty + 1"
        ));
        assert!(!changed(
            "        totalCents\n    }",
            "        totalCents * 2\n    }"
        ));
    }

    #[test]
    fn comments_and_formatting_do_not_move_it() {
        assert!(!changed("// carry the owner across", "// a different note"));
        assert!(!changed(
            "ownerName := old.owner",
            "ownerName   :=   old.owner"
        ));
        assert!(!changed(
            "on call cents()",
            "--- the total\n    on call cents()"
        ));
    }

    #[test]
    fn a_store_initialiser_moves_it() {
        assert!(changed(
            "store totalCents: Cell[Int] @ttl(5.minutes)",
            "store totalCents: Cell[Int] @ttl(5.minutes) = 7"
        ));
    }

    #[test]
    fn handler_order_does_not_move_it() {
        let reordered = BASE.replace(
            "    on call cents() -> Effect[Int] {\n        totalCents\n    }\n\n",
            "",
        );
        let reordered = reordered.replace(
            "        Effect.pure(())\n    }\n}",
            "        Effect.pure(())\n    }\n\n    on call cents() -> Effect[Int] {\n        totalCents\n    }\n}",
        );
        assert_ne!(reordered, BASE);
        assert_eq!(hash_of(BASE), hash_of(&reordered));
    }
}
