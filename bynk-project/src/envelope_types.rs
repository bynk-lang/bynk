//! The envelope-refinement track (S5): the record type an actor's `envelope` clauses declare.
//!
//! `actor GitHub { …, envelope event: String = Header("X-GitHub-Event") }` declares
//!
//! ```text
//! type GitHubEnvelope = { @name("X-GitHub-Event") event: String }
//! ```
//!
//! added to the declaring context when a file is read, so the record's codec, its refinements and
//! its `400`s are the ones a typed `headers` record has (ADR 0932), and a test case can write a
//! value of it. It is built as a syntax tree, not as text: every span is one of the author's, so an
//! error in a field's type points at the clause. The type's own name points at the first clause's
//! `envelope` keyword.

use bynk_syntax::ast::{
    ActorDecl, Annotation, AnnotationArg, CommonsItem, Doc, DocForm, Ident, RecordBody,
    RecordField, SourceUnit, Trivia, TypeBody, TypeDecl,
};
use bynk_syntax::span::Span;

/// What the generated type's documentation begins with.
pub const GENERATED_MARKER: &str = "Generated for the envelope of actor";

/// Add each envelope's record type to `unit`, when it is a context that declares one. A name the
/// context already takes, or a field declared twice, is reported as it is for a record the author
/// wrote.
pub fn add_envelope_types(unit: &mut SourceUnit) {
    let SourceUnit::Context(ctx) = unit else {
        return;
    };
    let added: Vec<CommonsItem> = ctx
        .items
        .iter()
        .filter_map(|i| i.as_actor())
        .filter(|a| !a.envelope.is_empty())
        .map(|a| CommonsItem::Type(envelope_type(a)))
        .collect();
    ctx.items.extend(added);
}

/// The span of a clause's `envelope` keyword.
fn keyword_span(clause: Span) -> Span {
    Span::new_in(clause.file, clause.start, clause.start + "envelope".len())
}

fn envelope_type(actor: &ActorDecl) -> TypeDecl {
    let keyword = keyword_span(actor.envelope[0].span);
    let mut fields: Vec<RecordField> = Vec::new();
    for f in &actor.envelope {
        let at = f.source_arg.span;
        fields.push(RecordField {
            // Only a header's name is a wire name; the checker refuses any other argument.
            annotations: f
                .header()
                .map(|_| Annotation {
                    name: Ident {
                        name: "name".to_string(),
                        span: f.source.span,
                    },
                    args: vec![AnnotationArg {
                        label: None,
                        value: f.source_arg.clone(),
                        span: at,
                        from_const: None,
                        element_consts: Vec::new(),
                    }],
                    span: at,
                })
                .into_iter()
                .collect(),
            name: f.name.clone(),
            type_ref: f.type_ref.clone(),
            refinement: None,
            replaces: None,
            init: None,
            span: f.span,
            documentation: f.documentation.clone(),
            trivia: Trivia::default(),
        });
    }
    TypeDecl {
        name: Ident {
            name: actor.envelope_type_name(),
            span: keyword,
        },
        type_params: Vec::new(),
        body: TypeBody::Record(RecordBody {
            fields,
            span: keyword,
            trailing_comments: Vec::new(),
        }),
        derives: Vec::new(),
        derives_kw: None,
        documentation: Some(Doc {
            text: format!(
                "{GENERATED_MARKER} `{}`: the request headers its handlers read.",
                actor.name.name
            ),
            form: DocForm::Block,
        }),
        annotations: Vec::new(),
        private: None,
        span: keyword,
        trivia: Trivia::default(),
    }
}
