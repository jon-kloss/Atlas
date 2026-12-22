; Router::route(path, get(handler)). The binder checks the router
; constructor, the routing import and each enclosing nest.
(call_expression
  function: (field_expression field: (field_identifier) @name)
  arguments: (arguments
    . (string_literal) @path
    . (call_expression
        function: [(identifier) (scoped_identifier)] @method
        arguments: (arguments . (identifier) @handler .)) .)
  (#eq? @name "route")) @target

; One MethodRouter with two verbs. Keep each handler paired with
; its own verb, even when the two are on different lines.
(call_expression
  function: (field_expression field: (field_identifier) @name)
  arguments: (arguments
    . (string_literal) @path
    . (call_expression
        function: (field_expression
          value: (call_expression
            function: [(identifier) (scoped_identifier)] @method
            arguments: (arguments . (identifier) @handler .))
          field: (field_identifier) @resource)
        arguments: (arguments . (identifier) .)) .)
  (#eq? @name "route")
  (#any-of? @resource "get" "post" "put" "patch" "delete" "options" "head")) @target

(call_expression
  function: (field_expression field: (field_identifier) @name)
  arguments: (arguments
    . (string_literal) @path
    . (call_expression
        function: (field_expression
          value: (call_expression
            function: [(identifier) (scoped_identifier)] @resource
            arguments: (arguments . (identifier) .))
          field: (field_identifier) @method)
        arguments: (arguments . (identifier) @handler .)) .)
  (#eq? @name "route")
  (#any-of? @method "get" "post" "put" "patch" "delete" "options" "head")) @target
