//! #5191: the structural type a lock records for a stored field, parsed.
//!
//! `bynk.schema.lock` keeps each agent field's type as the string
//! [`canon_storage_type`](crate::contract::canon_storage_type) renders: structural (names erased,
//! recursion closed by a positional `@N`, refinements stripped), and sorted (record fields, sum variants
//! and a payload's fields by their wire names). A typed `seed` is checked against that shape, so it is
//! parsed here into a [`StructTy`] that [`StructTy::render`] writes back byte for byte.
//!
//! ```text
//! type    := base | "()" | "List[" type "]" | "Set[" type "]" | "Option[" type "]"
//!          | "Result[" type ", " type "]" | "Map[" type ", " type "]"
//!          | record | sum | "@" digits | name | type "[" type ("," type)* "]"
//! record  := "{" [ key ": " type ("," key ": " type)* ] "}"
//! sum     := "|" [ "#" discriminator "|" ] [ variant ("|" variant)* ]
//! variant := name [ "(" key ": " type ("," key ": " type)* ")" ]
//! ```
//!
//! The trailing `[...]` of the last alternative is a generic instance: the declaration's body is
//! expanded with its parameters substituted, and the arguments follow it. `name` is a type the
//! declaring unit's table did not hold (a name with nothing to expand). A field's `ty` is one `type`
//! for a `Cell` and `K, V` for a `store Map`, which [`parse_list`] reads.
//!
//! A key, variant or discriminator name is read up to the next structural character: the parser stops a
//! name at any of `:` `,` `|` `(` `)` `[` `]` `{` `}` or a space. The renderer does not escape, so a wire
//! name (`@name`, `@discriminator`) that holds one of them is **ambiguous**: `@name("a: Int, b")` on a
//! `String` field renders `{a: Int, b: String}`, which reads back as two fields; a variant `@name("A|B")`
//! reads back as two variants; a discriminator `k|X` as the discriminator `k` and a variant `X`. The
//! parser cannot tell such a string from the shape it resembles, so it does not refuse it; whoever
//! relies on the parsed shape must refuse such a name where the declaration is in hand (a typed `seed`
//! does, and points to `raw`). A wire name changed since the version a lock snapshot records is not
//! caught that way. Nesting is bounded ([`MAX_DEPTH`]), so a hostile lock cannot overflow the stack.

/// How deeply the types of a lock string may nest, past which [`parse`] refuses it.
pub const MAX_DEPTH: usize = 256;

use bynk_syntax::ast::BaseType;

/// A stored field's type, structurally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructTy {
    /// `String`, `Int`, `Float`, `Bool`, `Duration`, `Instant`, `Bytes`, `Decimal`: the stored bytes of a
    /// refined or opaque type are its base's, so those render as the base.
    Base(BaseType),
    /// `()`.
    Unit,
    List(Box<StructTy>),
    Set(Box<StructTy>),
    Option(Box<StructTy>),
    Result(Box<StructTy>, Box<StructTy>),
    Map(Box<StructTy>, Box<StructTy>),
    /// `{key: type, …}`, in the order rendered (sorted by key).
    Record(Vec<(String, StructTy)>),
    /// `|variant|variant(key: type, …)`, in the order rendered (sorted by name).
    Sum {
        /// `#key`: the sum's own discriminator, `None` for the default `kind`.
        discriminator: Option<String>,
        variants: Vec<Variant>,
    },
    /// `@N`: the record or sum `N` enclosing ones out.
    Back(usize),
    /// A named type with no declaration to expand, rendered as the name alone.
    Named(String),
    /// A generic instance: the expanded declaration and its arguments.
    Generic(Box<StructTy>, Vec<StructTy>),
}

/// One variant of a [`StructTy::Sum`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    /// The payload's fields by wire name, in the order rendered; empty for a payloadless variant.
    pub payload: Vec<(String, StructTy)>,
}

/// Why a type string could not be read, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructTyError {
    /// The byte offset in the string.
    pub at: usize,
    pub message: String,
}

impl std::fmt::Display for StructTyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at byte {})", self.message, self.at)
    }
}

impl std::error::Error for StructTyError {}

/// Parse one stored type, such as a `Cell` field's `ty`.
pub fn parse(s: &str) -> Result<StructTy, StructTyError> {
    let mut p = Parser { s, at: 0, depth: 0 };
    let ty = p.ty()?;
    p.end()?;
    Ok(ty)
}

/// Parse the `, `-separated types of a `store Map` field's `ty` (`K, V`), or any list of them.
pub fn parse_list(s: &str) -> Result<Vec<StructTy>, StructTyError> {
    let mut p = Parser { s, at: 0, depth: 0 };
    let mut out = vec![p.ty()?];
    while p.eat(",") {
        p.spaces();
        out.push(p.ty()?);
    }
    p.end()?;
    Ok(out)
}

