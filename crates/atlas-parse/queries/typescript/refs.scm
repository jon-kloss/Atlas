; TypeScript references, compiled against both TypeScript and TSX (so only
; node types both grammars have: JSX is in tsx.scm). Names from
; tree-sitter-typescript 0.23.2 src/node-types.json. `imports` and `refine`
; are in src/lang/javascript.rs and src/lang/typescript.rs.

; Imports: whole nodes (`import type`, `import x = require("m")` are
; import statements too).
(import_statement) @import
(export_statement source: (_)) @import
; `export { a as b }` with no source: a re-export when `a` is imported.
(export_statement !source (export_clause)) @import
(call_expression
  function: (identifier) @_f
  arguments: (arguments . [(string) (template_string)])
  (#eq? @_f "require")) @import
(call_expression
  function: (import)
  arguments: (arguments . [(string) (template_string)])) @import

; Calls: as in JavaScript.
(call_expression function: (identifier) @name) @ref.call
(call_expression
  function: (member_expression
    object: (_) @qualifier
    property: [(property_identifier) (private_property_identifier)] @name)) @ref.call
(new_expression constructor: (identifier) @name) @ref.call
(new_expression
  constructor: (member_expression
    object: (_) @qualifier
    property: (property_identifier) @name)) @ref.call

; Type uses: every type name; `refine` drops definition names, type
; parameters in scope, built-in types and what the inherit patterns cover.
(type_identifier) @name @ref.type
(nested_type_identifier module: (_) @qualifier name: (type_identifier) @name) @ref.type
(type_query (identifier) @name) @ref.type
(type_query (member_expression object: (_) @qualifier property: (property_identifier) @name)) @ref.type

; Inherit: `class A extends B`, `class A implements I, J`,
; `interface A extends B`.
(extends_clause value: (identifier) @name) @ref.inherit
(extends_clause
  value: (member_expression object: (_) @qualifier property: (property_identifier) @name)) @ref.inherit
(implements_clause [
  (type_identifier) @name
  (generic_type name: (type_identifier) @name)
  (nested_type_identifier module: (_) @qualifier name: (type_identifier) @name)
  (generic_type name: (nested_type_identifier module: (_) @qualifier name: (type_identifier) @name))
]) @ref.inherit
(extends_type_clause [
  (type_identifier) @name
  (generic_type name: (type_identifier) @name)
  (nested_type_identifier module: (_) @qualifier name: (type_identifier) @name)
  (generic_type name: (nested_type_identifier module: (_) @qualifier name: (type_identifier) @name))
]) @ref.inherit
