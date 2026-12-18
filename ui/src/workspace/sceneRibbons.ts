import * as T from "three";
import { heightOf, MAX_RIBBONS, type Display, type Ribbon } from "./scenePlan";

// Independent segments prevent a stray connector between successive arcs.
// Each direction mark spans the same number of screen pixels at any zoom.
export function ribbonLayer() {
  const steps = 24;
  const capacity = MAX_RIBBONS * (steps + 2) * 2;
  const position = new T.BufferAttribute(new Float32Array(capacity * 3), 3);
  const color = new T.BufferAttribute(new Float32Array(capacity * 3), 3);
  const geometry = new T.BufferGeometry();
  geometry.setAttribute("position", position);
  geometry.setAttribute("color", color);
  const mesh = new T.LineSegments(
    geometry,
    new T.LineBasicMaterial({ vertexColors: true, depthTest: false, transparent: true, opacity: 0.92 }),
  );
  mesh.frustumCulled = false;
  mesh.renderOrder = 4;
  const palette = {
    route: new T.Color(0x63fbd3),
    incoming: new T.Color(0x6fdcff),
    outgoing: new T.Color(0xffc067),
  };
  const curve = new T.QuadraticBezierCurve3();
  const a = new T.Vector3(), b = new T.Vector3(), delta = new T.Vector3();

  function draw(lines: Ribbon[], display: Display, camera: T.Camera, unit: number) {
    mesh.visible = lines.length > 0;
    if (!mesh.visible) return;
    const right = new T.Vector3().setFromMatrixColumn(camera.matrixWorld, 0);
    const up = new T.Vector3().setFromMatrixColumn(camera.matrixWorld, 1);
    let index = 0;
    function vertex(v: T.Vector3, tint: T.Color) {
      position.setXYZ(index, v.x, v.y, v.z);
      color.setXYZ(index++, tint.r, tint.g, tint.b);
    }
    for (const { from, to, kind } of lines) {
      const tint = palette[kind];
      curve.v0.set(from.x, heightOf(from, display), from.z);
      curve.v2.set(to.x, heightOf(to, display), to.z);
      curve.v1.lerpVectors(curve.v0, curve.v2, 0.5);
      if (!display.flat) curve.v1.y = Math.max(curve.v0.y, curve.v2.y) + 2;
      for (let i = 0; i < steps; i++) {
        if (kind === "incoming" && i % 3 === 2) continue;
        vertex(curve.getPoint(i / steps, a), tint);
        vertex(curve.getPoint((i + 1) / steps, b), tint);
      }
      curve.getPoint(0.65, a);
      curve.getPoint(0.64, b);
      delta.subVectors(a, b);
      const x = delta.dot(right), y = delta.dot(up);
      const size = Math.min(8 / unit, 20 * Math.hypot(x, y));
      const scale = size / Math.max(1e-8, Math.hypot(x, y));
      for (const wing of [-0.6, 0.6]) {
        b.copy(a).addScaledVector(right, (-x + wing * y) * scale).addScaledVector(up, (-y - wing * x) * scale);
        vertex(a, tint);
        vertex(b, tint);
      }
    }
    geometry.setDrawRange(0, index);
    position.needsUpdate = color.needsUpdate = true;
  }

  return { mesh, draw, dispose() { geometry.dispose(); mesh.material.dispose(); } };
}
