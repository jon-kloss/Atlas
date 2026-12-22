; Match written dispatch, never a macro expansion or a same-named function.
; The binder checks the receiver against the builder and the literal against
; the corresponding subcommand, including each enclosing dispatch arm.
(match_expression
  value: (call_expression
    function: (field_expression value: (identifier) @resource
                                field: (field_identifier) @target)
    arguments: (arguments))
  body: (match_block
    (match_arm
      pattern: (match_pattern !condition) @name
      value: (call_expression function: (identifier) @handler)))
  (#eq? @target "subcommand"))
