import * as T from "three";
import { Key, keyOf } from "../input/message";
import { mapTakesTab } from "../input/tabRule";
import { motionPreference } from "../motion";
import { blockSceneStrings as strings } from "../strings/blocksScene";
import type { Block, City, Plot } from "./geometry";
import {
  PRIORITY, routeStart, frameTiles, heightOf, metricHeight, MAX_BUILDINGS, MAX_LABELS, nearest, offerLabels, restoreView, ribbons, styleTree,
  tileTree, viewport, visibleIds, type Display, type MapView, type Point, type Projected, type Tile,
} from "./scenePlan";
import { attachMapInput } from "./mapInput";
import { ribbonLayer } from "./sceneRibbons";

export type { Display, LabelMode, MapView } from "./scenePlan";

export function createScene(
  host: HTMLElement,
  city: City,
  pick: (id: string) => void,
  visible: (ids: Set<string>) => void,
  failed: () => void,
  previous?: MapView,
  clear?: () => void,
  navigate: (delta: -1 | 1) => void = () => {},
) {
  const tree = tileTree(city);
  const renderer = new T.WebGLRenderer({ antialias: true, alpha: true });
  const canvas = renderer.domElement;
  canvas.setAttribute("aria-label", strings.map);
  canvas.setAttribute("aria-description", strings.help);
  canvas.tabIndex = 0;
  canvas.dataset.searchMap = "";
  const labels = document.createElement("div");
  labels.className = "block-labels";
  const tooltip = document.createElement("div");
  tooltip.className = "block-tip";
  tooltip.hidden = true;
  const status = document.createElement("div");
  status.className = "visually-hidden";
  status.setAttribute("role", "status");
  host.append(canvas, labels, tooltip, status);
  const scene = new T.Scene();
  const distance = Math.max(1500, Math.hypot(city.width, city.depth) * 2);
  const camera = new T.OrthographicCamera(-1, 1, 1, -1, 0.1, distance * 3);
  const light = new T.DirectionalLight(0xfffaff, 2.15);
  light.position.set(-4, 10, 3);
  scene.add(light, new T.HemisphereLight(0xe1eaff, 0x56637f, 1.42));
  const cube = new T.BoxGeometry(1, 1, 1);
  const material = new T.MeshStandardMaterial({ roughness: 0.83 });
  const buildings = new T.InstancedMesh(cube, material, Math.min(MAX_BUILDINGS, city.blocks.length));
  const plots = new T.InstancedMesh(cube, material, Math.min(MAX_BUILDINGS, city.plots.length));
  const obj = new T.Object3D(), color = new T.Color(), high = new T.Color(0xb6c2da);
  const arcs = ribbonLayer();
  scene.add(plots, buildings, arcs.mesh);
  const initial = { x: city.width / 2, z: city.depth / 2, zoom: 1, yaw: 0.39, pitch: 0.93 };
  const goal = previous ? restoreView(city, previous) : { ...initial };
  let beforePreview: typeof goal | undefined;
  const view = { ...goal };
  function saveView(): MapView {
    const target = beforePreview ?? goal;
    let closest: Block | undefined;
    let distance = Infinity;
    for (const b of city.blocks) {
      const d = (target.x - b.x) ** 2 + (target.z - b.z) ** 2;
      if (d < distance) {
        distance = d;
        closest = b;
      }
    }
    return closest
      ? { ...target, anchor: closest.id, origin: { x: closest.x, z: closest.z } }
      : { ...target };
  }

  const project = new T.Vector3(), pointer = new T.Vector2(), ray = new T.Raycaster();
  let frame = 0, width = 1, height = 1, unit = 1;
  let options: Display = { flat: false, labels: "Auto", route: [], lit: new Set() };
  let lines = ribbons(city, options);
  let tiles: Tile[] = [];
  let projected: Projected[] = [];
  let focused: Tile | undefined;
  let restoreKey: string | undefined;
  const tileKey = (tile: Tile) => tile.children ? "group/" + tile.x + "/" + tile.z : tile.sample.id;
  function focusKey() {
    if (document.activeElement === canvas) return focused ? "canvas/" + tileKey(focused) : "canvas";
    if (labels.contains(document.activeElement)) return (document.activeElement as HTMLElement).dataset.key;
  }
  let drag = false;
  const motion = motionPreference();
  const events = new AbortController();
  const signal = events.signal;
  canvas.addEventListener("webglcontextlost", failed, { signal });

  let flightStart = 0;
  function schedule() {
    if (!frame) frame = requestAnimationFrame(draw);
  }
  function resize() {
    width = Math.max(1, host.clientWidth);
    height = Math.max(1, host.clientHeight);
    renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    renderer.setSize(width, height);
    schedule();
  }
  const resizeObserver = new ResizeObserver(resize);
  resizeObserver.observe(host);
  const size = Math.max(city.width, city.depth, 1);
  function target(item: Point, span: number) {
    Object.assign(goal, { x: item.x, z: item.z, zoom: Math.max(span === 5 ? 1.6 : 1, size / span) });
    schedule();
  }
  function center(item?: Point, span = 9) {
    beforePreview = undefined;
    if (item) target(item, span);
    else {
      Object.assign(goal, initial);
      schedule();
    }
  }
  function preview(id?: string) {
    const b = id && city.byId.get(id);
    if (b) {
      beforePreview ??= { ...goal };
      target(b, 9);
    } else if (beforePreview) {
      Object.assign(goal, beforePreview);
      beforePreview = undefined;
      schedule();
    }
  }
  function paint(next: Display) {
    if (options.matched !== next.matched) {
      tooltip.hidden = true;
      entered = undefined;
    }
    options = next;
    if (tree) styleTree(tree, next, new Set(next.route));
    lines = ribbons(city, options);
    schedule();
  }

  function submit() {
    const ground = new Set<Plot>();
    const dim = options.lit.size || options.incoming || options.outgoing;
    tiles.forEach((t, i) => {
      if (t.plot && ground.size + tiles.length < MAX_BUILDINGS) ground.add(t.plot);
      obj.position.set(t.x, t.height / 2, t.z);
      obj.scale.set(t.width, t.height, t.depth);
      obj.updateMatrix();
      buildings.setMatrixAt(i, obj.matrix);
      const metric = options.metrics?.get(t.sample.id);
      if (metric) color.set(metric.color);
      else color.set(0x657084).lerp(high, t.sample.height / 5);
      if (options.flat) color.multiplyScalar(0.36 + 0.64 * metricHeight(t.sample, options) / 5);
      if (t.priority === PRIORITY.selection) color.set(0xffc067);
      else if (t.priority === PRIORITY.preview) color.set(0xf3f9ff);
      else if (t.priority === PRIORITY.incoming) color.set(0x6fdcff);
      else if (t.priority === PRIORITY.outgoing) color.set(0xffc067);
      else if (t.priority === PRIORITY.normal && dim) color.multiplyScalar(0.34);
      buildings.setColorAt(i, color);
    });
    buildings.count = tiles.length;
    plots.count = 0;
    for (const p of ground) {
      obj.position.set(p.x, -0.14, p.z);
      obj.scale.set(p.width, 0.24, p.depth);
      obj.updateMatrix();
      plots.setMatrixAt(plots.count, obj.matrix);
      plots.setColorAt(plots.count++, color.set(0x233143));
    }
    for (const mesh of [buildings, plots]) {
      mesh.instanceMatrix.needsUpdate = true;
      if (mesh.instanceColor) mesh.instanceColor.needsUpdate = true;
      mesh.computeBoundingSphere();
    }
    arcs.draw(lines, options, camera, unit);
  }

  function screen(item: Point, y: number) {
    project.set(item.x, y, item.z).project(camera);
    return { x: Math.round(((project.x + 1) * width) / 2), y: Math.round(((1 - project.y) * height) / 2) };
  }
  function groupName(t: Tile) {
    return t.plot ? (t.plot.name === "." ? strings.root : t.plot.name) : strings.group(t.count);
  }
  function describe(t: Tile) {
    return t.children ? strings.zoomGroup(groupName(t)) : strings.file(t.sample.path, t.sample.value);
  }
  function activate(t: Tile) {
    if (!t.count) return;
    if (!t.children) return pick(t.sample.id);
    center(t, Math.min(size / (goal.zoom * 1.5), Math.max(t.width, t.depth) + 2));
  }
  let reserved: DOMRect[] = [];
  function drawLabels(inView: (tile: Tile) => boolean) {
    const activeKey = labels.contains(document.activeElement) ? focusKey() : restoreKey;
    const occupied: number[][] = [];
    const fragment = document.createDocumentFragment();
    const placed = new Set<string>();
    // As in native placement, try a minimum number of candidates on slow
    // frames. Build the DOM after placement so it doesn't consume that time.
    const deadline = performance.now() + 0.5;
    let attempts = 0;
    const full = () => occupied.length >= MAX_LABELS || (attempts >= 8 && performance.now() > deadline);
    const buttons: (() => void)[] = [];
    function label(key: string, item: Point, y: number, text: string, title: string, click: () => void, active = false, landmark = false) {
      if (placed.has(key)) return;
      if (options.labels === "Off" || full()) return;
      attempts++;
      const { x: px, y: py } = screen(item, y);
      const half = Math.min(104, Math.ceil(text.length * 3.8) + 10);
      if (px < half || px > width - half || py < 16 || py > height - 16) return;
      // On adjacent roofs a small vertical stagger keeps both names
      // readable while their anchors remain over the corresponding files.
      const offsets = landmark ? [0, -32, 32, -64, 64, -96, 96] : unit >= 40 ? [0, -24, 24] : [0];
      const top = offsets.map((dy) => py + dy).find((y) =>
        y >= 16 && y <= height - 16 &&
        !reserved.some((r) => px + half > r.left - 6 && px - half < r.right + 6 &&
          y > r.top - 16 && y < r.bottom + 16) &&
        !occupied.some(([x, other, w]) => Math.abs(px - x) < half + w + 6 && Math.abs(y - other) < 32));
      if (top === undefined) return;
      placed.add(key);
      occupied.push([px, top, half]);
      buttons.push(() => {
        const button = document.createElement("button");
        button.dataset.key = key;
        button.textContent = text;
        button.title = title;
        button.style.left = px + "px";
        button.style.top = top + "px";
        button.style.maxWidth = half * 2 + "px";
        if (active) button.className = "active";
        if (landmark) button.classList.add("landmark");
        button.onclick = click;
        fragment.append(button);
      });
    }
    function fileLabel(b: Block, text: string, active: boolean, showHub = true) {
      if (options.matched && !options.matched.has(b.id)) return;
      const metric = options.metrics?.get(b.id);
      const title = metric?.landmark ? strings.landmark(b.path) : b.path;
      label(b.id, b, heightOf(b, options), showHub && metric?.hub ? strings.hub(text) : text,
        title, () => pick(b.id), active, metric?.landmark);
    }
    for (const id of [options.selection, options.preview]) {
      const b = id && city.byId.get(id);
      if (b) fileLabel(b, b.name, true);
    }
    for (let i = routeStart(options, MAX_LABELS); i < options.route.length && !full(); i++) {
      const b = city.byId.get(options.route[i]);
      if (b) fileLabel(b, strings.step(i + 1, b.name), true);
    }
    offerLabels(tiles, inView, options.labels, unit, (t, kind) => {
      if (kind === "folder" && t.plot) {
        const p = t.plot;
        label("plot/" + p.x + "/" + p.z, p, 0, groupName(t), p.name, () => center(p, Math.max(p.width, p.depth) + 2));
      } else if (kind === "group") {
        label(tileKey(t), t, t.height, strings.group(t.count), describe(t), () => activate(t), !!t.priority);
      } else {
        fileLabel(t.sample, t.sample.name, !!t.priority, kind === "hub" || !!t.hasLandmark);
      }
    }, full);
    for (const append of buttons) append();
    labels.replaceChildren(fragment);
    if (activeKey && !activeKey.startsWith("canvas") && (!restoreKey || document.activeElement === canvas)) {
      const match = Array.from(labels.querySelectorAll("button")).find((b) => b.dataset.key === activeKey);
      (match ?? canvas).focus({ preventScroll: true });
    }
    canvas.dataset.labels = String(occupied.length);
  }

  function draw(now: number) {
    frame = 0;
    if (!flightStart) flightStart = now;
    let moving = false;
    for (const key of ["x", "z", "zoom", "yaw", "pitch"] as const) {
      const gap = goal[key] - view[key];
      if (motion.matches || now - flightStart >= 800 || Math.abs(gap) < 0.0005 || drag) view[key] = goal[key];
      else {
        view[key] += gap * 0.22;
        moving = true;
      }
    }
    const pitch = options.flat ? Math.PI / 2 - 0.0001 : view.pitch;
    const yaw = options.flat ? 0 : view.yaw;
    const cs = Math.cos(yaw), sn = Math.sin(yaw);
    unit = 0.93 * view.zoom * Math.min(
      width / (city.width + city.depth * 0.38 || 1),
      // The target sits at ground level. Reserve both half-extents for
      // the projected height of a five-unit tower at the default pitch.
      height / (city.depth * 0.81 + city.width * 0.31 + 6.2),
    );
    camera.left = -width / 2 / unit;
    camera.right = -camera.left;
    camera.top = height / 2 / unit;
    camera.bottom = -camera.top;
    camera.position.set(
      view.x + distance * sn * Math.cos(pitch),
      distance * Math.sin(pitch),
      view.z + distance * cs * Math.cos(pitch),
    );
    camera.lookAt(view.x, 0, view.z);
    camera.updateProjectionMatrix();
    camera.updateMatrixWorld();
    const inView = viewport(view, pitch, yaw, width / unit, height / unit);
    tiles = tree ? frameTiles(tree, inView, unit) : [];
    submit();
    renderer.render(scene, camera);
    drawLabels(inView);
    projected = tiles.map((tile) => ({ tile, ...screen(tile, tile.height / 2) }))
      .filter((p) => p.x >= 0 && p.x <= width && p.y >= 0 && p.y <= height);
    if (restoreKey) {
      if (document.activeElement === canvas) {
        const key = restoreKey.replace(/^canvas\//, "");
        focusTile(projected.find((p) => tileKey(p.tile) === key)?.tile);
      }
      restoreKey = undefined;
    }
    if (focused) {
      const pos = projected.find((p) => p.tile === focused);
      if (pos) tip(describe(focused), pos.x, pos.y);
      else focusTile(undefined);
    }
    Object.assign(canvas.dataset, {
      buildings: buildings.count, zoom: view.zoom, x: view.x, z: view.z, preview: options.preview ?? "",
      ribbons: lines.length, incoming: lines.filter((l) => l.kind === "incoming").length,
      outgoing: lines.filter((l) => l.kind === "outgoing").length,
    });
    if (moving) schedule();
    else {
      flightStart = 0;
      if (!drag && tree) visible(visibleIds(tree, inView));
    }
  }

  function ground(dx: number, dy: number) {
    const a = options.flat ? 0 : view.yaw, c = Math.cos(a), s = Math.sin(a);
    const dz = dy / (options.flat ? 1 : Math.sin(view.pitch));
    return { x: (dx * c + dz * s) / unit, z: (dz * c - dx * s) / unit };
  }
  function zoom(factor: number, x = width / 2, y = height / 2) {
    const z = T.MathUtils.clamp(goal.zoom * factor, 0.55, Math.max(6, size / 2));
    if (z === goal.zoom) return;
    const k = 1 - goal.zoom / z, d = ground(x - width / 2, y - height / 2);
    goal.x += k * d.x;
    goal.z += k * d.z;
    goal.zoom = z;
    schedule();
  }
  function hit(e: MouseEvent) {
    const r = canvas.getBoundingClientRect();
    pointer.set(((e.clientX - r.left) / width) * 2 - 1, 1 - ((e.clientY - r.top) / height) * 2);
    ray.setFromCamera(pointer, camera);
    const i = ray.intersectObject(buildings, false)[0]?.instanceId;
    return i == null || !tiles[i]?.count ? undefined : tiles[i];
  }
  function tip(text: string, x: number, y: number) {
    tooltip.textContent = text;
    tooltip.hidden = false;
    tooltip.style.left = Math.max(4, Math.min(width - tooltip.offsetWidth - 6, x + 15)) + "px";
    tooltip.style.top = Math.max(4, Math.min(height - tooltip.offsetHeight - 6, y + 15)) + "px";
  }
  function focusTile(tile?: Tile) {
    focused = tile;
    status.textContent = tile ? describe(tile) : "";
    canvas.dataset.focused = tile ? (tile.children ? "group" : tile.sample.id) : "";
    tooltip.hidden = true;
    tooltip.style.outline = tile ? "2px solid var(--mint)" : "";
    const pos = projected.find((p) => p.tile === tile);
    if (pos && tile) tip(describe(tile), pos.x, pos.y);
  }
  canvas.addEventListener("blur", () => focusTile(), { signal });
  attachMapInput(canvas, signal, {
    focus: () => focusTile(),
    dragging(active) {
      if (active && !drag) Object.assign(goal, view);
      drag = active;
      if (!drag) schedule();
    },
    hover(e) {
      if (focused || drag) return;
      const hovered = e && hit(e);
      if (e && hovered) tip(describe(hovered), e.offsetX, e.offsetY);
      else tooltip.hidden = true;
    },
    pan(dx, dy) {
      const d = ground(dx, dy);
      goal.x -= d.x;
      goal.z -= d.z;
      schedule();
    },
    zoom,
    rotate(radians) {
      goal.yaw += radians;
      schedule();
    },
    tilt(pixels) {
      goal.pitch = T.MathUtils.clamp(goal.pitch + pixels / 180, 0.32, 1.53);
      schedule();
    },
    click(e, double) {
      const tile = hit(e);
      if (double) {
        if (!tile) zoom(0.5);
        else if (!tile.children) center(tile, 5);
      } else if (tile) activate(tile);
      else clear?.();
    },
    fit: () => center(),
    navigate,
  });

  let lastEnter = 0;
  let entered: Tile | undefined;
  function zoomEntered(time: number) {
    if (!entered || !lastEnter || time - lastEnter >= 500) return false;
    center(entered, 5);
    entered = undefined;
    return true;
  }
  canvas.addEventListener(
    "keydown",
    (e) => {
      if (e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey) return;
      const key = keyOf(e);
      const middle = { x: width / 2, y: height / 2 };
      if (key === Key.tab) {
        if (!mapTakesTab(e, !!focused, false) || !projected.length) return;
        focusTile(projected.find((p) => p.tile.sample.id === options.selection)?.tile ?? nearest(projected, middle));
      } else if (key === Key.escape) {
        if (focused) focusTile();
        else if (clear) clear();
        else return;
      } else if (key === Key.enter) {
        if (e.repeat) return;
        const tile = focused ?? nearest(projected, middle);
        if (!tile) return;
        focusTile(tile);
        if (tile !== entered || !zoomEntered(e.timeStamp)) {
          entered = tile.children ? undefined : tile;
          lastEnter = e.timeStamp;
          activate(tile);
        }
      } else if (key === Key.home) center();
      else if (key === Key.zoomIn) zoom(1.4);
      else if (key === Key.zoomOut) zoom(1 / 1.4);
      else if (key === Key.backspace) zoom(0.5);
      else if (key === Key.rotateLeft || key === Key.rotateRight) {
        goal.yaw += key === Key.rotateLeft ? -0.15 : 0.15;
        schedule();
      } else if (key === Key.tiltUp || key === Key.tiltDown) {
        goal.pitch = T.MathUtils.clamp(goal.pitch + (key === Key.tiltUp ? 0.1 : -0.1), 0.32, 1.53);
        schedule();
      } else {
        const dx = key === Key.left || key === Key.panLeft ? -1 : key === Key.right || key === Key.panRight ? 1 : 0;
        const dy = key === Key.up || key === Key.panUp ? -1 : key === Key.down || key === Key.panDown ? 1 : 0;
        if (!dx && !dy) return;
        if (focused && key <= Key.right) {
          const origin = projected.find((p) => p.tile === focused) ?? middle;
          focusTile(nearest(projected, origin, dx, dy) ?? focused);
        } else {
          focusTile();
          const d = ground(dx * 48, dy * 48);
          goal.x += d.x;
          goal.z += d.z;
          schedule();
        }
      }
      if (key !== Key.enter) lastEnter = 0;
      e.preventDefault();
    },
    { signal },
  );
  resize();
  return {
    paint,
    reserve(rects: DOMRect[]) {
      reserved = rects;
      schedule();
    },
    center,
    preview,
    zoom,
    saveView,
    restore(saved: MapView) {
      beforePreview = undefined;
      Object.assign(goal, restoreView(city, saved));
      schedule();
    },
    zoomEntered,
    focusKey,
    focus(key: string) {
      restoreKey = key;
      canvas.focus({ preventScroll: true });
    },
    dispose() {
      events.abort();
      cancelAnimationFrame(frame);
      resizeObserver.disconnect();
      cube.dispose();
      material.dispose();
      buildings.dispose();
      plots.dispose();
      arcs.dispose();
      renderer.dispose();
      canvas.remove();
      labels.remove();
      tooltip.remove();
      status.remove();
    },
  };
}
