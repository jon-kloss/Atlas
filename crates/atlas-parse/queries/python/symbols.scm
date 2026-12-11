; Python symbols at M0 depth, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-python 0.25.0. Story #73 deepens
; this file.

(function_definition name: (identifier) @name body: (block) @body) @def.function
(class_definition name: (identifier) @name body: (block) @body) @def.class

; Methods: functions directly in a class body, decorated or not.
(class_definition
  body: (block
    (function_definition name: (identifier) @name body: (block) @body) @def.method))
(class_definition
  body: (block
    (decorated_definition
      definition: (function_definition name: (identifier) @name body: (block) @body) @def.method)))
