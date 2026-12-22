; Capture the actual child route. The mount is never an HTTP entry.
; Its options must be absent or carry an explicit literal prefix.
(call_expression
  function: (member_expression !optional_chain
    object: (identifier) property: (property_identifier) @target)
  arguments: (arguments
    . (_ body: (statement_block
        (expression_statement [
          (call_expression
            function: (member_expression !optional_chain
              object: (identifier) property: (property_identifier) @method)
            arguments: (arguments . (string) @path . (object)? . (identifier) @handler .))
          (await_expression (call_expression
            function: (member_expression !optional_chain
              object: (identifier) property: (property_identifier) @method)
            arguments: (arguments . (string) @path . (object)? . (identifier) @handler .)))
        ])))
    . (object (pair key: (property_identifier) @name value: (string) @resource))? .)
  (#eq? @target "register")
  (#eq? @name "prefix")
  (#any-of? @method "get" "head" "trace" "delete" "options" "patch" "put" "post" "query"))