impl StructTy {
    /// The string form the lock records: [`parse`]'s inverse.
    pub fn render(&self) -> String {
        match self {
            StructTy::Base(b) => b.name().to_string(),
            StructTy::Unit => "()".to_string(),
            StructTy::List(t) => format!("List[{}]", t.render()),
            StructTy::Set(t) => format!("Set[{}]", t.render()),
            StructTy::Option(t) => format!("Option[{}]", t.render()),
            StructTy::Result(t, e) => format!("Result[{}, {}]", t.render(), e.render()),
            StructTy::Map(k, v) => format!("Map[{}, {}]", k.render(), v.render()),
            StructTy::Record(fields) => format!("{{{}}}", render_fields(fields)),
            StructTy::Sum {
                discriminator,
                variants,
            } => {
                let mut out = String::from("|");
                if let Some(d) = discriminator {
                    out.push_str(&format!("#{d}|"));
                }
                let parts: Vec<String> = variants
                    .iter()
                    .map(|v| {
                        if v.payload.is_empty() {
                            v.name.clone()
                        } else {
                            format!("{}({})", v.name, render_fields(&v.payload))
                        }
                    })
                    .collect();
                out.push_str(&parts.join("|"));
                out
            }
            StructTy::Back(n) => format!("@{n}"),
            StructTy::Named(n) => n.clone(),
            StructTy::Generic(head, args) => {
                let args: Vec<String> = args.iter().map(StructTy::render).collect();
                format!("{}[{}]", head.render(), args.join(", "))
            }
        }
    }
}

fn render_fields(fields: &[(String, StructTy)]) -> String {
    fields
        .iter()
        .map(|(k, t)| format!("{k}: {}", t.render()))
        .collect::<Vec<_>>()
        .join(", ")
}

struct Parser<'a> {
    s: &'a str,
    at: usize,
    /// How many `ty()` calls are open.
    depth: usize,
}

impl Parser<'_> {
    fn err<T>(&self, message: impl Into<String>) -> Result<T, StructTyError> {
        Err(StructTyError {
            at: self.at,
            message: message.into(),
        })
    }

    fn rest(&self) -> &str {
        &self.s[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, token: &str) -> bool {
        if self.rest().starts_with(token) {
            self.at += token.len();
            true
        } else {
            false
        }
    }

    fn spaces(&mut self) {
        while self.rest().starts_with(' ') {
            self.at += 1;
        }
    }

    fn expect(&mut self, token: &str) -> Result<(), StructTyError> {
        if self.eat(token) {
            Ok(())
        } else {
            self.err(format!("expected `{token}`"))
        }
    }

    fn end(&self) -> Result<(), StructTyError> {
        if self.at == self.s.len() {
            Ok(())
        } else {
            self.err(format!("unexpected `{}`", self.rest()))
        }
    }

    /// A name: up to the next structural character.
    fn word(&mut self) -> String {
        let len = self
            .rest()
            .find([':', ',', '|', '(', ')', '[', ']', '{', '}', ' '])
            .unwrap_or(self.rest().len());
        let word = self.rest()[..len].to_string();
        self.at += len;
        word
    }

    fn ty(&mut self) -> Result<StructTy, StructTyError> {
        if self.depth >= MAX_DEPTH {
            return self.err(format!("a type nests more than {MAX_DEPTH} deep"));
        }
        self.depth += 1;
        let ty = self.ty_inner();
        self.depth -= 1;
        ty
    }

    fn ty_inner(&mut self) -> Result<StructTy, StructTyError> {
        self.spaces();
        let head = match self.peek() {
            Some('{') => self.record()?,
            Some('|') => self.sum()?,
            Some('@') => {
                self.at += 1;
                let digits = self.word();
                // Digits only: `parse` alone would admit `+1`.
                match digits.parse::<usize>() {
                    // `@N` counts enclosing types from 1: `@0` names none.
                    Ok(n) if n > 0 && digits.bytes().all(|b| b.is_ascii_digit()) => {
                        StructTy::Back(n)
                    }
                    _ => return self.err("`@` takes a number from 1"),
                }
            }
            Some('(') => {
                self.at += 1;
                self.expect(")")?;
                StructTy::Unit
            }
            Some(_) => {
                let at = self.at;
                let name = self.word();
                if name.is_empty() {
                    self.at = at;
                    return self.err("expected a type");
                }
                // A container takes its arguments directly: `List[T]`.
                if self.peek() == Some('[')
                    && let Some(arity) = container_arity(&name)
                {
                    self.at += 1;
                    let args = self.args()?;
                    if args.len() != arity {
                        return self.err(format!("`{name}` takes {arity} type argument(s)"));
                    }
                    return Ok(container(&name, args));
                }
                match BaseType::from_name(&name) {
                    Some(b) => StructTy::Base(b),
                    None => StructTy::Named(name),
                }
            }
            None => return self.err("expected a type"),
        };
        // A generic instance: the expanded declaration, then its arguments.
        if self.peek() == Some('[') {
            self.at += 1;
            let args = self.args()?;
            return Ok(StructTy::Generic(Box::new(head), args));
        }
        Ok(head)
    }

    /// `T, U]`: type arguments after the opening `[`, through the closing `]`.
    fn args(&mut self) -> Result<Vec<StructTy>, StructTyError> {
        let mut args = vec![self.ty()?];
        while self.eat(",") {
            args.push(self.ty()?);
        }
        self.expect("]")?;
        Ok(args)
    }

    /// `{key: type, …}` from the `{`.
    fn record(&mut self) -> Result<StructTy, StructTyError> {
        self.expect("{")?;
        let fields = self.fields("}")?;
        Ok(StructTy::Record(fields))
    }

    /// `key: type, …` through the closing delimiter.
    fn fields(&mut self, close: &str) -> Result<Vec<(String, StructTy)>, StructTyError> {
        let mut fields = Vec::new();
        self.spaces();
        if self.eat(close) {
            return Ok(fields);
        }
        loop {
            self.spaces();
            let key = self.word();
            if key.is_empty() {
                return self.err("expected a field name");
            }
            self.expect(":")?;
            let ty = self.ty()?;
            fields.push((key, ty));
            if self.eat(",") {
                continue;
            }
            self.expect(close)?;
            return Ok(fields);
        }
    }

    /// `|[#key|]variant|…` from the first `|`.
    fn sum(&mut self) -> Result<StructTy, StructTyError> {
        self.expect("|")?;
        let discriminator = if self.eat("#") {
            let key = self.word();
            self.expect("|")?;
            Some(key)
        } else {
            None
        };
        let mut variants = Vec::new();
        // An empty sum is a bare `|`; a variant list ends at the first character a variant cannot continue.
        if !matches!(self.peek(), Some(c) if !matches!(c, ',' | ')' | ']' | '}')) {
            return Ok(StructTy::Sum {
                discriminator,
                variants,
            });
        }
        loop {
            let name = self.word();
            if name.is_empty() {
                return self.err("expected a variant name");
            }
            let payload = if self.eat("(") {
                self.fields(")")?
            } else {
                Vec::new()
            };
            variants.push(Variant { name, payload });
            if !self.eat("|") {
                break;
            }
        }
        Ok(StructTy::Sum {
            discriminator,
            variants,
        })
    }
}

