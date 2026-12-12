; JavaScript symbols, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-javascript 0.25.0 src/node-types.json.
; Where a declarator may stand (module level only) is decided by the `skip`
; hook in src/lang/javascript.rs.

(function_declaration name: (identifier) @name body: (statement_block) @body) @def.function
(generator_function_declaration name: (identifier) @name body: (statement_block) @body) @def.function

(class_declaration name: (identifier) @name body: (class_body) @body) @def.class
(variable_declarator name: (identifier) @name value: (class body: (class_body) @body)) @def.class
(export_statement "default" @name value: (class body: (class_body) @body) @def.class)

; `export default function () {}` and `export default () => {}`.
(export_statement "default" @name
  value: [(function_expression body: (_) @body) (arrow_function body: (_) @body)
          (generator_function body: (_) @body)] @def.function)

; Methods of classes only (not of object literals).
(class_body
  (method_definition name: [(property_identifier) (private_property_identifier)] @name
    body: (statement_block) @body) @def.method)
(class_body
  (field_definition property: [(property_identifier) (private_property_identifier)] @name
    value: [(arrow_function body: (_) @body) (function_expression body: (_) @body)]) @def.method)

(variable_declarator
  name: (identifier) @name
  value: [(arrow_function body: (_) @body) (function_expression body: (_) @body)
          (generator_function body: (_) @body)]) @def.function
(variable_declarator name: (identifier) @name) @def.constant
