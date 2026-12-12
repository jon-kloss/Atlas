; Python symbols, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-python 0.25.0 (src/node-types.json).
;
; Every function is captured as `function`; python.rs makes it a method when
; its nearest enclosing definition is a class. A decorated definition is
; captured as the wrapper, so the symbol's lines start at the first decorator;
; the bare definition inside it is dropped by `skip`.

(function_definition name: (identifier) @name body: (block) @body) @def.function
(class_definition name: (identifier) @name body: (block) @body) @def.class

(decorated_definition
  definition: (function_definition name: (identifier) @name body: (block) @body)) @def.function
(decorated_definition
  definition: (class_definition name: (identifier) @name body: (block) @body)) @def.class

; Constants: a module-level assignment (annotated or not) of one upper-case name.
(module
  (expression_statement
    (assignment left: (identifier) @name right: (_)) @def.constant)
  (#match? @name "^_*[A-Z][A-Z0-9_]*$"))
; A bare annotation (`VERSION: str`, the usual constant of a .pyi stub) too.
(module
  (expression_statement
    (assignment left: (identifier) @name type: (_) !right) @def.constant)
  (#match? @name "^_*[A-Z][A-Z0-9_]*$"))
