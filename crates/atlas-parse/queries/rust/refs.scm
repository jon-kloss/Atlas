; Rust references, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-rust 0.24.2 src/node-types.json.
; `refine` in src/lang/rust.rs drops what a pattern cannot (definition
; names, generic parameters, `Self`, trait positions covered by inherit).

; Imports: whole nodes, walked by `imports` in src/lang/rust.rs.
(use_declaration) @import
(mod_item !body) @import
(extern_crate_declaration) @import

; Macro invocations: counted, and their token trees read as written by
; `macro_refs` in src/lang/rust.rs (SDD 21: never expanded); the bodies of
; `macro_rules!` definitions are read the same way.
(macro_invocation) @macro
(macro_definition) @macro.def

; Calls: `f()`, `a::b::f()`, `x.y.f()`, and the turbofish forms of each.
(call_expression
  function: (identifier) @name) @ref.call
(call_expression
  function: (scoped_identifier
    path: (_)? @qualifier
    name: (identifier) @name)) @ref.call
(call_expression
  function: (field_expression
    value: (_) @qualifier
    field: (field_identifier) @name)) @ref.call
(call_expression
  function: (generic_function
    function: (identifier) @name)) @ref.call
(call_expression
  function: (generic_function
    function: (scoped_identifier
      path: (_)? @qualifier
      name: (identifier) @name))) @ref.call
(call_expression
  function: (generic_function
    function: (field_expression
      value: (_) @qualifier
      field: (field_identifier) @name))) @ref.call

; Type uses: every type name outside the token trees of macros (inside
; them, `macro_refs` finds them).
(type_identifier) @name @ref.type
(scoped_type_identifier
  path: (_) @qualifier
  name: (type_identifier) @name) @ref.type

; Inherit: `impl Trait for Type` (the qualifier is the implementing type)
; and supertraits `trait A: B + c::D` (the qualifier is the trait's path).
(impl_item
  trait: [
    (type_identifier) @name
    (scoped_type_identifier name: (type_identifier) @name)
    (generic_type type: (type_identifier) @name)
    (generic_type type: (scoped_type_identifier name: (type_identifier) @name))
  ]
  type: (_) @qualifier) @ref.inherit
(trait_item
  bounds: (trait_bounds [
    (type_identifier) @name
    (scoped_type_identifier path: (_) @qualifier name: (type_identifier) @name)
    (generic_type type: (type_identifier) @name)
    (generic_type type: (scoped_type_identifier path: (_) @qualifier name: (type_identifier) @name))
  ] @ref.inherit))
