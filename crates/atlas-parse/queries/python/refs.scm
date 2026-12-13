; Python references, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-python 0.25.0 src/node-types.json.
; `refine` in src/lang/python.rs drops what a pattern cannot (definition
; names in type parameter lists, `Literal[...]` strings, strings that are
; not one dotted name).

; Imports: whole nodes, walked by `imports` in src/lang/python.rs.
; (`from __future__ import x` is a different node and is not an import.)
(import_statement) @import
(import_from_statement) @import

; Calls: `f()`, `a.b.f()`. A decorator is a call to what it names; a
; decorator that is itself a call is matched by the call patterns.
(call function: (identifier) @name) @ref.call
(call function: (attribute object: (_) @qualifier attribute: (identifier) @name)) @ref.call
(decorator (identifier) @name) @ref.call
(decorator (attribute object: (_) @qualifier attribute: (identifier) @name)) @ref.call

; Type uses: names in annotations. Every element of an annotation is a
; `type` node of its own, so a type inside `list[Foo]` is matched on its own.
(type (identifier) @name) @ref.type
(type (attribute object: (_) @qualifier attribute: (identifier) @name)) @ref.type
(type (generic_type . (identifier) @name)) @ref.type
(type (subscript value: (identifier) @name)) @ref.type
(type (subscript value: (attribute object: (_) @qualifier attribute: (identifier) @name))) @ref.type
(type (subscript subscript: (identifier) @name)) @ref.type
(type (list (identifier) @name)) @ref.type
(type (list (attribute object: (_) @qualifier attribute: (identifier) @name))) @ref.type
(type (string (string_content) @name)) @ref.type
; `A | B | c.D` in an annotation is a `binary_operator` chain, not a union
; type; `refine` keeps it only when the chain ends in a `type` node.
(binary_operator left: (identifier) @name operator: "|") @ref.type
(binary_operator operator: "|" right: (identifier) @name) @ref.type
(binary_operator left: (attribute object: (_) @qualifier attribute: (identifier) @name) operator: "|") @ref.type
(binary_operator operator: "|" right: (attribute object: (_) @qualifier attribute: (identifier) @name)) @ref.type

; Inherit: base classes `class A(B, pkg.C, D[int])`; keyword arguments
; (`metaclass=`) are other nodes and never match.
(class_definition superclasses: (argument_list (identifier) @name)) @ref.inherit
(class_definition superclasses: (argument_list
  (attribute object: (_) @qualifier attribute: (identifier) @name))) @ref.inherit
(class_definition superclasses: (argument_list
  (subscript value: (identifier) @name))) @ref.inherit
(class_definition superclasses: (argument_list
  (subscript value: (attribute object: (_) @qualifier attribute: (identifier) @name)))) @ref.inherit
