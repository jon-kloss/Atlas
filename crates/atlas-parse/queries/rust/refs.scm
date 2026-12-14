; Rust references, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-rust 0.24.2 src/node-types.json.
; `refine` in src/lang/rust.rs drops what a pattern cannot (definition
; names, generic parameters, `Self`, trait positions covered by inherit).

; Imports: whole nodes, walked by `imports` in src/lang/rust.rs.
(use_declaration) @import
(mod_item !body) @import
; Inline modules: their name and lines, so the resolver can place the `use`
; items inside one (an inline module is not a symbol).
(mod_item body: (_)) @module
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

; A call's one-segment path qualifier (`Alias::f()`): a type use when it
; names a `type` alias declared in a block, module or file that holds the
; call; `refine` drops the rest (bug #414: an alias used only that way).
(call_expression
  function: (scoped_identifier
    path: (identifier) @name)) @ref.type
(call_expression
  function: (generic_function
    function: (scoped_identifier
      path: (identifier) @name))) @ref.type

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

; Mentions (bug #395): names that may use a function or method without a
; reference the resolver can follow. Only the unused-code rule reads them.
; A name or path written as a value outside a call: an argument, an array
; or tuple element, a returned, assigned, initialising, matched, closure,
; cast or borrowed value (`.map(Foo::parse)`, `[clone_waker, wake]`).
(arguments
  [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(array_expression
  [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(tuple_expression
  [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(return_expression
  [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(field_initializer
  value: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(let_declaration
  value: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(assignment_expression
  right: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(static_item
  value: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(const_item
  value: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(match_arm
  value: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(closure_expression
  body: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(type_cast_expression
  value: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
(reference_expression
  value: [
    (identifier) @mention.bare
    (scoped_identifier name: (identifier) @mention)
    (generic_function function: [
      (identifier) @mention.bare
      (scoped_identifier name: (identifier) @mention)
    ])
  ])
; Names bound in code (`let x`, parameters, closure parameters, `for x`,
; `if let Some(x)`): a bare name above that one of these binds in the same
; enclosing symbol is taken for the local, not a function.
(let_declaration pattern: (identifier) @local)
(parameter pattern: (identifier) @local)
(closure_parameters (identifier) @local)
(for_expression pattern: (identifier) @local)
(tuple_struct_pattern "(" (identifier) @local)
(tuple_pattern (identifier) @local)
(field_pattern pattern: (identifier) @local)
(shorthand_field_identifier) @local

; The name of each method called on a value (`x.f()`, `a.b.f::<T>()`):
; the resolver may not know the receiver's type.
(call_expression
  function: (field_expression field: (field_identifier) @mention))
(call_expression
  function: (generic_function
    function: (field_expression field: (field_identifier) @mention)))
