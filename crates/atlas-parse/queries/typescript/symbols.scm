; TypeScript and TSX symbols, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-typescript 0.23.2 src/node-types.json.
; The same text is compiled for the TypeScript and the TSX grammar.
; Where a declarator may stand (module level only) and which overloads are
; dropped is decided by the `skip` hook in src/lang/javascript.rs.

(function_declaration name: (identifier) @name body: (statement_block) @body) @def.function
(generator_function_declaration name: (identifier) @name body: (statement_block) @body) @def.function
; Overload signatures and `declare function`.
(function_signature name: (identifier) @name) @def.function

(class_declaration name: (type_identifier) @name body: (class_body) @body) @def.class
(abstract_class_declaration name: (type_identifier) @name body: (class_body) @body) @def.class
(variable_declarator name: (identifier) @name value: (class body: (class_body) @body)) @def.class
(export_statement "default" @name value: (class body: (class_body) @body) @def.class)

; `export default function () {}` and `export default () => {}`.
(export_statement "default" @name
  value: [(function_expression body: (_) @body) (arrow_function body: (_) @body)
          (generator_function body: (_) @body)] @def.function)

; Methods of classes and interfaces.
(class_body
  (method_definition name: [(property_identifier) (private_property_identifier)] @name
    body: (statement_block) @body) @def.method)
(class_body
  (method_signature name: [(property_identifier) (private_property_identifier)] @name) @def.method)
(class_body
  (abstract_method_signature name: [(property_identifier) (private_property_identifier)] @name) @def.method)
(class_body
  (public_field_definition name: [(property_identifier) (private_property_identifier)] @name
    value: [(arrow_function body: (_) @body) (function_expression body: (_) @body)]) @def.method)
(interface_body
  (method_signature name: (property_identifier) @name) @def.method)

(interface_declaration name: (type_identifier) @name body: (interface_body) @body) @def.interface
(enum_declaration name: (identifier) @name body: (enum_body) @body) @def.enum
(type_alias_declaration name: (type_identifier) @name) @def.type

(variable_declarator
  name: (identifier) @name
  value: [(arrow_function body: (_) @body) (function_expression body: (_) @body)
          (generator_function body: (_) @body)]) @def.function
; Every other declarator is a constant candidate; `skip` keeps module-level
; `const` ones whose value is not a function or class.
(variable_declarator name: (identifier) @name) @def.constant

; Scopes: they qualify what they contain but are not symbols.
(internal_module name: (_) @name) @scope
(module name: (_) @name) @scope
