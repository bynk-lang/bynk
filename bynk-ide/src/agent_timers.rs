//! #5733: the editor surfaces of an agent's timers.
//!
//! - hover on the `timer` of `on timer`, on the `timers` of `self.timers`, on `after`, `at` and `cancel`,
//!   and on a case's `fire` (a timer's own name hovers from the index, as an operation's does);
//! - completion of `timer` after `on` in an agent, of `timers` after `self.`, of the agent's timers after
//!   `self.timers.`, of the operations after `self.timers.<name>(…).`, and of `fire` in a case;
//! - signature help for a timer's payload and its operation;
//! - the `keyword` semantic token of `timer` and `fire`.
//!
//! `timer`, `timers` and `fire` are ordinary names elsewhere, so each of these answers only in the shape
//! that makes the word mean something. All read the token stream, so they work in a buffer that does
//! not parse yet.

use std::collections::HashMap;
use std::path::PathBuf;

use bynk_syntax::lexer::{Token, TokenKind, tokenize};
use bynk_syntax::span::Span;

use crate::completion::{Completion, CompletionKind, innermost_open_brace, word_before_brace};

/// What the `timer` of `on timer` hovers as.
const TIMER_DOC: &str = "```bynk\non timer <name>(<payload>) -> Effect[()] { … }\n```\n\n\
Work this instance does later. A handler of the agent schedules it with \
`self.timers.<name>(<payload>).after(<Duration>)`, and the runtime runs it when it is due, in the same \
instance, with the agent's `store` fields. Nothing can call a timer.\n\n\
Each parameter is of a type a `Map` key can have: the timer's name and payload together name one \
pending timer.\n\n\
**At least once.** A firing whose handler faults changes nothing and is tried again, so write the \
handler to give the same result when it runs twice.";

/// What the `timers` of `self.timers` hovers as.
const TIMERS_DOC: &str = "```bynk\nself.timers.<name>(<payload>)\n```\n\n\
This instance's timers. The name and payload pick one: `.after(<Duration>)` and `.at(<Instant>)` \
schedule it, moving it if it is already pending, and `.cancel()` stops it. The change is stored when \
the handler commits, so a handler that faults schedules nothing.";

/// The operations on a timer: the name, its signature, and what it does.
const OPERATIONS: &[(&str, &str, &str)] = &[
    (
        "after",
        "after(delay: Duration) -> Effect[()]",
        "Schedules the timer `delay` from now, by `Clock` time. A timer already pending with the same \
         payload moves to the new time.",
    ),
    (
        "at",
        "at(due: Instant) -> Effect[()]",
        "Schedules the timer for `due`; a time in the past is due at once. A timer already pending with \
         the same payload moves to the new time.",
    ),
    (
        "cancel",
        "cancel() -> Effect[()]",
        "Stops the pending timer with this payload. Nothing happens when there is none.",
    ),
];

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word<'s>(source: &'s str, tokens: &[Token], i: usize) -> Option<&'s str> {
    source.get(tokens.get(i)?.span.start..tokens.get(i)?.span.end)
}

/// The token before `i`, comments aside.
fn before(tokens: &[Token], i: usize) -> Option<usize> {
    (0..i).rev().find(|&k| tokens[k].kind != TokenKind::Comment)
}

/// Whether token `i` is the `timer` of `on timer <name>`.
fn is_timer_keyword(source: &str, tokens: &[Token], i: usize) -> bool {
    word(source, tokens, i) == Some("timer")
        && tokens[i].kind == TokenKind::Ident
        && before(tokens, i).is_some_and(|k| tokens[k].kind == TokenKind::On)
}

/// Whether token `i` is the `fire` of a case's `fire <Agent>(…)`: a name followed by another on its line,
/// which no expression continues with.
fn is_fire_keyword(source: &str, tokens: &[Token], i: usize) -> bool {
    word(source, tokens, i) == Some("fire")
        && tokens[i].kind == TokenKind::Ident
        && tokens.get(i + 1).is_some_and(|next| {
            next.kind == TokenKind::Ident
                && !source[tokens[i].span.end..next.span.start].contains('\n')
        })
}

