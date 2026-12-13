// The key of building shapes by kind of file (#135, SDD 4.1). Folded away
// by default so the legend stays small; a native disclosure, so it works
// from the keyboard with no script.

import { ShapeIcon, type ShapeKind } from "../../icons";
import * as text from "../../strings";

const KINDS: { kind: ShapeKind; label: string }[] = [
  { kind: "tower", label: text.shapes.tower },
  { kind: "testTower", label: text.shapes.testTower },
  { kind: "hall", label: text.shapes.hall },
  { kind: "tile", label: text.shapes.tile },
  { kind: "drum", label: text.shapes.drum },
  { kind: "slab", label: text.shapes.slab },
  { kind: "ghost", label: text.shapes.ghost },
];

export function ShapeKey() {
  return (
    <details className="shape-key">
      <summary>{text.legend.shapes}</summary>
      <p className="quiet">{text.shapes.heading}</p>
      <ul className="shape-list">
        {KINDS.map(({ kind, label }) => (
          <li key={kind}>
            <ShapeIcon kind={kind} />
            <span>{label}</span>
          </li>
        ))}
      </ul>
    </details>
  );
}
