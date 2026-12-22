; Direct registrations only. Plugin registrations have a separate rule.
(program
  (expression_statement [
    (call_expression
      function: (member_expression !optional_chain
        object: (identifier) property: (property_identifier) @method)
      arguments: (arguments . (string) @path . (object)? . (identifier) @handler .))
    (await_expression (call_expression
      function: (member_expression !optional_chain
        object: (identifier) property: (property_identifier) @method)
      arguments: (arguments . (string) @path . (object)? . (identifier) @handler .)))
  ])
  (#any-of? @method "get" "head" "trace" "delete" "options" "patch" "put" "post" "query"))
