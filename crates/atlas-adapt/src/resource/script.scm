; JS, TS and TSX. Collect local bindings before following any client.
(import_statement) @target
(variable_declarator name: (_) @name)
(function_declaration name: (_) @name)
(function_expression name: (_) @name)
(generator_function_declaration name: (_) @name)
(generator_function name: (_) @name)
(class_declaration name: (_) @name)
(class name: (_) @name)
(formal_parameters) @name
(arrow_function parameter: (identifier) @name)
(catch_clause parameter: (_) @name)
(for_in_statement left: (_) @name)
(assignment_expression left: (identifier) @name)

(new_expression constructor: (identifier)) @target
(call_expression function: (member_expression
  object: (identifier) property: (property_identifier))) @target

((member_expression
  object: (member_expression) @target
  property: (property_identifier) @resource)
 (#eq? @target "process.env"))
((subscript_expression
  object: (member_expression) @target
  index: (string) @resource)
 (#eq? @target "process.env"))
