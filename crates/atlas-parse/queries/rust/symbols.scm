; Rust symbols, in the capture convention of src/lang/mod.rs.
; Node and field names from tree-sitter-rust 0.24.2 src/node-types.json.

(function_item name: (identifier) @name body: (block) @body) @def.function

; Methods: functions directly inside an impl or a trait.
(impl_item
  body: (declaration_list
    (function_item name: (identifier) @name body: (block) @body) @def.method))
(trait_item
  body: (declaration_list
    (function_item name: (identifier) @name body: (block) @body) @def.method))
(trait_item
  body: (declaration_list
    (function_signature_item name: (identifier) @name) @def.method))

(struct_item name: (type_identifier) @name) @def.struct
(struct_item name: (type_identifier) @name body: (field_declaration_list) @body) @def.struct
(union_item name: (type_identifier) @name body: (field_declaration_list) @body) @def.struct
(enum_item name: (type_identifier) @name body: (enum_variant_list) @body) @def.enum
(trait_item name: (type_identifier) @name body: (declaration_list) @body) @def.trait
(type_item name: (type_identifier) @name) @def.type
(const_item name: (identifier) @name) @def.constant
(static_item name: (identifier) @name) @def.constant

; Scopes: they qualify what they contain but are not symbols.
(impl_item type: (_) @name) @scope
(mod_item name: (identifier) @name body: (declaration_list)) @scope
