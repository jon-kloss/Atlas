; Shared by JavaScript, TypeScript and TSX. Capture even anonymous
; functions so their exits cannot be attributed to an enclosing symbol.
[
  (function_declaration)
  (generator_function_declaration)
  (function_expression)
  (generator_function)
  (arrow_function)
  (method_definition)
] @function

(if_statement) @branch
(ternary_expression condition: (_) @test)
(switch_case value: (_) @constant)
(return_statement) @return
