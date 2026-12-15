// The few icons the interface needs, drawn as inline SVG from the theme's
// tokens (no icon library, SDD 18.8). Every icon is decorative: the text
// next to it names it, so each is hidden from assistive technology.

import type { ReactNode } from "react";

function Svg({ children, size = 20 }: { children: ReactNode; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinejoin="round"
      strokeLinecap="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

/** Lenses: three stacked layers. */
export function LensesIcon() {
  return (
    <Svg>
      <path d="M12 4 3 9l9 5 9-5-9-5Z" />
      <path d="m3 13 9 5 9-5" />
      <path d="m3 17 9 5 9-5" opacity="0.5" />
    </Svg>
  );
}

/** Tools: a node with three arrows leaving it. */
export function ToolsIcon() {
  return (
    <Svg>
      <circle cx="7" cy="12" r="2.5" />
      <path d="M9.5 11 18 5M9.5 12H19M9.5 13l8.5 6" />
      <path d="m15 4.5 3 .5-.8 3M16.5 10.2 19 12l-2.5 1.8M15.2 19.2l2.8-.2-.6-2.9" opacity="0.7" />
    </Svg>
  );
}

export type ShapeKind = "tower" | "testTower" | "hall" | "tile" | "drum" | "slab" | "ghost";

/** The seven building shapes of SDD 4.1, as small outline drawings. */
export function ShapeIcon({ kind }: { kind: ShapeKind }) {
  switch (kind) {
    case "tower":
      return (
        <Svg size={22}>
          <path d="M8 21V6l4-3 4 3v15Z" />
          <path d="M8 6h8" />
        </Svg>
      );
    case "testTower":
      return (
        <Svg size={22}>
          <path d="M8 21V6l4-3 4 3v15Z" />
          <path d="M9 7l5-3M9 10l7-4M8 12l8-5" strokeWidth="1" />
        </Svg>
      );
    case "hall":
      return (
        <Svg size={22}>
          <path d="M3 18v-7h18v7Z" />
          <path d="M3 11l9-4 9 4" />
        </Svg>
      );
    case "tile":
      return (
        <Svg size={22}>
          <path d="M3 15l9-4 9 4-9 4-9-4Z" />
        </Svg>
      );
    case "drum":
      return (
        <Svg size={22}>
          <ellipse cx="12" cy="7" rx="7" ry="3" />
          <path d="M5 7v10c0 1.7 3.1 3 7 3s7-1.3 7-3V7" />
        </Svg>
      );
    case "slab":
      return (
        <Svg size={22}>
          <path d="M5 4h14v17H5Z" />
          <path d="M8 9h8M8 13h8M8 17h5" strokeWidth="1.2" />
        </Svg>
      );
    case "ghost":
      return (
        <Svg size={22}>
          <path d="M8 21V6l4-3 4 3v15Z" strokeDasharray="2.5 2.5" />
        </Svg>
      );
  }
}
