; App or scope.route(path, web::get().to(handler)).
(call_expression
  function: (field_expression field: (field_identifier) @name)
  arguments: (arguments
    . (string_literal) @path
    . (call_expression
        function: (field_expression
          value: (call_expression
            function: (scoped_identifier) @method
            arguments: (arguments "(" . ")"))
          field: (field_identifier) @resource)
        arguments: (arguments . (identifier) @handler .)) .)
  (#eq? @name "route")
  (#eq? @resource "to")) @target

; A resource's first route, or its next route on the same path.
; The binder checks the receiver chain down to web::resource.
(call_expression
  function: (field_expression
    value: [
      (call_expression
        function: (scoped_identifier)
        arguments: (arguments . (string_literal) @path .))
      (call_expression
        function: (field_expression
          value: (call_expression
            function: (scoped_identifier)
            arguments: (arguments . (string_literal) @path .))))
    ]
    field: (field_identifier) @name)
  arguments: (arguments
    . (call_expression
        function: (field_expression
          value: (call_expression
            function: (scoped_identifier) @method
            arguments: (arguments "(" . ")"))
          field: (field_identifier) @resource)
        arguments: (arguments . (identifier) @handler .)) .)
  (#eq? @name "route")
  (#eq? @resource "to")) @target

; Literal method attributes directly on a readable function.
(source_file
  (attribute_item
    (attribute
      [(identifier) (scoped_identifier)] @method
      arguments: (token_tree "(" . (string_literal) @path . ")"))) @target
  . (function_item name: (identifier) @handler))

; #[route("/items", method = "GET")]
(source_file
  (attribute_item
    (attribute
      [(identifier) (scoped_identifier)] @resource
      arguments: (token_tree
        "(" . (string_literal) @path . (identifier) @name
        . "=" . (string_literal) @method . ")"))) @target
  . (function_item name: (identifier) @handler)
  (#eq? @name "method"))
