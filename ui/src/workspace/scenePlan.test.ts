import { test } from "node:test";
import assert from "node:assert/strict";
import { OrthographicCamera } from "three";
import { layoutCity, saveLayout } from "./geometry.ts";
import { ribbonLayer } from "./sceneRibbons.ts";
import {
  frameTiles, MAX_BUILDINGS, nearest, offerLabels, restoreView, ribbons, styleTree, tileTree, viewport, visibleIds,
  type Display,
} from "./scenePlan.ts";

const row = (i: number, folder = "lib") => ({ path: folder + "/file" + i, id: String(i), value: i });
const defaults: Display = { flat: false, labels: "Auto", route: [], lit: new Set() };

test("filtering preserves the city and removes hidden files from aggregates, labels and picks", () => {
  const city = layoutCity([row(1), row(2), row(3), row(4)]);
  const tree = tileTree(city)!;
  const saved = saveLayout(city);
  const all = () => true;
  const metrics = new Map([["1", { height: 42, color: "#555", landmark: true, hub: true }]]);
  for (const flat of [false, true]) {
    const matched = new Set(["2", "4"]);
    styleTree(tree, { ...defaults, flat, metrics, matched, selection: "1" }, new Set(["3"]));
    assert.equal(tree.count, 2);
    assert.equal(tree.priority, 0);
    assert.ok(matched.has(tree.sample.id));
    assert.equal(tree.hasLandmark, false);
    assert.ok(tree.height < 42);
    assert.deepEqual(visibleIds(tree, all), matched);
    const tiles = frameTiles(tree, all, 50);
    assert.deepEqual(new Set(tiles.map(t => t.sample.id)), matched);
    const labels: string[] = [];
    offerLabels(tiles, all, "Files", 50, t => labels.push(t.sample.id), () => false);
    assert.deepEqual(new Set(labels), matched);
    styleTree(tree, { ...defaults, flat, matched: new Set(["3"]) }, new Set());
    const distant = frameTiles(tree, all, 0.1);
    assert.equal(distant.length, 1);
    assert.equal(distant[0].children, undefined);
    assert.equal(distant[0].sample.id, "3");
    styleTree(tree, { ...defaults, flat, matched: new Set() }, new Set());
    assert.deepEqual(frameTiles(tree, all, 50), []);
    assert.equal(visibleIds(tree, all).size, 0);
    styleTree(tree, { ...defaults, flat, metrics }, new Set());
    assert.equal(tree.count, 4);
    assert.equal(tree.hasLandmark, true);
    assert.equal(saveLayout(city), saved);
  }
});

test("a filter hides connection endpoints and never jumps a missing route stop", () => {
  const city = layoutCity([row(1), row(2), row(3), row(4)]);
  const options = {
    ...defaults, matched: new Set(["1", "3", "4"]), selection: "1",
    route: ["1", "2", "3", "4"], incoming: new Set(["2", "3"]), outgoing: new Set(["2", "4"]),
  };
  assert.deepEqual(ribbons(city, options).map(l => [l.kind, l.from.id, l.to.id]), [
    ["route", "3", "4"], ["incoming", "3", "1"], ["outgoing", "1", "4"],
  ]);
  assert.deepEqual(ribbons(city, { ...options, selection: "2", route: [] }), []);
});

test("overview marks follow measured file ids even inside a group and clear on refresh", () => {
  const city = layoutCity([row(1), row(2), row(3)]);
  const metric = { height: 1, color: "#000", landmark: false, hub: false };
  const metrics = new Map([
    ["1", { ...metric, landmark: true, hub: true }],
    ["2", { ...metric, hub: true }],
    ["3", { ...metric, height: 5 }],
    ["removed", { ...metric, landmark: true }],
  ]);
  const tree = tileTree(city)!;
  styleTree(tree, { ...defaults, metrics }, new Set());
  const tiles = frameTiles(tree, () => true, 0.1);
  assert.equal(tiles.length, 1);
  function candidates(mode: Display["labels"], slots = 60) {
    const offered: string[] = [];
    offerLabels(tiles, () => true, mode, 0.1, (t, kind) => {
      offered.push(kind === "file" || kind === "hub" ? t.sample.id : kind);
    }, () => offered.length >= slots);
    return offered;
  }
  assert.deepEqual(candidates("Auto"), ["1", "folder", "2"]);
  assert.deepEqual(candidates("Auto", 2), ["1", "folder"]);
  assert.deepEqual(candidates("Off"), []);
  assert.deepEqual(candidates("Folders"), ["folder"]);
  assert.deepEqual(candidates("Files"), ["1", "2", "group"]);
  styleTree(tree, defaults, new Set());
  assert.deepEqual(candidates("Auto"), ["folder"]);
});

