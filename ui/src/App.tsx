// The web layer of the M0 shell. What it shows depends on what the native
// shell says (src/shell.ts):
// - self-test: one opaque patch on a transparent page (#13);
// - overlay: two sample panels and a line of text over the native map (#11),
//   above a full-window input surface that forwards input to the map (#12);
// - docked: this webview is one opaque region beside the map, the tool rail
//   or the inspector (#13, SDD 17.1 and 18.8).
// The map itself is never drawn here.

import { useEffect, useState } from "react";
import { ApiProbe } from "./ApiProbe";
import { InputSurface } from "./input/InputSurface";
import {
  type ShellConfig,
  SHELL_EVENT,
  inShell,
  parseShellConfig,
  reasonText,
  rootClasses,
} from "./shell";

declare global {
  interface Window {
    __ATLAS_SHELL__?: unknown;
  }
}

function readConfig(): ShellConfig {
  return parseShellConfig(window.__ATLAS_SHELL__);
}

function useShellConfig(): ShellConfig {
  const [config, setConfig] = useState(readConfig);
  useEffect(() => {
    const update = () => setConfig(readConfig());
    window.addEventListener(SHELL_EVENT, update);
    // The shell may have updated the config before this effect ran.
    update();
    return () => window.removeEventListener(SHELL_EVENT, update);
  }, []);
  // The page background lives on <html> and <body>, outside React's root.
  useEffect(() => {
    document.documentElement.className = rootClasses(config).join(" ");
  }, [config]);
  return config;
}

function Overlay() {
  return (
    <>
      <p className="over-scene">
        Text drawn by the webview directly over the native scene
      </p>

      <section className="panel panel-translucent" aria-label="Translucent panel">
        <h2>Translucent panel</h2>
        <p>Night panel colour #0F172B at 90% opacity.</p>
        <p className="quiet">The moving city should show faintly through this panel.</p>
      </section>

      <section className="panel panel-opaque" aria-label="Opaque panel">
        <h2>Opaque panel</h2>
        <p>Night panel colour #0F172B, fully opaque.</p>
        <p className="quiet">Nothing of the city should show through this panel.</p>
      </section>
    </>
  );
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
      <h2>Inspector</h2>
      <p>Docked layout: this panel is opaque and sits beside the map.</p>
      <p className="quiet">
        Drag, scroll, right-drag and the arrow keys over the map move the camera.
      </p>
      <p className="quiet">Layout reason: {reasonText(config)}</p>
    </aside>
  );
}

export function App() {
  const config = useShellConfig();
  if (config.selfTest) {
    return <div className="selftest-patch" aria-hidden="true" />;
  }
  if (config.layout === "docked") {
    return config.region === "rail" ? <Rail /> : <Inspector config={config} />;
  }
  return (
    <main className="overlay">
      {/* Input outside the panels goes to the map (#12). */}
      <InputSurface />
      <Overlay />
      {/* A plain browser with ?mock=...: show that the mock backend answers. */}
      {!inShell() && new URLSearchParams(window.location.search).has("mock") && <ApiProbe />}
    </main>
  );
}
