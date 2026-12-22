; A mount is context for an entry, never a separate HTTP declaration.
; An options argument must actually provide a literal prefix. The binding
; pass rejects duplicate, computed and spread keys even if this matches.
(call_expression
  function: (member_expression
    !optional_chain
    object: (identifier) @target
    property: (property_identifier) @name)
  arguments: (arguments
    . [(function_expression) (arrow_function)] @handler
    . (object
        (pair key: (property_identifier) @resource value: (string) @path)) .)
  (#eq? @name "register")
  (#eq? @resource "prefix"))

(call_expression
  function: (member_expression
    !optional_chain
    object: (identifier) @target
    property: (property_identifier) @name)
  arguments: (arguments . [(function_expression) (arrow_function)] @handler .)
  (#eq? @name "register"))
