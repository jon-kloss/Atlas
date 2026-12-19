(call_expression
  function: (identifier) @target
  arguments: (arguments
    . (identifier) @method
    . (string) @path
    . (identifier) @resource)
  (#eq? @target "send"))
