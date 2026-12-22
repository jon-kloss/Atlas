; Object fields may appear in any order. Only direct siblings count.
; The binder checks the handler key and rejects possible overrides.
(call_expression
  function: (member_expression
    !optional_chain
    object: (identifier)
    property: (property_identifier) @target)
  arguments: (arguments . (object [
    ((pair key: (property_identifier) @name value: (string) @method)
     (pair key: (property_identifier) @resource value: (string) @path)
     (pair key: (property_identifier) value: (identifier) @handler))
    ((pair key: (property_identifier) @name value: (string) @method)
     (pair key: (property_identifier) value: (identifier) @handler)
     (pair key: (property_identifier) @resource value: (string) @path))
    ((pair key: (property_identifier) @resource value: (string) @path)
     (pair key: (property_identifier) @name value: (string) @method)
     (pair key: (property_identifier) value: (identifier) @handler))
    ((pair key: (property_identifier) @resource value: (string) @path)
     (pair key: (property_identifier) value: (identifier) @handler)
     (pair key: (property_identifier) @name value: (string) @method))
    ((pair key: (property_identifier) value: (identifier) @handler)
     (pair key: (property_identifier) @name value: (string) @method)
     (pair key: (property_identifier) @resource value: (string) @path))
    ((pair key: (property_identifier) value: (identifier) @handler)
     (pair key: (property_identifier) @resource value: (string) @path)
     (pair key: (property_identifier) @name value: (string) @method))
  ]) .)
  (#eq? @target "route")
  (#eq? @name "method")
  (#any-of? @resource "url" "path")
  (#match? @method "^['\"](GET|HEAD|TRACE|DELETE|OPTIONS|PATCH|PUT|POST|QUERY)['\"]$"))