test("colliding hubs cannot consume unbounded placement attempts", () => {
  const city = layoutCity(Array.from({ length: 1000 }, (_, i) => row(i)));
  const metrics = new Map(city.blocks.map((b) => [b.id, { height: 1, color: "#000", hub: true, landmark: false }]));
  const tree = tileTree(city)!;
  styleTree(tree, { ...defaults, metrics }, new Set());
  const attempts: string[] = [];
  offerLabels([tree], () => true, "Auto", 1, (t, kind) => {
    if (kind === "hub") attempts.push(t.sample.id);
  }, () => false);
  assert.equal(attempts.length, 10);
  const leaves = frameTiles(tree, () => true, 64);
  const files = new Set<string>();
  let marked = 0;
  offerLabels(leaves, () => true, "Files", 64, (t, kind) => {
    if (kind === "hub") marked++;
    assert.ok(!files.has(t.sample.id));
    files.add(t.sample.id);
  }, () => false);
  assert.equal(marked, 10);
  assert.equal(files.size, city.blocks.length);
});

test("an earlier-sorting file reuses a deletion and overflow never repacks surviving files", () => {
  const first = layoutCity([row(1), row(2), row(3), row(4), row(5, "app")]);
  const raw = saveLayout(first);
  assert.ok(!raw.includes("file"));
  const changed = [row(0), row(2), row(3), row(4), row(5, "app"), row(6, "new")];
  for (let i = 7; i < 80; i++) changed.push(row(i));
  const live = layoutCity(changed, first);
  assert.deepEqual(live, layoutCity([...changed].reverse(), raw));
  for (const b of first.blocks) {
    const after = live.byId.get(b.id === "1" ? "0" : b.id)!;
    assert.deepEqual([after.x, after.z], [b.x, b.z]);
  }
  assert.equal(new Set(live.blocks.map((b) => b.x + "/" + b.z)).size, changed.length);
  const removed = changed.filter((r) => r.id !== "4" && r.id !== "2");
  const holes = layoutCity(removed, live);
  assert.deepEqual(layoutCity(removed, saveLayout(holes)), holes);
  assert.deepEqual(layoutCity(removed, "invalid"), layoutCity(removed));
  assert.deepEqual(layoutCity(removed, '[[0,0,1,1,"1"],[0,0,1,1,"2"]]'), layoutCity(removed));
});

test("a deleted anchor preserves absolute camera coordinates, zoom and orbit", () => {
  const city = layoutCity([row(1)]);
  const target = { x: 8, z: 12, yaw: 0.3, pitch: 1.5, zoom: 11 };
  const saved = { ...target, anchor: "2", origin: { x: 7, z: 12 } };
  assert.deepEqual(restoreView(city, saved), target);
  const followed = restoreView(city, { ...saved, anchor: "1" });
  assert.ok(Math.abs(followed.x - (1 + city.blocks[0].x)) < 1e-9);
  assert.ok(Math.abs(followed.z - city.blocks[0].z) < 1e-9);
});

test("the 65,536-file overview keeps every file in budget, then refines a single visible group", () => {
  const city = layoutCity(Array.from({ length: 65536 }, (_, i) => row(i)));
  const tree = tileTree(city)!;
  const all = () => true;
  const crowded = frameTiles(tree, all, 64);
  assert.ok(crowded.length <= MAX_BUILDINGS);
  assert.equal(crowded.reduce((n, t) => n + t.count, 0), city.blocks.length);
  const distant = frameTiles(tree, all, 1);
  assert.ok(distant.length < crowded.length);
  const group = distant.find((t) => t.children)!;
  const inside = viewport(group, Math.PI / 2, 0, group.width, group.depth);
  const near = frameTiles(tree, inside, 40);
  assert.ok(near.every((t) => !t.children));
  assert.equal(near.length, group.count);
  assert.deepEqual(new Set(near.map((t) => t.sample.id)), visibleIds(tree, inside));
  assert.equal(frameTiles(tree, viewport({ x: -80, z: -80 }, 1, 0, 12, 12), 30).length, 0);
});

