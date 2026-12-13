// The web layer of the M0 shell. What it shows depends on what the native
// shell says (src/shell.ts):
// - self-test: one opaque patch on a transparent page (#13);
// - overlay: the window layout's regions over the native map (SDD 17.1,
//   #127), above a full-window input surface that forwards input to the map
//   (#12); the M0 sample panels instead when the shell asks for them;
// - docked: this webview is one opaque region beside the map, the tool rail
//   or the inspector (#13, SDD 17.1 and 18.8).
// The map itself is never drawn here.

import { useEffect, useLayoutEffect, useState } from "react";
import { ApiProbe } from "./ApiProbe";
import { CodeGuard } from "./code/CodeGuard";
import { InputSurface } from "./input/InputSurface";
import { Inspector as InspectorContent } from "./inspector/Inspector";
import { OpenInEditorKey } from "./editor/OpenInEditorKey";
import { HoverLine } from "./regions/HoverCard";
import { Layout } from "./regions/Layout";
import { Minimap } from "./regions/minimap/Minimap";
import { SamplePanels } from "./regions/SamplePanels";
import { type ShellConfig, inShell, reasonText, rootClasses } from "./shell";
import { useActiveTheme, useShellConfig as useStoredShellConfig } from "./state/selectors";
import { applyTheme } from "./theme";

// The shell's configuration lives in the store's `local` part (#124);
// `connect` keeps it current.
function useShellConfig(): ShellConfig {
  const config = useStoredShellConfig();
  // The theme: the shell's start-up choice, then every `themeChanged`.
  const theme = useActiveTheme();
  useLayoutEffect(() => applyTheme(theme), [theme]);
  // The page background lives on <html> and <body>, outside React's root.
  useEffect(() => {
    document.documentElement.className = rootClasses(config).join(" ");
  }, [config]);
  return config;
}

const TOOLS = ["Lenses", "Flows", "Failure", "History", "Tours", "Agents"];

function Rail() {
  return (
    <nav className="rail" aria-label="Tool rail">
      {TOOLS.map((tool) => (
        <span key={tool} className="rail-item">
          <span className="rail-icon" aria-hidden="true">
            {tool[0]}
          </span>
          {tool}
        </span>
      ))}
    </nav>
  );
}

function Inspector({ config }: { config: ShellConfig }) {
  const [noticeOpen, setNoticeOpen] = useState(true);
  return (
    <aside className="inspector" aria-label="Inspector">
      <OpenInEditorKey />
      {/* What is under the pointer over the map (#131); #128 moves it to
          the docked top bar. */}
      <HoverLine />
      {config.notice && noticeOpen && (
        <div className="notice" role="status">
          <strong>Transparent layer not available.</strong>
          <p>
            Atlas is using the docked layout: the map has its own area and the panels sit
            beside it.
          </p>
          <p className="quiet">{reasonText(config)}</p>
          <button type="button" onClick={() => setNoticeOpen(false)}>
            Dismiss
          </button>
        </div>
      )}
      <InspectorContent />
      <p className="quiet">Layout reason: {reasonText(config)}</p>
      {/* Bottom of the right column (#134). */}
      <div className="inspector-minimap">
        <Minimap />
      </div>
    </aside>
  );
}

export function App() {
  const config = useShellConfig();
  if (config.selfTest) {
    return <div className="selftest-patch" aria-hidden="true" />;
  }
  if (config.layout === "docked") {
    // The code panel's events and prompts live with the inspector (#144).
    return config.region === "rail" ? (
      <Rail />
    ) : (
      <>
        <Inspector config={config} />
        <CodeGuard />
      </>
    );
  }
  // `--overlay-check` and `--bench shell-frame` measure the M0 page: the
  // two sample panels over the input surface, nothing else (#127).
  if (config.samplePanels) {
    return (
      <main className="overlay">
        <InputSurface />
        <SamplePanels />
      </main>
    );
  }
  return (
    <>
      <OpenInEditorKey />
      <Layout />
      {/* Mounted beside the regions, so a collapsed inspector still answers (#144). */}
      <CodeGuard />
      {/* A plain browser with ?mock=...: show that the mock backend answers. */}
      {!inShell() && new URLSearchParams(window.location.search).has("mock") && <ApiProbe />}
    </>
  );
}
