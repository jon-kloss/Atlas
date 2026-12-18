// The web layer of the M0 shell. What it shows depends on what the native
// shell says (src/shell.ts):
// - self-test: one opaque patch on a transparent page (#13);
// - overlay: the window layout's regions over the native map (SDD 17.1,
//   #127), above a full-window input surface that forwards input to the map
//   (#12); the M0 sample panels instead when the shell asks for them;
// - docked: this webview is one opaque region around the map: the top bar,
//   the rail column or the inspector column (#128, SDD 17.1 and 18.8).
// The docked and benchmark surfaces use the native map. The desktop
// overlay can also draw interactive Three.js blocks from indexed files.

import { lazy, Suspense, useEffect, useLayoutEffect, useState } from "react";
import { useRepo } from "./state/selectors";
import { blocks } from "./strings/blocks";
import { closeTool, setSearchOpen } from "./state/store";
import { ApiProbe } from "./ApiProbe";
import { CodeGuard } from "./code/CodeGuard";
import { InputSurface } from "./input/InputSurface";
import { IntroHost } from "./intro/IntroHost";
import { OpenInEditorKey } from "./editor/OpenInEditorKey";
import { Docked } from "./regions/docked/Docked";
import { Layout } from "./regions/Layout";
import { SamplePanels } from "./regions/SamplePanels";
import { type ShellConfig, inShell, rootClasses } from "./shell";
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

const Workspace = lazy(() => import("./workspace/Workspace"));

function RepositorySurface() {
  const repo = useRepo();
  const [showBlocks, setBlocks] = useState(() => inShell() || new URLSearchParams(location.search).has("blocks"));
  function switchView(next: boolean) {
    closeTool();
    setSearchOpen(false);
    setBlocks(next);
  }
  if (repo && showBlocks) {
    return (
      <Suspense fallback={<div role="status">{blocks.opening}</div>}>
        <Workspace key={repo.rootLabel} repo={repo} native={() => switchView(false)} />
      </Suspense>
    );
  }
  return (
    <>
      <Layout />
      {repo && (inShell() || new URLSearchParams(location.search).has("blocks")) && (
        <button className="show-blocks" data-panel onClick={() => switchView(true)}>
          {blocks.blockMap}
        </button>
      )}
    </>
  );
}

export function App() {
  const config = useShellConfig();
  if (config.selfTest) {
    return <div className="selftest-patch" aria-hidden="true" />;
  }
  if (config.layout === "docked") {
    // One of the three webviews around the map (#128).
    return <Docked config={config} />;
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
      <RepositorySurface />
      {/* Mounted beside the regions, so a collapsed inspector still answers (#144). */}
      <CodeGuard />
      {/* One introduction at a time, the first time a feature is reached (#368). */}
      <IntroHost />
      {/* A plain browser with ?mock=...: show that the mock backend answers. */}
      {!inShell() &&
        new URLSearchParams(window.location.search).has("mock") &&
        !new URLSearchParams(window.location.search).has("blocks") && <ApiProbe />}
    </>
  );
}
