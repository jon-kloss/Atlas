// The rules of the feature introductions and what the registry holds (#368).
import test from "node:test";
import assert from "node:assert/strict";
import { INITIAL, arm, dismiss, loaded, mayShow, reach, skipAll } from "./core.ts";
import { appeared, arrivals, stated, touched } from "./detect.ts";
import { INTROS, INTRO_IDS, appear, touch, when } from "./registry.ts";

const ready = (seen: string[] = []) => arm(loaded(INITIAL, seen));

test("nothing shows before the user has acted, before the list is read, or when it cannot be read", () => {
  assert.equal(mayShow(loaded(INITIAL, []), "a", false), false, "not armed");
  assert.equal(mayShow(arm(INITIAL), "a", false), false, "not loaded");
  assert.equal(mayShow(arm(loaded(INITIAL, null)), "a", false), false, "unavailable");
  assert.equal(mayShow(ready(), "a", false), true);
});

test("one at a time, once each, and not while the tour is open", () => {
  const first = reach(ready(), "a", false);
  assert.equal(first.show, true);
  assert.equal(first.state.showing, "a");
  assert.ok(first.state.seen.has("a"), "recorded when shown");
  assert.equal(reach(first.state, "b", false).show, false, "one on screen");
  const closed = dismiss(first.state);
  assert.equal(reach(closed, "a", false).show, false, "once");
  assert.equal(reach(closed, "b", false).show, true);
  assert.equal(reach(ready(), "a", true).show, false, "the tour is open");
  assert.equal(reach(ready(["a"]), "a", false).show, false, "seen in an earlier session");
});

test("skip all marks every introduction seen and closes the card", () => {
  const shown = reach(ready(), "a", false).state;
  const skipped = skipAll(shown, INTRO_IDS);
  assert.equal(skipped.showing, null);
  for (const id of INTRO_IDS) assert.ok(skipped.seen.has(id));
});

test("the registry: unique ids Rust accepts, text for each, a trigger for each", () => {
  assert.equal(new Set(INTRO_IDS).size, INTROS.length);
  for (const d of INTROS) {
    assert.match(d.id, /^[a-z0-9._-]{1,64}$/, d.id);
    assert.ok(d.title.length > 0 && d.lines.length > 0 && d.lines.every((l) => l.length > 0), d.id);
    assert.ok(d.lines.length <= 3, `${d.id}: at most three short lines`);
  }
  for (const lens of ["structure", "size", "dependencies", "cycles", "unused"]) {
    assert.ok(INTRO_IDS.includes(`lens.${lens}`), lens);
  }
});

const el = (matching: string[]) => ({ closest: (sel: string) => (matching.includes(sel) ? {} : null) }) as unknown as Element;

test("a touch reaches the first matching introduction that is not seen", () => {
  const defs = [
    { id: "x", title: "X", lines: ["x"], trigger: touch(".inner") },
    { id: "y", title: "Y", lines: ["y"], trigger: touch(".outer") },
  ];
  const target = el([".inner", ".outer"]);
  assert.equal(touched(defs, target, new Set()), "x");
  assert.equal(touched(defs, target, new Set(["x"])), "y");
  assert.equal(touched(defs, el([]), new Set()), null);
  assert.equal(touched(defs, null, new Set()), null);
});

test("appear and state triggers list what is true, and only arrivals count", () => {
  const defs = [
    { id: "p", title: "P", lines: ["p"], trigger: appear(".p") },
    { id: "q", title: "Q", lines: ["q"], trigger: when((s) => s.mode === "2d") },
  ];
  const root = { querySelector: (sel: string) => (sel === ".p" ? {} : null) } as unknown as ParentNode;
  assert.deepEqual(appeared(defs, root, new Set()), ["p"]);
  assert.deepEqual(appeared(defs, root, new Set(["p"])), []);
  const snap = { mode: "2d" } as never;
  assert.deepEqual(stated(defs, snap, new Set()), ["q"]);
  assert.equal(arrivals(defs, new Set(["p"]), ["p", "q"]), "q");
  assert.equal(arrivals(defs, new Set(["p", "q"]), ["p", "q"]), null, "already true: not an arrival");
});
