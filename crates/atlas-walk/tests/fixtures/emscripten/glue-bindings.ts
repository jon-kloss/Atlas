/* eslint-disable */
// @ts-nocheck

/**
 * Hand-written stand-in for modified emscripten bindings of a C library.
 * Only the markers matter here; the body is not real tool output.
 */
const Module = (function () {
  return function (Module) {
    Module = Module || {};
    var Module = typeof Module !== "undefined" ? Module : {};
    function _emscripten_resize_heap(requestedSize) {
      return false;
    }
    return Module;
  };
})();
export default Module;
