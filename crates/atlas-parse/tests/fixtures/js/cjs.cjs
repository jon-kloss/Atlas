function a() {}
function b() {}
function c() {}
function d() {}
function e() {}
const f = () => {};
class G {}
function unexported() {}

module.exports = { a, b: c, d: () => {} };
exports.e = e;
module.exports.f = f;
exports.g = G;
