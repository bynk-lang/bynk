---
title: Complete grammar (appendix)
---
<!-- GENERATED FILE — do not edit by hand.
     Source: tree-sitter-bynk/src/grammar.json, via xtask/tests/docs_consistency/grammar_reference.rs.
     Regenerate with: BYNK_BLESS=1 cargo test -p xtask --test docs_consistency grammar_reference:: -->

The complete Bynk grammar, generated from the `tree-sitter-bynk` grammar. For the annotated, per-construct reference see [Syntax & grammar](/reference/grammar/).

**Notation.** `"x"` a literal token · `/x/` a regular expression · `( … )?` optional · `( … )*` zero or more · `( … )+` one or more · `a | b` choice · `ε` empty. Rule names are the readable display names (a leading `_` denotes an internal helper rule; trivial wrappers are collapsed). `doc_block` is an external token — a `--- … ---` documentation block.

```ebnf
source_file ::= (commons_decl | context_decl | adapter_decl | suite_decl)+ | item_fragment+ | expr_fragment
item_fragment ::= context_body_item | handler | store_field | key_decl
expr_fragment ::= statement+ expression? | expression
commons_decl ::= "commons" qualified_name ("for" "tests")? ("{" commons_body_item* "}" | commons_body_item*)
context_decl ::= "context" qualified_name ("{" context_body_item* "}" | context_body_item*)
adapter_decl ::= "adapter" qualified_name ("{" adapter_body_item* "}" | adapter_body_item*)
suite_decl ::= "suite" qualified_name ("as" ("unit" | "integration" | "system"))? ("{" test_body_item* "}" | test_body_item*)
qualified_name ::= identifier ("." identifier)*
commons_body_item ::= uses_decl | consumes_decl | type_decl | fn_decl | messages_decl | capability_decl | provider_decl | service_decl | agent_decl | actor_decl | event_decl | asset_decl | embed_decl | template_decl | const_decl
context_body_item ::= uses_decl | consumes_decl | exports_decl | type_decl | fn_decl | capability_decl | provider_decl | service_decl | agent_decl | actor_decl | messages_decl | event_decl | asset_decl | embed_decl | template_decl | const_decl | removed_agent_decl
adapter_body_item ::= binding_decl | uses_decl | consumes_decl | exports_decl | type_decl | fn_decl | capability_decl | provider_decl | service_decl | agent_decl | actor_decl | messages_decl | event_decl | asset_decl | embed_decl | template_decl | const_decl
test_body_item ::= uses_decl | consumes_decl | env_clause | stub_clause | fixture_decl | type_decl | const_decl | capability_decl | fn_decl | case | property_decl
uses_decl ::= "uses" qualified_name ("as" identifier | "{" (consumes_item ("," consumes_item)*)? ","? "}")?
consumes_decl ::= "consumes" qualified_name ("as" identifier | "{" (consumes_item ("," consumes_item)*)? ","? "}")?
consumes_item ::= identifier ("as" identifier)?
binding_decl ::= "binding" string_literal ("includes" "[" (string_literal ("," string_literal)*)? ","? "]")? ("requires" "{" (binding_requirement ("," binding_requirement)*)? ","? "}")?
binding_requirement ::= string_literal ":" string_literal
exports_decl ::= "exports" ("opaque" | "transparent" | "capability") "{" (identifier ("," identifier)*)? ","? "}"
type_param ::= identifier (":" identifier ("+" identifier)*)?
where_clause ::= "where" where_bound ("," where_bound)*
where_bound ::= identifier ":" identifier ("+" identifier)*
visibility_modifier ::= "private"
type_decl ::= store_annotation* visibility_modifier? "type" identifier ("[" type_param ("," type_param)* "]")? "=" type_body ("derives" identifier ("+" identifier)*)?
type_body ::= opaque_type | refined_type | refined_collection_type | record_type | sum_type | enum_type
opaque_type ::= "opaque" base_type ("where" refinement)? store_annotation*
refined_type ::= base_type ("where" refinement)? store_annotation*
refined_collection_type ::= generic_type_ref ("where" refinement)? store_annotation*
record_type ::= "{" (record_field ("," record_field)*)? ","? "}"
record_field ::= store_annotation* identifier ":" type_ref ("where" refinement)? store_annotation* ("replaces" identifier)? ("=" expression)?
event_decl ::= "event" identifier store_annotation* "=" record_type
asset_decl ::= visibility_modifier? "asset" identifier "=" string_literal ("at" string_literal)?
embed_decl ::= visibility_modifier? "embed" identifier "=" string_literal
template_decl ::= visibility_modifier? "template" identifier (":" type_ref)? "=" string_literal
fixture_decl ::= "fixture" identifier "=" string_literal
const_decl ::= visibility_modifier? "const" identifier ":" type_ref "=" expression
sum_type ::= sum_variant+ ("embeds" type_ref "as" constant_name ("," type_ref "as" constant_name)*)?
sum_variant ::= "|" variant_annotation* constant_name ("(" (variant_payload_field ("," variant_payload_field)*)? ","? ")")?
variant_payload_field ::= store_annotation* identifier ":" type_ref
enum_type ::= "enum" "{" (variant_annotation* constant_name ("," variant_annotation* constant_name)*)? ","? "}"
refinement ::= refinement_pred ("&&" refinement_pred)*
refinement_pred ::= pred_call | predicate_name
pred_call ::= predicate_name "(" (pred_arg ("," pred_arg)*)? ")"
predicate_name ::= "Matches" | "InRange" | "AtLeast" | "AtMost" | "MinLength" | "MaxLength" | "Length" | "NonNegative" | "Positive" | "NonEmpty" | "IsoDate" | "Cron"
pred_arg ::= "-"? number_literal | "-"? float_literal | "-"? decimal_literal | "-"? number_literal "." identifier | string_literal | identifier
base_type ::= "Int" | "String" | "Bool" | "Float" | "Duration" | "Instant" | "Bytes" | "Decimal"
type_ref ::= function_type_ref | base_type | unit_type | validation_error_type | generic_type_ref | applied_type_ref | qualified_type_ref | identifier
qualified_type_ref ::= identifier ("." identifier)+
applied_type_ref ::= identifier "[" type_ref ("," type_ref)* "]" | identifier ("." identifier)+ "[" type_ref ("," type_ref)* "]"
function_type_ref ::= (base_type | unit_type | validation_error_type | generic_type_ref | applied_type_ref | identifier | "(" type_ref ("," type_ref)* ","? ")") "->" type_ref
unit_type ::= "(" ")"
validation_error_type ::= "ValidationError"
generic_type_ref ::= ("Option" | "Effect" | "List" | "Set" | "Stream" | "Query" | "Connection" | "History") "[" type_ref "]" | "HttpResult" "[" type_ref ("," type_ref)? "]" | ("Result" | "Map") "[" type_ref "," type_ref "]"
fn_decl ::= visibility_modifier? "fn" (method_name | identifier) ("[" type_param ("," type_param)* "]")? "(" params? ")" "->" type_ref given_clause? where_clause? requires_clause* ensures_clause* block
method_name ::= identifier "." identifier
requires_clause ::= "requires" identifier ":" expression
ensures_clause ::= "ensures" identifier ":" expression
params ::= (self_param | param) ("," param)* ","?
self_param ::= "self"
param ::= identifier ":" type_ref
capability_decl ::= "capability" identifier ("{" capability_op* "}" | "=" identifier store_annotation*)
capability_op ::= "fn" identifier ("[" type_param ("," type_param)* "]")? "(" (param ("," param)*)? ","? ")" "->" type_ref store_annotation*
messages_decl ::= visibility_modifier? "messages" string_literal store_annotation* "{" message_entry* "}"
message_entry ::= string_literal "=>" string_literal ","?
provider_decl ::= "provides" identifier "=" identifier given_clause? ("{" provider_op* "}")?
provider_op ::= "fn" identifier "(" (param ("," param)*)? ","? ")" "->" type_ref block
service_decl ::= "service" identifier service_protocol? by_clause? given_clause? "{" cors_policy? security_policy? limits_policy? json_policy? errors_policy? delivery_policy? fallback_policy? (store_annotation* handler)* "}"
cors_policy ::= "cors" "{" (cors_field ","?)* "}"
cors_field ::= identifier ":" expression
security_policy ::= "security" "{" (security_field ","?)* "}"
security_field ::= identifier ":" expression
limits_policy ::= "limits" "{" (limits_field ","?)* "}"
limits_field ::= identifier ":" expression
json_policy ::= "json" "{" (json_field ","?)* "}"
json_field ::= identifier ":" expression
errors_policy ::= "errors" "{" (errors_field ","?)* "}"
errors_field ::= identifier ":" expression
delivery_policy ::= "delivery" "{" (delivery_field ","?)* "}"
delivery_field ::= identifier ":" expression
fallback_policy ::= "fallback" "{" (fallback_field ","?)* "}"
fallback_field ::= identifier ":" expression
service_protocol ::= "from" ("http" | "cron" | "tail" | "queue" "(" string_literal ")" | "email" "(" (string_literal | identifier) ")" | "websocket" "(" "in" ":" type_ref "," "out" ":" type_ref ","? ")" | "Events" "(" type_ref event_pattern? ")" schema_dispatch_clause?)
event_pattern ::= "{" (event_pattern_field ",")* ".." "}"
schema_dispatch_clause ::= "via" "schema" "(" (int_range | "-"? number_literal | wildcard_pattern) ")"
event_pattern_field ::= identifier ":" event_pattern_value
event_pattern_value ::= "-"? number_literal | string_literal | boolean_literal | (identifier ".")? identifier
agent_decl ::= store_annotation* "agent" identifier ("replaces" identifier)? "{" key_decl store_field* (invariant_decl | transition_decl | migrate_decl)* (store_annotation* (call_handler | timer_handler))* "}"
invariant_decl ::= "invariant" identifier ":" expression
transition_decl ::= "transition" identifier ":" expression
migrate_decl ::= "migrate" "from" number_literal ("(" identifier ":" type_ref ")")? "{" (let_stmt | assign_stmt | migrate_drop)* "}"
migrate_drop ::= "drop" identifier
removed_agent_decl ::= "removed" "agent" identifier
key_decl ::= "key" identifier ":" type_ref
store_field ::= "store" identifier ":" store_kind store_annotation* ("replaces" identifier)? ("=" expression)?
store_kind ::= identifier ("[" type_ref ("," type_ref)* "]")?
store_annotation ::= "@" identifier ("(" (annotation_arg ("," annotation_arg)*)? ","? ")")?
variant_annotation ::= "@" identifier ("(" (annotation_arg ("," annotation_arg)*)? ","? ")")?
annotation_arg ::= ((identifier | contextual_identifier) ":")? expression
handler ::= call_handler | http_handler | cron_handler | queue_handler | batch_handler | trace_handler | ws_open_handler | ws_close_handler | event_handler | rejected_handler
rejected_handler ::= "on" "rejected" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
event_handler ::= "on" "event" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
call_handler ::= "on" "call" identifier? "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
timer_handler ::= "on" "timer" identifier "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
http_handler ::= "on" http_method "(" string_literal ")" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
http_method ::= "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "ANY"
cron_handler ::= "on" "schedule" "(" (string_literal | identifier) ")" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
queue_handler ::= "on" "message" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
batch_handler ::= "on" "batch" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
trace_handler ::= "on" "trace" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
ws_open_handler ::= "on" "open" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
ws_close_handler ::= "on" "close" "(" (param ("," param)*)? ","? ")" "->" type_ref by_clause? given_clause? block
given_clause ::= "given" (qualified_name | capability_parameter) ("," (qualified_name | capability_parameter))*
capability_parameter ::= identifier ":" identifier
capability_bindings ::= "given" capability_binding ("," capability_binding)*
capability_binding ::= identifier "=" qualified_name
actor_decl ::= "actor" identifier ("{" "auth" "=" scheme scheme_config? ","? ("identity" "=" type_ref ","?)? (envelope_field ","?)* "}" | "=" identifier "where" expression)
envelope_field ::= "envelope" identifier ":" type_ref "=" identifier "(" string_literal ")"
scheme ::= "None" | "Internal" | "Bearer" | "Signature" | "Oidc" | "Foreign" | "SignedCookie" | "ApiKey"
scheme_config ::= "(" scheme_arg ("," scheme_arg)* ")"
scheme_duration ::= number_literal "." identifier
scheme_arg ::= identifier "=" (string_literal | number_literal | scheme_duration | identifier | boolean_literal)
by_clause ::= "by" (identifier ":")? identifier ("|" identifier)*
stub_clause ::= "stub" identifier "." (identifier ".")* identifier ("[" type_ref ("," type_ref)* "]")? "(" (("_" | expression) ("," ("_" | expression))* ","?)? ")" ("returns" "each" "[" (("fails" | expression) ("," ("fails" | expression))* ","?)? "]" | "returns" expression ("after" expression)? | "fails" | "never" | "connects" "{" (script_step ","?)* "}" | "rejected" identifier | "faulted" | "unreachable")
script_step ::= "read" expression | "write" expression | "reset" | "close" | "hang"
env_clause ::= "env" "{" (env_entry ","?)* "}"
env_entry ::= identifier "=" expression
case ::= "case" string_literal ("as" ("unit" | "integration" | "system"))? "{" (stub_clause | env_clause)* statement* expression? "}"
property_decl ::= "property" string_literal "{" for_all "}"
for_all ::= "for" "all" for_all_binding ("," for_all_binding)* ("where" expression)? block
for_all_binding ::= identifier ":" type_ref
block ::= "{" statement* expression? "}"
statement ::= let_stmt | effect_let_stmt | let_else_stmt | do_stmt | assign_stmt | advance_stmt | seed_stmt | fire_stmt | par_stmt | expect_expr
let_stmt ::= "let" binding_name (":" type_ref)? "=" expression
effect_let_stmt ::= "let" binding_name (":" type_ref)? "<-" expression call_site_actor?
let_else_stmt ::= "let" (let_pattern | let_or_pattern | let_as_pattern) ("=" | "<-") expression call_site_actor? "else" (block | let_else_match) | "let" (record_pattern | let_paren_record_pattern) ("=" | "<-") expression call_site_actor? ("else" (block | let_else_match))?
let_paren_record_pattern ::= "(" record_pattern ")"
let_as_pattern ::= let_pattern "as" identifier
let_pattern ::= int_range | literal_pattern | paren_pattern | list_pattern | let_variant_pattern
let_or_pattern ::= (let_pattern | record_pattern) "|" pattern
let_variant_pattern ::= identifier "." identifier ("(" (pattern_binding ("," pattern_binding)*)? ","? ")")? | identifier "(" (pattern_binding ("," pattern_binding)*)? ","? ")"
let_else_match ::= "match" "{" match_arm* "}"
call_site_actor ::= "by" identifier ("(" expression ("," expression)? ")")?
do_stmt ::= "do" expression
assign_stmt ::= (identifier | contextual_identifier) ":=" expression
advance_stmt ::= "advance" identifier "by" expression
seed_stmt ::= "seed" expression ("raw" expression | "at" number_literal "{" (field_init ("," field_init)*)? ","? "}")
fire_stmt ::= "fire" expression
par_stmt ::= "par" "{" par_statement* "}"
par_statement ::= let_stmt | effect_let_stmt | do_stmt | assign_stmt | advance_stmt | seed_stmt | fire_stmt | par_stmt | expect_expr
binding_name ::= identifier | "_"
expression ::= if_expr | match_expr | is_expr | expect_expr | binary_expr | unary_expr | primary
expect_expr ::= "expect" (observation_expr | faults_expr | snapshot_expr | expression)
faults_expr ::= expression call_site_actor? ("faults" | "violates" violates_name)
violates_name ::= identifier ("." identifier)*
snapshot_expr ::= expression "matches" "snapshot" string_literal
observation_expr ::= identifier "." identifier ("[" type_ref ("," type_ref)* "]")? ("called" ("once" | number_literal "times")? ("with" expression)? | "never" "called" | "before" identifier "." identifier)
trace_expr ::= "trace" "(" identifier "." identifier ")"
if_expr ::= "if" expression block ("else" (if_expr | block))?
match_expr ::= "match" expression "{" match_arm* "}"
match_arm ::= (pattern | refined_pattern) ("if" expression)? "=>" expression ","?
refined_pattern ::= wildcard_pattern "where" refinement
pattern ::= wildcard_pattern | int_range | literal_pattern | variant_pattern | record_pattern | list_pattern | or_pattern | as_pattern | paren_pattern
as_pattern ::= pattern "as" identifier
record_pattern ::= identifier "{" (record_pattern_field ",")* ".." "}"
list_pattern ::= "[" (pattern ",")* (pattern | list_rest ","?)? "]"
list_rest ::= ".." identifier?
record_pattern_field ::= identifier ":" pattern | identifier
is_base_pattern ::= wildcard_pattern | literal_pattern | variant_pattern | list_pattern | paren_pattern | is_as_pattern
is_as_pattern ::= is_base_pattern "as" identifier
is_pattern ::= is_base_pattern | is_or_pattern
is_or_pattern ::= is_pattern "|" is_base_pattern
or_pattern ::= pattern "|" pattern
paren_pattern ::= "(" pattern ")"
wildcard_pattern ::= "_"
int_range ::= "-"? number_literal ".." ("-"? number_literal)? | ".." "-"? number_literal
literal_pattern ::= "-"? number_literal | "-"? decimal_literal | "-"? float_literal | string_literal | boolean_literal
variant_pattern ::= (identifier ".")? identifier ("(" (pattern_binding ("," pattern_binding)*)? ","? ")")?
pattern_binding ::= named_binding | pattern
named_binding ::= identifier ":" pattern
is_expr ::= expression "is" is_pattern
binary_expr ::= expression "implies" expression | expression "||" expression | expression "&&" expression | expression ("==" | "!=") expression | expression ("<" | "<=" | ">" | ">=") expression | expression ("+" | "-") expression | expression ("*" | "/") expression
unary_expr ::= ("!" | "-") expression
primary ::= lambda_expr | paren_expr | method_call | field_access | call | record_construction | anon_record | record_spread | question_expr | ok_expr | err_expr | some_expr | none_expr | effect_pure_expr | val_expr | wire_expr | trace_expr | list_literal | block | number_literal | float_literal | decimal_literal | string_literal | html_string | sql_string | boolean_literal | unit_literal | self_expr | identifier | contextual_identifier
contextual_identifier ::= "trace" | "advance" | "seed" | "raw" | "fire" | "par" | "by"
lambda_expr ::= "(" (lambda_param ("," lambda_param)*)? ")" "=>" (expression | block)
lambda_param ::= (identifier | contextual_identifier | "_") (":" type_ref)? | lambda_record_pattern | lambda_as_pattern
lambda_as_pattern ::= lambda_record_pattern "as" identifier
lambda_record_pattern ::= identifier "{" (lambda_record_field ",")* ".." "}"
lambda_record_field ::= identifier ":" (identifier | wildcard_pattern | lambda_record_pattern) | identifier
paren_expr ::= "(" expression ")"
method_call ::= primary "." identifier (type_app_open type_ref ("," type_ref)* "]")? "(" (expression ("," expression)*)? ","? ")"
field_access ::= primary "." identifier
call ::= (identifier | contextual_identifier) "(" call_arguments? ")" | (identifier | contextual_identifier) type_app_open type_ref ("," type_ref)* "]" "(" call_arguments? ")"
call_arguments ::= expression ("," expression)* ("," | "," capability_bindings)? | capability_bindings
list_literal ::= "[" (expression ("," expression)* ","?)? "]"
anon_record ::= "{" anon_field ("," anon_field)* ","? "}"
anon_field ::= identifier ":" expression
record_construction ::= (identifier | qualified_type_ref) "{" (field_init ("," field_init)*)? ","? "}"
field_init ::= identifier ":" expression | identifier
record_spread ::= (identifier | qualified_type_ref) "{" "..." expression ("," field_init)* ","? "}" | "{" "..." expression ("," field_init)* ","? "}"
question_expr ::= expression "?"
ok_expr ::= "Ok" "(" expression ")"
err_expr ::= "Err" "(" expression ")"
some_expr ::= "Some" "(" expression ")"
none_expr ::= "None"
effect_pure_expr ::= "Effect" "." "pure" "(" expression ")"
val_expr ::= "Val" "[" type_ref "]" val_arg?
val_arg ::= "(" expression ("," expression)* ","? ")" | "{" (field_init ("," field_init)*)? ","? "}"
wire_expr ::= "Wire" "(" expression ")"
self_expr ::= "self"
identifier ::= /[A-Za-z][A-Za-z0-9_]*/
constant_name ::= /[A-Z][A-Za-z0-9_]*/
number_literal ::= /[0-9]+(_[0-9]+)*/
float_literal ::= /[0-9]+(_[0-9]+)*\.[0-9]+(_[0-9]+)*([eE][+-]?[0-9]+(_[0-9]+)*)?|[0-9]+(_[0-9]+)*[eE][+-]?[0-9]+(_[0-9]+)*/
decimal_literal ::= /[0-9]+(_[0-9]+)*(\.[0-9]+(_[0-9]+)*)?d/
string_literal ::= """ (/[^"\\\n]+/ | escape_sequence | string_interpolation)* """ | """"" multiline_opener_rest string_body? """"" | raw_string
html_string ::= "html"" (/[^"\\\n]+/ | escape_sequence | string_interpolation)* """ | "html"""" multiline_opener_rest string_body? """""
sql_string ::= "sql"" (/[^"\\\n]+/ | escape_sequence | string_interpolation)* """ | "sql"""" multiline_opener_rest string_body? """""
multiline_opener_rest ::= /\r?\n/ | string_tag /[ \t]*\r?\n/
string_tag ::= /[a-z][a-z0-9_-]*/
string_body ::= (/[^"\\]+/ | /"{1,2}[^"\\]/ | escape_sequence | string_interpolation)+
raw_string ::= raw_string_line | raw_triple_open multiline_opener_rest raw_string_body? """""
escape_sequence ::= /\\[ntr0"\\]/ | /\\u\{[0-9a-fA-F]{1,6}\}/
string_interpolation ::= "\(" expression ")"
boolean_literal ::= "true" | "false"
unit_literal ::= "(" ")"
line_comment ::= "//" /[^\n]*/
```

## Tokens & trivia

- **Word token:** `identifier`
- **Ignored between tokens:** `/\s+/`, `doc_line`, `line_comment`, `doc_block`
- **External tokens:** `doc_block`, `doc_line`, `_raw_string_line`, `_raw_triple_open`, `raw_string_body`, `_type_app_open`, `_error_sentinel`