/// The spans of each `timer` of an `on timer` handler and each `fire` of a case, for the `keyword`
/// semantic token.
pub fn timer_keyword_spans(source: &str) -> Vec<Span> {
    let Ok(tokens) = tokenize(source) else {
        return Vec::new();
    };
    (0..tokens.len())
        .filter(|&i| is_timer_keyword(source, &tokens, i) || is_fire_keyword(source, &tokens, i))
        .map(|i| tokens[i].span)
        .collect()
}

/// One timer as declared: its name and its parameters as written.
struct TimerHeader {
    name: String,
    params: String,
}

/// The timers `agent` declares in `source`, in order.
fn timers_of(source: &str, agent: &str) -> Vec<TimerHeader> {
    let Ok(tokens) = tokenize(source) else {
        return Vec::new();
    };
    (0..tokens.len())
        .filter(|&i| is_timer_keyword(source, &tokens, i))
        .filter(|&i| agent_before(source, &tokens, i) == Some(agent))
        .filter_map(|i| {
            let name = word(source, &tokens, i + 1)?.to_string();
            if tokens.get(i + 2)?.kind != TokenKind::LParen {
                return None;
            }
            let mut depth = 0usize;
            let close = tokens[i + 2..].iter().find(|t| {
                match t.kind {
                    TokenKind::LParen => depth += 1,
                    TokenKind::RParen => depth -= 1,
                    _ => {}
                }
                depth == 0
            })?;
            let written = &source[tokens[i + 2].span.end..close.span.start];
            let params = written.split_whitespace().collect::<Vec<_>>().join(" ");
            Some(TimerHeader {
                name,
                params: params.trim_end_matches(',').to_string(),
            })
        })
        .collect()
}

/// The agent whose header most recently precedes token `i`, when no other declaration with handlers
/// comes between them.
fn agent_before<'s>(source: &'s str, tokens: &[Token], i: usize) -> Option<&'s str> {
    let header = (0..i)
        .rev()
        .find(|&k| matches!(word(source, tokens, k), Some("agent" | "service")))?;
    (word(source, tokens, header) == Some("agent"))
        .then(|| word(source, tokens, header + 1))
        .flatten()
}

/// The agent around `offset`, read as [`agent_before`] does.
fn agent_at(text: &str, offset: usize) -> Option<String> {
    let tokens = tokenize(text).ok()?;
    let i = tokens
        .iter()
        .position(|t| t.span.start >= offset)
        .unwrap_or(tokens.len());
    agent_before(text, &tokens, i).map(str::to_string)
}

