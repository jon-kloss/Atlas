; JavaScript symbols at M0 depth, in the capture convention of
; src/lang/mod.rs. Node and field names from tree-sitter-javascript 0.25.0.
; Story #72 deepens this file.

(function_declaration name: (identifier) @name body: (statement_block) @body) @def.function
(generator_function_declaration name: (identifier) @name body: (statement_block) @body) @def.function
(class_declaration name: (identifier) @name body: (class_body) @body) @def.class
(method_definition name: (property_identifier) @name body: (statement_block) @body) @def.method
(variable_declarator
  name: (identifier) @name
  value: [(arrow_function body: (_) @body) (function_expression body: (_) @body)]) @def.function
