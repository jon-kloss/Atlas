if (flags.outside) log();
function outer(x) {
  if (x === null) throw new Error("missing");
  function inner(y) {
    if (y.length === 0) return false;
    if (y === -1) throw new Error("reserved");
    return true;
  }
  items.map(v => { if (v === 3) return v; });
  if (x < 1 || x > 9) throw new Error("range");
  if (flags.beta) run();
  return inner(x);
}
const check = x => {
  if (x == null) throw new Error();
  if (x !== "ok") throw new Error();
  if (invalid(x)) throw new Error();
  if (x === "x" || x === "y") throw new Error();
  return x;
};
class Widget {
  label(x) {
    switch (x) {
      case 42: return "answer";
    }
    return isFeatureEnabled("a") ? "a" : "b";
  }
}
