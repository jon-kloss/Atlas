// The rail's tools (#135, SDD 17.1). Only tools that exist are listed:
// Lenses, and Tools (#449: blast radius, later path, cycles and unused;
// QUESTIONS 50); Flows, Failure, History, Tours and Agents arrive with their
// own stories. Each item is a toggle button (icon plus label) that opens
// its panel beside the rail.

import { toggleTool, type ToolId } from "../../state/store";
import { useOpenTool } from "../../state/selectors";
import { LensesIcon, ToolsIcon } from "../../icons";
import { ToolsPanel } from "../../tools/ToolsPanel";
import * as text from "../../strings";
import { LensesPanel } from "./LensesPanel";
import type { ReactNode } from "react";

interface Tool {
  id: ToolId;
  label: string;
  icon: ReactNode;
  panel: () => ReactNode;
}

export const TOOLS: Tool[] = [
  { id: "lenses", label: text.rail.lenses, icon: <LensesIcon />, panel: () => <LensesPanel /> },
  { id: "tools", label: text.tools.rail, icon: <ToolsIcon />, panel: () => <ToolsPanel /> },
];

/** The rail's buttons. */
export function RailButtons() {
  const open = useOpenTool();
  return (
    <>
      {TOOLS.map((tool) => (
        <button
          key={tool.id}
          type="button"
          className="rail-tool"
          data-tool={tool.id}
          aria-expanded={open === tool.id}
          aria-controls={open === tool.id ? `tool-panel-${tool.id}` : undefined}
          onClick={() => toggleTool(tool.id)}
        >
          <span className="rail-tool-icon">{tool.icon}</span>
          <span className="rail-tool-label">{tool.label}</span>
        </button>
      ))}
    </>
  );
}

/** The open tool's panel, or null. */
export function OpenToolPanel(): ReactNode {
  const open = useOpenTool();
  const tool = TOOLS.find((t) => t.id === open);
  return tool ? tool.panel() : null;
}
