import * as T from "three";
import type { Block, City, Plot } from "./geometry";

type Point = { x: number; z: number };
export type MapView = Point & { zoom: number; yaw: number; pitch: number; anchor?: string };
export type LabelMode = "Auto" | "Files" | "Folders" | "Off";
export type Display = {
  selection?: string;
  flat: boolean;
  labels: LabelMode;
  heat?: Map<string, number>;
  route: string[];
  lit: Set<string>;
};

export function createScene(
  host: HTMLElement,
  city: City,
  pick: (id: string) => void,
  visible: (ids: Set<string>) => void,
  failed: () => void,
  previous?: MapView,
) {
  const renderer = new T.WebGLRenderer({ antialias: true, alpha: true });
  const canvas = renderer.domElement;
  canvas.setAttribute("aria-label", "Interactive file blocks");
  canvas.tabIndex = 0;
  const labels = document.createElement("div");
  labels.className = "block-labels";
  const tooltip = document.createElement("div");
  tooltip.className = "block-tip";
  tooltip.hidden = true;
  host.append(canvas, labels, tooltip);
  const scene = new T.Scene(),
    camera = new T.OrthographicCamera(-1, 1, 1, -1, 0.1, 5000);
  const light = new T.DirectionalLight(0xfffaff, 2.15);
  light.position.set(-4, 10, 3);
  scene.add(light, new T.HemisphereLight(0xe1eaff, 0x56637f, 1.42));
  const cube = new T.BoxGeometry(1, 1, 1);
  const material = new T.MeshStandardMaterial({ roughness: 0.83 });
  const buildings = new T.InstancedMesh(cube, material, city.blocks.length);
  const plots = new T.InstancedMesh(cube, material, city.plots.length);
  const obj = new T.Object3D(),
    color = new T.Color();
  const routeLine = new T.Line(
    new T.BufferGeometry(),
    new T.LineBasicMaterial({
      color: 0x63fbd3,
      depthTest: false,
      transparent: true,
      opacity: 0.92,
    }),
  );
  routeLine.renderOrder = 4;
  scene.add(plots, buildings, routeLine);
  city.plots.forEach((p, i) => {
    obj.position.set(p.x, -0.14, p.z);
    obj.scale.set(p.width, 0.24, p.depth);
    obj.updateMatrix();
    plots.setMatrixAt(i, obj.matrix);
    plots.setColorAt(i, color.set(0x233143));
  });
  const initial = { x: city.width / 2, z: city.depth / 2, zoom: 1, yaw: 0.39, pitch: 0.93 };
  // Keep the developer's position through a live reindex. If packing has
  // moved a folder, follow the file nearest the old camera target.
  const goal = { ...initial };
  if (previous) {
    const { anchor, x, z, zoom, yaw, pitch } = previous;
    const file = anchor && city.byId.get(anchor);
    if (file) Object.assign(goal, { x: file.x + x, z: file.z + z, zoom, yaw, pitch });
    else Object.assign(goal, { yaw, pitch });
  }
  const view = { ...goal };
  function saveView(): MapView {
    if (goal.zoom <= 1) return { ...goal };
    let closest: Block | undefined;
    let distance = Infinity;
    for (const b of city.blocks) {
      const d = (goal.x - b.x) ** 2 + (goal.z - b.z) ** 2;
      if (d < distance) {
        distance = d;
        closest = b;
      }
    }
    return closest
      ? { ...goal, anchor: closest.id, x: goal.x - closest.x, z: goal.z - closest.z }
      : { ...goal };
  }
  const project = new T.Vector3();
  const pointer = new T.Vector2(),
    ray = new T.Raycaster();
  let frame = 0,
    width = 1,
    height = 1,
    unit = 1;
  let options: Display = { flat: false, labels: "Auto", route: [], lit: new Set() };
  let drag: { x: number; y: number; orbit: boolean; start: typeof view; moved: boolean } | undefined;
  let hovered: Block | undefined;
  const motion = matchMedia("(prefers-reduced-motion: reduce)");
  const events = new AbortController();
  const signal = events.signal;
  canvas.addEventListener("webglcontextlost", failed, { signal });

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
  function center(item?: Point, span = 9) {
    if (item)
      Object.assign(goal, { x: item.x, z: item.z, zoom: Math.max(1, Math.max(city.width, city.depth) / span) });
    else Object.assign(goal, initial);
    schedule();
  }
  function paint(next: Display) {
    options = next;
    const route = new Set(next.route);
    let peak = 1;
    if (next.heat) for (const value of next.heat.values()) peak = Math.max(peak, value);
    const mint = new T.Color(0x64e6c1),
      high = new T.Color(0xb6c2da);
    city.blocks.forEach((b, i) => {
      const h = next.flat ? 0.05 : b.height;
      obj.position.set(b.x, h / 2, b.z);
      obj.scale.set(0.88, h, 0.88);
      obj.updateMatrix();
      buildings.setMatrixAt(i, obj.matrix);
      color.set(0x657084).lerp(high, b.height / 5);
      if (next.heat) color.set(0x384d67).lerp(mint, Math.sqrt(Math.max(0, next.heat.get(b.id) ?? 0) / peak));
      if (next.lit.size && !next.lit.has(b.id)) color.multiplyScalar(0.34);
      if (next.lit.has(b.id) || route.has(b.id)) color.copy(mint);
      if (b.id === next.selection) color.set(0xffc067);
      buildings.setColorAt(i, color);
    });
    buildings.instanceMatrix.needsUpdate = true;
    if (buildings.instanceColor) buildings.instanceColor.needsUpdate = true;
    buildings.computeBoundingSphere();
    const nodes = next.route.map((id) => city.byId.get(id)).filter((b): b is Block => !!b);
    routeLine.geometry.dispose();
    const points: T.Vector3[] = [];
    if (nodes.length > 1 && nodes.length === next.route.length) {
      for (let i = 1; i < nodes.length; i++) {
        const a = nodes[i - 1],
          b = nodes[i];
        points.push(
          ...new T.QuadraticBezierCurve3(
            new T.Vector3(a.x, next.flat ? 0.1 : a.height, a.z),
            new T.Vector3((a.x + b.x) / 2, next.flat ? 0.1 : Math.max(a.height, b.height) + 2, (a.z + b.z) / 2),
            new T.Vector3(b.x, next.flat ? 0.1 : b.height, b.z),
          ).getPoints(24),
        );
      }
    }
    routeLine.visible = points.length > 0;
    routeLine.geometry = new T.BufferGeometry().setFromPoints(points);
    schedule();
  }

  function draw() {
    frame = 0;
    let moving = false;
    for (const key of ["x", "z", "zoom", "yaw", "pitch"] as const) {
      const gap = goal[key] - view[key];
      if (motion.matches || Math.abs(gap) < 0.0005 || drag) view[key] = goal[key];
      else {
        view[key] += gap * 0.22;
        moving = true;
      }
    }
    const pitch = options.flat ? Math.PI / 2 - 0.0001 : view.pitch,
      yaw = options.flat ? 0 : view.yaw;
    const cs = Math.cos(yaw),
      sn = Math.sin(yaw);
    unit =
      0.93 *
      view.zoom *
      Math.min(width / (city.width + city.depth * 0.38), height / (city.depth * 0.81 + city.width * 0.31 + 1.2));
    camera.left = -width / 2 / unit;
    camera.right = -camera.left;
    camera.top = height / 2 / unit;
    camera.bottom = -camera.top;
    camera.position.set(
      view.x + 1500 * sn * Math.cos(pitch),
      1500 * Math.sin(pitch),
      view.z + 1500 * cs * Math.cos(pitch),
    );
    camera.lookAt(view.x, 0, view.z);
    camera.updateProjectionMatrix();
    camera.updateMatrixWorld();
    renderer.render(scene, camera);
    const occupied: number[][] = [];
    const fragment = document.createDocumentFragment();
    const seen = new Set<string>();
    function label(item: Plot | Block, text: string, active = false) {
      if (options.labels === "Off" || occupied.length >= 90) return;
      const y = "height" in item && !options.flat ? item.height : 0;
      project.set(item.x, y, item.z).project(camera);
      const px = Math.round(((project.x + 1) * width) / 2),
        py = Math.round(((1 - project.y) * height) / 2);
      const half = Math.min(104, Math.ceil(text.length * 3.8) + 10);
      if (
        px < half ||
        px > width - half ||
        py < 16 ||
        py > height - 16 ||
        (px - half < 300 && py < 74) ||
        (px + half > width - 60 && py < 155)
      )
        return;
      if (occupied.some(([x, y, w]) => Math.abs(px - x) < half + w + 6 && Math.abs(py - y) < 32)) return;
      occupied.push([px, py, half]);
      const button = document.createElement("button");
      button.textContent = text;
      button.title = "path" in item ? item.path : item.name;
      button.style.left = px + "px";
      button.style.top = py + "px";
      button.style.maxWidth = half * 2 + "px";
      if (active) button.className = "active";
      button.onclick = () => ("id" in item ? pick(item.id) : center(item, Math.max(item.width, item.depth) + 2));
      fragment.append(button);
    }
    const selected = options.selection && city.byId.get(options.selection);
    if (selected) label(selected, selected.name, true);
    options.route.forEach((id, i) => {
      const b = city.byId.get(id);
      if (b) label(b, i + 1 + "  " + b.name, true);
    });
    for (const p of city.plots) {
      const folders =
        options.labels === "Folders" || (options.labels === "Auto" && unit < 30 && p.files.length > 1);
      if (folders) label(p, p.name === "." ? "Root" : p.name);
      for (const b of p.files) {
        project.set(b.x, options.flat ? 0 : b.height, b.z).project(camera);
        if (Math.abs(project.x) > 1 || Math.abs(project.y) > 1) continue;
        if (!moving && !drag) seen.add(b.id);
        if (!folders) label(b, b.name, options.lit.has(b.id));
      }
    }
    labels.replaceChildren(fragment);
    if (moving) schedule();
    else if (!drag) visible(seen);
  }

  function ground(dx: number, dy: number) {
    const a = options.flat ? 0 : view.yaw,
      c = Math.cos(a),
      s = Math.sin(a);
    const dz = dy / (options.flat ? 1 : Math.sin(view.pitch));
    return { x: (dx * c + dz * s) / unit, z: (dz * c - dx * s) / unit };
  }
  function zoom(factor: number, x = width / 2, y = height / 2) {
    const k = 1 - 1 / factor,
      d = ground(x - width / 2, y - height / 2);
    const z = T.MathUtils.clamp(goal.zoom * factor, 0.55, Math.max(6, Math.max(city.width, city.depth) / 2));
    if (z !== goal.zoom) {
      goal.x += k * d.x;
      goal.z += k * d.z;
      goal.zoom = z;
      schedule();
    }
  }
  function hit(e: PointerEvent) {
    const r = canvas.getBoundingClientRect();
    pointer.set(((e.clientX - r.left) / width) * 2 - 1, 1 - ((e.clientY - r.top) / height) * 2);
    ray.setFromCamera(pointer, camera);
    const i = ray.intersectObject(buildings, false)[0]?.instanceId;
    return i == null ? undefined : city.blocks[i];
  }
  canvas.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      tooltip.hidden = true;
      zoom(Math.exp(T.MathUtils.clamp(-e.deltaY * 0.0017, -0.6, 0.6)), e.offsetX, e.offsetY);
    },
    { passive: false, signal },
  );
  canvas.addEventListener("contextmenu", (e) => e.preventDefault(), { signal });
  canvas.addEventListener(
    "pointerdown",
    (e) => {
      canvas.setPointerCapture(e.pointerId);
      tooltip.hidden = true;
      drag = { x: e.clientX, y: e.clientY, orbit: e.shiftKey || e.button === 2, start: { ...view }, moved: false };
    },
    { signal },
  );
  let hoverFrame = 0;
  canvas.addEventListener(
    "pointermove",
    (e) => {
      if (drag) {
        const dx = e.clientX - drag.x,
          dy = e.clientY - drag.y;
        if (Math.abs(dx) + Math.abs(dy) < 4 && !drag.moved) return;
        drag.moved = true;
        const d = ground(dx, dy);
        if (drag.orbit) {
          goal.yaw = drag.start.yaw - dx / 150;
          goal.pitch = T.MathUtils.clamp(drag.start.pitch + dy / 180, 0.32, 1.53);
        } else {
          goal.x = drag.start.x - d.x;
          goal.z = drag.start.z - d.z;
        }
        schedule();
        return;
      }
      cancelAnimationFrame(hoverFrame);
      hoverFrame = requestAnimationFrame(() => {
        if (drag) return;
        hovered = hit(e);
        tooltip.hidden = !hovered;
        if (!hovered) return;
        tooltip.textContent = hovered.path + " · " + hovered.value + " lines";
        tooltip.style.left = Math.max(4, Math.min(width - tooltip.offsetWidth - 6, e.offsetX + 15)) + "px";
        tooltip.style.top = Math.max(4, Math.min(height - tooltip.offsetHeight - 6, e.offsetY + 15)) + "px";
      });
    },
    { signal },
  );
  canvas.addEventListener(
    "pointerleave",
    () => {
      cancelAnimationFrame(hoverFrame);
      tooltip.hidden = true;
    },
    { signal },
  );
  canvas.addEventListener(
    "pointercancel",
    () => {
      drag = undefined;
      schedule();
    },
    { signal },
  );
  canvas.addEventListener(
    "pointerup",
    (e) => {
      if (drag && !drag.moved && !drag.orbit) {
        const b = hit(e);
        if (b) pick(b.id);
      }
      drag = undefined;
      schedule();
    },
    { signal },
  );
  canvas.addEventListener(
    "keydown",
    (e) => {
      if (e.key === "Home") center();
      if (e.key === "+") zoom(1.4);
      if (e.key === "-") zoom(1 / 1.4);
    },
    { signal },
  );
  resize();
  return {
    paint,
    center,
    zoom,
    saveView,
    dispose() {
      events.abort();
      cancelAnimationFrame(frame);
      cancelAnimationFrame(hoverFrame);
      resizeObserver.disconnect();
      cube.dispose();
      material.dispose();
      buildings.dispose();
      plots.dispose();
      routeLine.geometry.dispose();
      routeLine.material.dispose();
      renderer.dispose();
      canvas.remove();
      labels.remove();
      tooltip.remove();
    },
  };
}
