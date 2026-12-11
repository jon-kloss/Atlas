; TypeScript and TSX symbols at M0 depth, in the capture convention of
; src/lang/mod.rs. Node and field names from tree-sitter-typescript 0.23.2.
; Story #72 deepens this file.

(function_declaration name: (identifier) @name body: (statement_block) @body) @def.function
(generator_function_declaration name: (identifier) @name body: (statement_block) @body) @def.function
(class_declaration name: (type_identifier) @name body: (class_body) @body) @def.class
(abstract_class_declaration name: (type_identifier) @name body: (class_body) @body) @def.class
(method_definition name: (property_identifier) @name body: (statement_block) @body) @def.method
(interface_declaration name: (type_identifier) @name body: (interface_body) @body) @def.interface
(enum_declaration name: (identifier) @name body: (enum_body) @body) @def.enum
(type_alias_declaration name: (type_identifier) @name) @def.type
(variable_declarator
  name: (identifier) @name
  value: [(arrow_function body: (_) @body) (function_expression body: (_) @body)]) @def.function
