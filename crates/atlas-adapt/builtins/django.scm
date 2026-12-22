; Run on the direct list or tuple assigned to urlpatterns. @method
; identifies the imported path factory (possibly aliased), never a verb.
; The binder verifies the import and resolves include() or Class.as_view().
(call
  function: [(identifier) (attribute)] @method
  arguments: (argument_list
    . (string) @path
    . [
      (identifier) @handler
      (attribute) @handler
      (call
        function: [(identifier) (attribute)] @handler
        arguments: (argument_list . (string) @resource))
      (call
        function: (attribute
          object: [(identifier) (attribute)] @handler
          attribute: (identifier) @name)
        (#eq? @name "as_view"))
    ])) @target
