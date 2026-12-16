// The Tools panel (#449): one rail entry for the tools built on connections
// (SDD 6.5; QUESTIONS 50 default). Blast radius is the first; path between,
// cycles and unused join the picker with their own stories.

import { useState } from "react";
import * as text from "../strings";
import { toolsStartStrings } from "../strings/wording.ts";
import { BlastRadius } from "./BlastRadius";
import { CyclesTool } from "./CyclesTool";
import { PathBetween } from "./PathBetween";
import { UnusedTool } from "./UnusedTool";
import { cyclesTool, unusedTool } from "../strings/cycles";
import { pathTool } from "../strings/path";
import { takeStartTool } from "./startWith";
import "./tools.css";

type ToolKind = "blast" | "path" | "cycles" | "unused";

const KINDS: { id: ToolKind; label: string }[] = [
  { id: "blast", label: text.tools.blast },
  { id: "path", label: pathTool.title },
  { id: "cycles", label: cyclesTool.name },
  { id: "unused", label: unusedTool.name },
];

export function ToolsPanel() {
  // No tool is picked when the panel opens: a tool runs when the user picks it (#542).
  const [tool, setTool] = useState<ToolKind | null>(() => takeStartTool());
  return (
    <div className="tool-panel-body" id="tool-panel-tools">
      <h2 className="tool-panel-title">{text.tools.panel}</h2>
      <p className="quiet">{text.tools.hint}</p>
      <div role="radiogroup" aria-label={text.tools.pick} className="tool-pick">
        {KINDS.map((k) => (
          <label key={k.id} className={`tool-pick-option${k.id === tool ? " is-active" : ""}`}>
            <input type="radio" name="tool" value={k.id} checked={k.id === tool} onChange={() => setTool(k.id)} />
            <span>{k.label}</span>
          </label>
        ))}
      </div>
      {tool == null && <p className="quiet tool-note" data-testid="tools-choose">{toolsStartStrings.choose}</p>}
      {tool === "blast" && <BlastRadius />}
      {tool === "path" && <PathBetween />}
      {tool === "cycles" && <CyclesTool />}
      {tool === "unused" && <UnusedTool />}
    </div>
  );
}
