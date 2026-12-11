(function_declaration name: (identifier) @name)
(generator_function_declaration name: (identifier) @name)
(function_signature name: (identifier) @name)
(class_declaration name: (type_identifier) @name)
(abstract_class_declaration name: (type_identifier) @name)
(method_definition name: (property_identifier) @name)
(interface_declaration name: (type_identifier) @name)
(enum_declaration name: (identifier) @name)
(type_alias_declaration name: (type_identifier) @name)
(variable_declarator
  name: (identifier) @name
  value: [(arrow_function) (function_expression)])
