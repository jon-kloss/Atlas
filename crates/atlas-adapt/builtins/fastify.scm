; Only explicit registrations. No synthetic HEAD for a GET.
(call_expression
  function: (member_expression
    !optional_chain
    object: (identifier)
    property: (property_identifier) @method)
  arguments: (arguments . (string) @path . (object)? . (identifier) @handler .)
  (#any-of? @method "get" "head" "trace" "delete" "options" "patch" "put" "post" "query"))
