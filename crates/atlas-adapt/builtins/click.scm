; Bind only module-level callbacks. An omitted name comes from the def.
(module
  (decorated_definition
    (decorator . [(call function: [(attribute) (identifier)])
                  (attribute)
                  (identifier)] @name) @target
    definition: (function_definition name: (identifier) @handler)))

; A separate registration can give an existing command a second name.
(module
  (expression_statement
    (call
      function: (attribute object: (identifier) @resource
                           attribute: (identifier) @method)
      arguments: (argument_list . (identifier) @handler
        . [(string) (keyword_argument value: (string))] @name)) @target)
  (#eq? @method "add_command"))