/// The timers of `agent`, from the buffer or the project's other files.
fn project_timers(
    agent: &str,
    doc_text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> Vec<TimerHeader> {
    let own = timers_of(doc_text, agent);
    if !own.is_empty() {
        return own;
    }
    files
        .into_iter()
        .flat_map(HashMap::values)
        .map(|text| timers_of(text, agent))
        .find(|found| !found.is_empty())
        .unwrap_or_default()
}

/// Whether `timer` is offered after `on` at `offset`: directly inside an agent's braces.
pub fn offers_timer_handler(text: &str, offset: usize) -> bool {
    innermost_open_brace(text, offset).is_some_and(|open| {
        let header = text[..open].trim_end();
        let name = word_before_brace(text, open);
        let rest = header[..header.len() - name.len()].trim_end();
        // `agent New replaces Old {` as well as `agent Name {`.
        rest.ends_with("agent")
            || rest.strip_suffix("replaces").is_some_and(|r| {
                r.trim_end()
                    .trim_end_matches(is_ident)
                    .trim_end()
                    .ends_with("agent")
            })
    })
}

/// The completion for `timer` after `on`, as the handler kinds are offered.
pub fn timer_handler_candidate() -> Completion {
    Completion::item(
        "timer",
        CompletionKind::Keyword,
        Some("handler kind: work this instance does later".to_string()),
    )
}

/// What stands before a cursor in a timer expression.
#[derive(Debug, PartialEq, Eq)]
enum Site {
    /// `self.<cursor>`
    Own,
    /// `self.timers.<cursor>`
    Timer,
    /// `self.timers.<name>(…).<cursor>`, or its operation's name.
    Operation,
    /// `fire <Agent>(…).<cursor>`, with the agent's name.
    Fire(String),
}

/// `head` without its last `(…)` group.
fn without_call(head: &str) -> Option<&str> {
    let head = head.trim_end();
    if !head.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    for (i, c) in head.char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&head[..i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// `head` without `word` at its end, when `word` is a whole name there.
fn without_word<'s>(head: &'s str, word: &str) -> Option<&'s str> {
    head.trim_end()
        .strip_suffix(word)
        .filter(|rest| !rest.ends_with(is_ident))
}

/// Read what the member name at the end of `text` belongs to.
fn site(text: &str) -> Option<Site> {
    let head = text
        .trim_end_matches(is_ident)
        .trim_end()
        .strip_suffix('.')?;
    if without_word(head, "self").is_some() {
        return Some(Site::Own);
    }
    let on_timers = |head: &str| {
        without_word(head, "timers")
            .and_then(|r| r.trim_end().strip_suffix('.'))
            .is_some_and(|r| without_word(r, "self").is_some())
    };
    if on_timers(head) {
        return Some(Site::Timer);
    }
    let callee = without_call(head)?;
    let rest = callee.trim_end_matches(is_ident);
    if rest.trim_end().strip_suffix('.').is_some_and(on_timers) {
        return Some(Site::Operation);
    }
    let agent = &callee[rest.len()..];
    // A `system` case names the context too: `fire shop.Basket("b1").`.
    let context = rest.trim_end_matches(|c| is_ident(c) || c == '.');
    let owner = if rest.ends_with('.') { context } else { rest };
    (!agent.is_empty() && without_word(owner, "fire").is_some())
        .then(|| Site::Fire(agent.to_string()))
}

fn timer_items(timers: Vec<TimerHeader>) -> Vec<Completion> {
    timers
        .into_iter()
        .map(|t| {
            let detail = format!("on timer {}({})", t.name, t.params);
            Completion::item(t.name, CompletionKind::Member, Some(detail))
        })
        .collect()
}

/// The members a timer expression offers at the end of `line_prefix`. `None` anywhere else.
pub fn timer_member_candidates(
    line_prefix: &str,
    doc_text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> Option<Vec<Completion>> {
    match site(line_prefix)? {
        // Offered only in a document that declares a timer: the feature is behind a gate.
        Site::Own => declares_timer(doc_text).then(|| {
            vec![Completion::item(
                "timers",
                CompletionKind::Member,
                Some("this instance's timers: schedule, move or cancel one".to_string()),
            )]
        }),
        Site::Timer => Some(timer_items(
            line_agent(line_prefix, doc_text)
                .map_or_else(|| all_timers(doc_text), |agent| timers_of(doc_text, &agent)),
        )),
        Site::Operation => Some(
            OPERATIONS
                .iter()
                .map(|(name, signature, doc)| {
                    let mut item = Completion::item(
                        *name,
                        CompletionKind::Member,
                        Some((*signature).to_string()),
                    );
                    item.documentation = Some((*doc).to_string());
                    item
                })
                .collect(),
        ),
        Site::Fire(agent) => Some(timer_items(project_timers(&agent, doc_text, files))),
    }
}

/// The agent the line being completed is in. The line is found by its text; when two agents hold the same
/// line, `None`, and every timer of the document is offered.
fn line_agent(line_prefix: &str, doc_text: &str) -> Option<String> {
    let mut agents = Vec::new();
    let mut start = 0;
    for line in doc_text.split_inclusive('\n') {
        if line.starts_with(line_prefix) {
            agents.push(agent_at(doc_text, start));
        }
        start += line.len();
    }
    agents.dedup();
    match agents.as_slice() {
        [one] => one.clone(),
        _ => None,
    }
}

fn declares_timer(source: &str) -> bool {
    tokenize(source)
        .is_ok_and(|tokens| (0..tokens.len()).any(|i| is_timer_keyword(source, &tokens, i)))
}

fn all_timers(source: &str) -> Vec<TimerHeader> {
    let Ok(tokens) = tokenize(source) else {
        return Vec::new();
    };
    let mut agents: Vec<&str> = (0..tokens.len())
        .filter(|&i| is_timer_keyword(source, &tokens, i))
        .filter_map(|i| agent_before(source, &tokens, i))
        .collect();
    agents.dedup();
    agents
        .into_iter()
        .flat_map(|agent| timers_of(source, agent))
        .collect()
}

/// The callee of a timer expression's call, for signature help: `before` is the text up to the call's `(`.
/// `self.timers.<name>`, `self.timers.<name>().<operation>` or `fire <Agent>().<name>`, preceded by the
/// agent the cursor is in. `None` when the call is no part of one.
pub fn timer_callee(before: &str) -> Option<String> {
    let member = &before[before.trim_end_matches(is_ident).len()..];
    if member.is_empty() {
        return None;
    }
    match site(before)? {
        Site::Own => None,
        Site::Timer => Some(format!("{}!{member}", agent_at(before, before.len())?)),
        Site::Operation => Some(format!("!{member}")),
        Site::Fire(agent) => Some(format!("{agent}!{member}")),
    }
}

/// The signature label of a callee [`timer_callee`] built.
pub fn timer_label(
    callee: &str,
    doc_text: &str,
    files: Option<&HashMap<PathBuf, String>>,
) -> Option<String> {
    let (agent, member) = callee.split_once('!')?;
    if agent.is_empty() {
        return OPERATIONS
            .iter()
            .find(|(name, _, _)| *name == member)
            .map(|(_, signature, _)| (*signature).to_string());
    }
    project_timers(agent, doc_text, files)
        .into_iter()
        .find(|t| t.name == member)
        .map(|t| format!("{}({})", t.name, t.params))
}

/// Hover on a word of the timer surface, `None` where the word means something else.
pub fn describe_timer_at(source: &str, offset: usize) -> Option<String> {
    let tokens = tokenize(source).ok()?;
    let i = tokens
        .iter()
        .position(|t| t.span.start <= offset && offset < t.span.end)?;
    if is_timer_keyword(source, &tokens, i) {
        return Some(TIMER_DOC.to_string());
    }
    if is_fire_keyword(source, &tokens, i) {
        let doc = bynk_syntax::keywords::CONTEXTUAL_KEYWORDS
            .iter()
            .find(|k| k.word == "fire")
            .map(|k| k.meaning)
            .unwrap_or_default();
        return Some(format!(
            "```bynk\nfire <Agent(key)>.<timer>(<payload>)\n```\n\n{doc}\n\nA pending timer with the same payload is used up. The case fails when the handler faults."
        ));
    }
    let name = word(source, &tokens, i)?;
    match site(&source[..tokens[i].span.end])? {
        Site::Own if name == "timers" => Some(TIMERS_DOC.to_string()),
        Site::Operation => OPERATIONS
            .iter()
            .find(|(op, _, _)| *op == name)
            .map(|(_, signature, doc)| format!("```bynk\n{signature}\n```\n\n{doc}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "context shop\n\nagent Basket {\n  key id: String\n  store lines: Map[String, Int]\n\n  on call add(order: String) -> Effect[()] {\n    do self.timers.expire(order).after(30.minutes)\n  }\n\n  on timer expire(order: String) -> Effect[()] {\n    do lines.remove(order)\n  }\n\n  on \n}\n\nagent Other {\n  key id: String\n  on timer tick() -> Effect[()] { () }\n}\n\nservice web from http {\n  on \n}\n";
    const CASE: &str = "suite shop {\n  case \"c\" {\n    fire Basket(\"b1\").expire(\"o1\")\n    let fire = 1\n    expect fire == 1\n  }\n}\n";

    fn labels(items: Option<Vec<Completion>>) -> Vec<String> {
        items
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.label)
            .collect()
    }

    fn hover(src: &str, needle: &str, inside: usize) -> Option<String> {
        describe_timer_at(src, src.find(needle).unwrap() + inside)
    }

    #[test]
    fn the_words_hover_only_in_their_own_shape() {
        assert!(
            hover(DOC, "timer expire", 1)
                .unwrap()
                .contains("At least once")
        );
        assert!(
            hover(DOC, "timers.expire", 1)
                .unwrap()
                .contains("self.timers")
        );
        assert!(
            hover(DOC, "after(30", 1)
                .unwrap()
                .contains("after(delay: Duration)")
        );
        assert!(
            hover(CASE, "fire Basket", 1)
                .unwrap()
                .contains("fire <Agent(key)>")
        );
        // An ordinary name spelled the same way keeps its own hover.
        assert!(hover(CASE, "fire = 1", 1).is_none());
        assert!(hover(CASE, "fire == 1", 1).is_none());
        assert!(hover("fn f(timer: Int) -> Int { timer }", "timer:", 1).is_none());
        assert!(hover("let x = other.timers", "timers", 1).is_none());
        assert!(hover("let x = b.at(1)", "at(1)", 1).is_none());
        // The timer's own name is the index's to describe.
        assert!(hover(DOC, "expire(order).after", 1).is_none());
    }

    #[test]
    fn completion_follows_the_expression() {
        let own = |line: &str| labels(timer_member_candidates(line, DOC, None));
        assert_eq!(own("    self."), ["timers"]);
        assert_eq!(own("    do self.ti"), ["timers"]);
        assert_eq!(own("    do self.timers."), ["expire"]);
        assert_eq!(
            own("    do self.timers.expire(order)."),
            ["after", "at", "cancel"]
        );
        assert_eq!(
            own("    do self.timers.expire(f(order, 1)).ca"),
            ["after", "at", "cancel"]
        );
        assert!(own("    myself.").is_empty());
        assert!(own("    b.timers.").is_empty());
        // Nothing is offered where no timer is declared.
        assert!(timer_member_candidates("    self.", "agent A { key id: String }", None).is_none());
        // In a suite the timers come from the project.
        let files = HashMap::from([(PathBuf::from("shop.bynk"), DOC.to_string())]);
        let fired = timer_member_candidates("    fire Basket(\"b1\").", CASE, Some(&files));
        assert_eq!(labels(fired), ["expire"]);
        let qualified =
            timer_member_candidates("    fire my.shop.Basket(\"b1\").ex", CASE, Some(&files));
        assert_eq!(labels(qualified), ["expire"]);
        assert!(timer_member_candidates("    do Basket(\"b1\").", CASE, Some(&files)).is_none());
    }

    #[test]
    fn a_timer_handler_is_offered_in_an_agent_only() {
        let at = |needle: &str| DOC.find(needle).unwrap() + needle.len();
        assert!(offers_timer_handler(DOC, at("}\n\n  on ")));
        assert!(!offers_timer_handler(DOC, at("from http {\n  on ")));
        assert!(!offers_timer_handler(DOC, at("do lines.")));
        let renamed = "agent New replaces Old {\n  on ";
        assert!(offers_timer_handler(renamed, renamed.len()));
    }

    #[test]
    fn signatures_name_the_payload_and_the_operation() {
        let label = |head: &str| {
            let callee = timer_callee(head)?;
            timer_label(&callee, DOC, None)
        };
        let until = |needle: &str| &DOC[..DOC.find(needle).unwrap() + needle.len()];
        assert_eq!(
            label(until("do self.timers.expire")).as_deref(),
            Some("expire(order: String)")
        );
        assert_eq!(
            label(until("do self.timers.expire(order).after")).as_deref(),
            Some("after(delay: Duration) -> Effect[()]")
        );
        assert_eq!(
            label("fire Basket(\"b1\").expire").as_deref(),
            Some("expire(order: String)")
        );
        assert!(label("do Basket(\"b1\").add").is_none());
        assert!(label("self.erase").is_none());
    }

    #[test]
    fn both_keywords_are_tokens() {
        let words = |src: &str| {
            timer_keyword_spans(src)
                .into_iter()
                .map(|s| src[s.start..s.end].to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(words(DOC), ["timer", "timer"]);
        assert_eq!(words(CASE), ["fire"]);
    }
}
