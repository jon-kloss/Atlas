import * as T from "three";
import { heightOf, MAX_RIBBONS, type Display, type Ribbon } from "./scenePlan.ts";

// WebGL line width is not portable. Expand each segment into two triangles
// in the orthographic camera plane to keep thickness constant at any zoom.
export function ribbonLayer() {
  const steps = 24;
  const capacity = MAX_RIBBONS * (steps * 6 + 3);
  const position = new T.BufferAttribute(new Float32Array(capacity * 3), 3);
  const color = new T.BufferAttribute(new Float32Array(capacity * 3), 3);
  const geometry = new T.BufferGeometry();
  geometry.setAttribute("position", position);
  geometry.setAttribute("color", color);
  const mesh = new T.Mesh(
    geometry,
    new T.MeshBasicMaterial({
      vertexColors: true, depthTest: false, transparent: true, opacity: 0.92,
      side: T.DoubleSide, forceSinglePass: true,
    }),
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
  const normal = new T.Vector3();

  function draw(lines: Ribbon[], display: Display, camera: T.Camera, unit: number) {
    mesh.visible = lines.length > 0;
    if (!mesh.visible) return;
    const right = new T.Vector3().setFromMatrixColumn(camera.matrixWorld, 0);
    const up = new T.Vector3().setFromMatrixColumn(camera.matrixWorld, 1);
    let index = 0;
    function vertex(v: T.Vector3, tint: T.Color, offset = 0) {
      position.setXYZ(index, v.x + normal.x * offset, v.y + normal.y * offset, v.z + normal.z * offset);
      color.setXYZ(index++, tint.r, tint.g, tint.b);
    }
    for (const { from, to, kind, confidence, bundle } of lines) {
      const tint = palette[kind];
      const weight = 1 + Math.log2(bundle?.count ?? 1) * 0.2;
      const halfWidth = (confidence === "likely" ? 0.55 : 1.15) * weight / unit;
      curve.v0.set(from.x, heightOf(from, display), from.z);
      curve.v2.set(to.x, heightOf(to, display), to.z);
      if (bundle) (kind === "incoming" ? curve.v0 : curve.v2).set(bundle.x, 0.05, bundle.z);
      curve.v1.lerpVectors(curve.v0, curve.v2, 0.5);
      if (!display.flat) curve.v1.y = Math.max(curve.v0.y, curve.v2.y) + 2;
      // Opposite links between the same pair should both remain visible.
      if (kind !== "route") {
        delta.subVectors(curve.v2, curve.v0);
        const x = delta.dot(right), y = delta.dot(up);
        const bend = Math.min(0.24, 9 / (unit * Math.max(1e-8, Math.hypot(x, y))));
        curve.v1.addScaledVector(right, -y * bend).addScaledVector(up, x * bend);
      }
      for (let i = 0; i < steps; i++) {
        if (confidence === "possible" && i % 3 === 2) continue;
        curve.getPoint(i / steps, a);
        curve.getPoint((i + 1) / steps, b);
        delta.subVectors(b, a);
        normal.copy(right).multiplyScalar(-delta.dot(up)).addScaledVector(up, delta.dot(right)).normalize();
        vertex(a, tint, halfWidth);
        vertex(a, tint, -halfWidth);
        vertex(b, tint, halfWidth);
        vertex(b, tint, halfWidth);
        vertex(a, tint, -halfWidth);
        vertex(b, tint, -halfWidth);
      }
      curve.getPoint(0.65, a);
      curve.getPoint(0.64, b);
      delta.subVectors(a, b);
      const x = delta.dot(right), y = delta.dot(up);
      const size = Math.min(8 / unit, 20 * Math.hypot(x, y));
      const scale = size / Math.max(1e-8, Math.hypot(x, y));
      vertex(a, tint);
      for (const wing of [-0.6, 0.6]) {
        b.copy(a).addScaledVector(right, (-x + wing * y) * scale).addScaledVector(up, (-y - wing * x) * scale);
        vertex(b, tint);
      }
    }
    geometry.setDrawRange(0, index);
    position.needsUpdate = color.needsUpdate = true;
  }

  return { mesh, draw, dispose() { geometry.dispose(); mesh.material.dispose(); } };
}
