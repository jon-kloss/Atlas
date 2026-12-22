; Includes remain data. No expansion, file access or search path lookup.
(preproc_include) @import

(call_expression function: (identifier) @name) @ref.call
(call_expression function: (parenthesized_expression (identifier) @name)) @ref.call
(call_expression function: (field_expression
  argument: (_) @qualifier field: (field_identifier) @name)) @ref.call
(call_expression function: (parenthesized_expression
  (field_expression argument: (_) @qualifier field: (field_identifier) @name))) @ref.call
(call_expression function: (parenthesized_expression
  (pointer_expression operator: "*" @qualifier argument: (identifier) @name))) @ref.call
(call_expression function: (parenthesized_expression
  (pointer_expression argument: (field_expression
    argument: (_) @qualifier field: (field_identifier) @name)))) @ref.call

; Names used as callbacks are mentions, not calls to the initializer.
(init_declarator value: (identifier) @mention)
(pointer_expression operator: "&" argument: (identifier) @mention)

; Restrict aliases to the type field so typedef names aren't self-references.
(_ type: [
  (type_identifier) @name
  (struct_specifier !body name: (type_identifier) @name)
  (union_specifier !body name: (type_identifier) @name)
  (enum_specifier !body name: (type_identifier) @name)
]) @ref.type
