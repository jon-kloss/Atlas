; The registration spans the decorator (@target). The Python symbol
; starts at the first decorator on the function (@resource), even when
; several routes share a handler. The binder resolves @name in this module.
(module
  (decorated_definition
    (decorator
      (call
        function: (attribute
          object: (identifier) @name
          attribute: (identifier) @method)
        arguments: (argument_list . (string) @path))) @target
    definition: (function_definition name: (identifier) @handler)) @resource
  (#any-of? @method "route" "get" "post" "put" "patch" "delete"))
