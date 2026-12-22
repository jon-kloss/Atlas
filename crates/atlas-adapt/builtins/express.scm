; Only direct, top-level registrations on a const app constructed by
; the imported default factory. Two arguments, no middleware guessing.
(program
  (lexical_declaration kind: "const"
    (variable_declarator
      name: (identifier) @name
      value: (call_expression function: (identifier) @target
        arguments: (arguments "(" . ")"))))
  (expression_statement
    (call_expression
      function: (member_expression
        !optional_chain
        object: (identifier) @resource
        property: (property_identifier) @method)
      arguments: (arguments . (string) @path . (identifier) @handler .)))
  (#eq? @name @resource)
  (#any-of? @method "get" "post" "put" "patch" "delete" "options" "head"))
