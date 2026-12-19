(call_expression
  function: (identifier) @name
  arguments: (arguments
    . (identifier) @method
    . (string) @path
    . (identifier) @handler)
  (#eq? @name "register"))