test("metric height, flat view, highlights and directional keyboard focus apply to drawn tiles", () => {
  const city = layoutCity([row(1), row(2), row(3)]);
  const tree = tileTree(city)!;
  const metrics = new Map([["2", { height: 8, color: "#ff4400", landmark: false, hub: false }]]);
  styleTree(tree, { ...defaults, metrics, selection: "1" }, new Set());
  assert.equal(tree.height, 8);
  assert.equal(tree.sample.id, "1");
  styleTree(tree, { ...defaults, metrics, flat: true, preview: "3" }, new Set());
  assert.equal(tree.height, 0.05);
  assert.equal(tree.sample.id, "3");
  styleTree(tree, { ...defaults, metrics, flat: true }, new Set());
  assert.equal(tree.height, 0.05);
  assert.equal(tree.sample.id, "2");
  const tiles = frameTiles(tree, () => true, 50);
  const items = tiles.map((tile, i) => ({ x: i * 20, y: i, tile }));
  assert.equal(nearest(items, items[1], 1, 0), tiles[2]);
  assert.equal(nearest(items, items[1], -1, 0), tiles[0]);
  assert.equal(nearest(items, items[0], 0, -1), undefined);
});

test("focus and route ribbons share one budget and never bridge missing nodes", () => {
  const city = layoutCity(Array.from({ length: 500 }, (_, i) => row(i)));
  const route = city.blocks.map((b) => b.id);
  const options = {
    ...defaults, selection: "0", incoming: new Set(route.slice(1, 200)), outgoing: new Set(route.slice(200)),
  };
  const focus = ribbons(city, options);
  assert.equal(focus.length, 150);
  assert.equal(focus.filter((l) => l.kind === "incoming" && l.to.id === "0").length, 75);
  assert.equal(focus.filter((l) => l.kind === "outgoing" && l.from.id === "0").length, 75);
  assert.equal(focus.reduce((n, l) => n + (l.bundle?.count ?? 1), 0), route.length - 1);
  const path = ribbons(city, { ...options, route });
  assert.equal(path.length, 150);
  assert.ok(path.every((l, i) => l.kind === "route" && l.from.id === route[i] && l.to.id === route[i + 1]));
  assert.equal(ribbons(city, { ...defaults, route: ["1", "missing", "2"] }).length, 0);
});

test("a long flow follows the selected stop and keeps the original destination confidence", () => {
  const city = layoutCity(Array.from({ length: 500 }, (_, i) => row(i)));
  const route = city.blocks.map((b) => b.id);
  const routeConfidence = route.map((_, i) => i === 305 ? "possible" as const : "likely" as const);
  const lines = ribbons(city, { ...defaults, route, routeConfidence, selection: route[305] });
  assert.equal(lines.length, 150);
  assert.equal(lines[74].to.id, route[305]);
  assert.equal(lines[74].confidence, "possible");
  assert.equal(lines[75].confidence, "likely");
  const end = ribbons(city, { ...defaults, route, selection: route.at(-1) });
  assert.equal(end.at(-1)?.to.id, route.at(-1));
});

test("strong connections stay separate while weaker ones bundle first by folder", () => {
  const city = layoutCity(Array.from({ length: 301 }, (_, i) => row(i, i % 2 ? "lib" : "app")));
  const outgoing = new Set(city.blocks.map((b) => b.id));
  const lines = ribbons(city, {
    ...defaults, selection: "0", outgoing,
    outgoingConfidence: new Map([...outgoing].map((id) => [id, id === "299" ? "exact" : "possible"])),
  });
  assert.equal(lines.length, 150);
  assert.equal(lines[0].to.id, "299");
  assert.equal(lines[0].bundle, undefined);
  assert.equal(lines.filter((l) => l.bundle).length, 2);
  assert.equal(lines.reduce((n, l) => n + (l.bundle?.count ?? 1), 0), 300);
});

test("confidence controls dash gaps and screen width independently of direction", () => {
  const city = layoutCity([row(1), row(2)]);
  const camera = new OrthographicCamera();
  camera.position.y = 10;
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld();
  const layer = ribbonLayer();
  function measure(confidence: "exact" | "resolved" | "likely" | "possible", incoming: boolean) {
    const map = new Map([["2", confidence]]);
    const files = new Set(map.keys());
    const focus = incoming ? { incoming: files, incomingConfidence: map } : { outgoing: files, outgoingConfidence: map };
    const lines = ribbons(city, { ...defaults, selection: "1", ...focus });
    layer.draw(lines, defaults, camera, 80);
    const { attributes, drawRange } = layer.mesh.geometry;
    const p = attributes.position;
    const width = Math.hypot(p.getX(1) - p.getX(0), p.getY(1) - p.getY(0), p.getZ(1) - p.getZ(0));
    return { vertices: drawRange.count, width };
  }
  const solid = measure("exact", true);
  assert.equal(solid.vertices, measure("resolved", false).vertices);
  assert.ok(measure("likely", true).width < solid.width);
  assert.ok(measure("possible", false).vertices < solid.vertices);
  assert.ok(measure("possible", true).vertices < solid.vertices);
  layer.dispose();
});
