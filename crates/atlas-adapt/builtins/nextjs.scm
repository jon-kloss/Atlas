; File routes have no URL literal. @path anchors the export in the owning
; file. @name spans the definition indexed by the JS/TS symbols query.
; Match direct module exports only. The binder distinguishes the default
; export from a named method even for "export default function GET() {}".
(program
  (export_statement
    declaration: (function_declaration
      name: (identifier) @method @handler) @name) @path
  (#any-of? @method "GET" "HEAD" "POST" "PUT" "DELETE" "PATCH" "OPTIONS"))

(program
  (export_statement
    declaration: (lexical_declaration
      "const"
      (variable_declarator
        name: (identifier) @method @handler
        value: [(arrow_function) (function_expression)]) @name)) @path
  (#any-of? @method "GET" "HEAD" "POST" "PUT" "DELETE" "PATCH" "OPTIONS"))

; For pages @method is a syntax anchor only. The page convention implies
; GET. Atlas names anonymous default function symbols "default".
(program
  (export_statement
    "default" @method
    declaration: (function_declaration name: (identifier) @handler) @name) @path)

(program
  (export_statement
    "default" @method @handler
    value: [(arrow_function) (function_expression)] @name) @path)