fn container_arity(name: &str) -> Option<usize> {
    match name {
        "List" | "Set" | "Option" => Some(1),
        "Result" | "Map" => Some(2),
        _ => None,
    }
}

fn container(name: &str, mut args: Vec<StructTy>) -> StructTy {
    let mut take = || Box::new(args.remove(0));
    match name {
        "List" => StructTy::List(take()),
        "Set" => StructTy::Set(take()),
        "Option" => StructTy::Option(take()),
        "Result" => {
            let t = take();
            StructTy::Result(t, take())
        }
        _ => {
            let k = take();
            StructTy::Map(k, take())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(s: &str) -> StructTy {
        let ty = parse(s).unwrap_or_else(|e| panic!("`{s}`: {e}"));
        assert_eq!(ty.render(), s, "`{s}` renders back as written");
        ty
    }

    fn base(b: BaseType) -> StructTy {
        StructTy::Base(b)
    }

    #[test]
    fn a_base_type_and_unit_read() {
        assert_eq!(round("String"), base(BaseType::String));
        assert_eq!(round("Int"), base(BaseType::Int));
        assert_eq!(round("Decimal"), base(BaseType::Decimal));
        assert_eq!(round("()"), StructTy::Unit);
    }

    #[test]
    fn a_container_reads_its_arguments() {
        assert_eq!(
            round("Option[String]"),
            StructTy::Option(Box::new(base(BaseType::String)))
        );
        assert_eq!(
            round("List[Option[Int]]"),
            StructTy::List(Box::new(StructTy::Option(Box::new(base(BaseType::Int)))))
        );
        assert_eq!(
            round("Map[Int, String]"),
            StructTy::Map(
                Box::new(base(BaseType::Int)),
                Box::new(base(BaseType::String))
            )
        );
        assert_eq!(
            round("Result[Int, String]"),
            StructTy::Result(
                Box::new(base(BaseType::Int)),
                Box::new(base(BaseType::String))
            )
        );
        round("Set[String]");
    }

    #[test]
    fn a_record_reads_its_fields_in_order() {
        let StructTy::Record(fields) = round("{qty: Int, sku: String}") else {
            panic!("a record")
        };
        assert_eq!(
            fields.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["qty", "sku"]
        );
        assert_eq!(round("{}"), StructTy::Record(Vec::new()));
        round("{items: List[{qty: Int, sku: String}], note: Option[String]}");
    }

    #[test]
    fn a_sum_reads_payloadless_and_payload_variants() {
        let StructTy::Sum {
            discriminator,
            variants,
        } = round("|Circle(radius: Float)|Dot|Rect(h: Int, w: Int)")
        else {
            panic!("a sum")
        };
        assert_eq!(discriminator, None);
        assert_eq!(
            variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            ["Circle", "Dot", "Rect"]
        );
        assert_eq!(variants[1].payload, Vec::new());
        assert_eq!(variants[2].payload.len(), 2);
        round("|Closed|Open");
    }

    #[test]
    fn a_sum_with_its_own_discriminator_reads() {
        let StructTy::Sum { discriminator, .. } = round("|#type|A|B(x: Int)") else {
            panic!("a sum")
        };
        assert_eq!(discriminator.as_deref(), Some("type"));
    }

    #[test]
    fn a_sum_inside_a_payload_or_a_field_ends_at_the_delimiter() {
        round("|A(x: |B|C)|D");
        round("{s: |A|B, t: Int}");
        round("List[|A|B(n: Int)]");
        round("Option[|A|B]");
        round("Map[String, |A|B]");
    }

    #[test]
    fn a_back_reference_and_a_generic_instance_read() {
        assert_eq!(round("@1"), StructTy::Back(1));
        round("{next: Option[@1], v: Int}");
        let ty = round("{items: List[Int]}[Int]");
        assert!(matches!(ty, StructTy::Generic(..)));
        assert_eq!(round("Foo"), StructTy::Named("Foo".to_string()));
    }

    #[test]
    fn a_store_map_field_reads_as_a_list_of_types() {
        let tys = parse_list("Int, {qty: Int, sku: String}").unwrap();
        assert_eq!(tys.len(), 2);
        assert_eq!(tys[0], base(BaseType::Int));
        assert!(matches!(tys[1], StructTy::Record(_)));
        assert_eq!(parse_list("String").unwrap().len(), 1);
    }

    #[test]
    fn a_malformed_string_is_refused_with_where() {
        for bad in [
            "", "{a: Int", "List[Int", "Map[Int]", "{: Int}", "@x", "Int Int", "List[]",
        ] {
            assert!(parse(bad).is_err(), "`{bad}` should not parse");
        }
        let e = parse("{a: Int").unwrap_err();
        assert_eq!(e.at, "{a: Int".len());
    }

    /// A wire name holding a structural character renders as the shape it resembles, so the parser
    /// reads it as that shape; a typed `seed` refuses such a name where the declaration is in hand.
    #[test]
    fn a_wire_name_with_a_structural_character_reads_as_the_shape_it_resembles() {
        // A field renamed `@name("a: Int, b")`, of type `String`.
        assert_eq!(
            round("{a: Int, b: String}"),
            StructTy::Record(vec![
                ("a".to_string(), base(BaseType::Int)),
                ("b".to_string(), base(BaseType::String)),
            ])
        );
        // A variant renamed `@name("A|B")`.
        let StructTy::Sum { variants, .. } = round("|A|B") else {
            panic!("a sum");
        };
        assert_eq!(variants.len(), 2);
        // A discriminator `@discriminator("k|X")` over a variant `V`.
        let StructTy::Sum {
            discriminator,
            variants,
        } = round("|#k|X|V")
        else {
            panic!("a sum");
        };
        assert_eq!(discriminator.as_deref(), Some("k"));
        assert_eq!(variants.len(), 2);
    }

    #[test]
    fn nesting_past_the_limit_is_refused() {
        let deep = |n: usize| format!("{}Int{}", "List[".repeat(n), "]".repeat(n));
        assert!(parse(&deep(MAX_DEPTH - 1)).is_ok());
        let err = parse(&deep(MAX_DEPTH + 44)).expect_err("too deep");
        assert!(err.message.contains("nests more than"), "{err}");
        // A deeply nested record or sum is bounded the same way.
        let record = format!("{}Int{}", "{a: ".repeat(300), "}".repeat(300));
        assert!(parse(&record).is_err());
    }

    #[test]
    fn a_back_reference_takes_ascii_digits_only() {
        assert_eq!(round("{next: Option[@1]}"), round("{next: Option[@1]}"));
        for bad in ["@+1", "@-1", "@", "@x", "@0"] {
            assert!(parse(bad).is_err(), "`{bad}` is not a back-reference");
        }
    }
}
