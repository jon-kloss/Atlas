; JavaScript references, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-javascript 0.25.0 src/node-types.json.
; `imports` and `refine` in src/lang/javascript.rs do the rest. TypeScript has
; its own query (queries/typescript/refs.scm): its class heritage has other
; nodes, so the two are not one text.

; Imports: whole nodes. `import ... from`, `export ... from`, `require("m")`
; and `import("m")` with a literal first argument; any other argument is not
; a specifier and records nothing.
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

; Calls: `f()`, `a.b.f()`, `new X()`, `new a.X()`, with optional chaining.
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

; A JSX element whose name is a component (`refine` keeps upper-case names):
; rendering it calls it.
(jsx_opening_element name: (identifier) @name) @ref.call
(jsx_self_closing_element name: (identifier) @name) @ref.call
(jsx_opening_element
  name: (member_expression object: (_) @qualifier property: (property_identifier) @name)) @ref.call
(jsx_self_closing_element
  name: (member_expression object: (_) @qualifier property: (property_identifier) @name)) @ref.call

; Inherit: `class A extends B`, `class A extends ns.B`.
(class_heritage (identifier) @name) @ref.inherit
(class_heritage
  (member_expression object: (_) @qualifier property: (property_identifier) @name)) @ref.inherit
