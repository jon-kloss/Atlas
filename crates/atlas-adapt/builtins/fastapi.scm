; Only module-level handlers. The binder checks the argument position or
; keyword and resolves @name through the constructors and include_router.
((decorated_definition
    (decorator
      (call
        function: (attribute
          object: (identifier) @name
          attribute: (identifier) @method)
        arguments: (argument_list
          [(string) @path
           (keyword_argument name: (identifier) @resource value: (string) @path)]))) @target
    definition: (function_definition name: (identifier) @handler))
  (#any-of? @method "get" "post" "put" "patch" "delete" "head" "options" "trace")
  (#eq? @resource "path"))
