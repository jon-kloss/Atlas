import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { api } from "./api/client";
import { watchMotion } from "./motion";
import { SHELL_EVENT } from "./shell";
import { atlasStore, connect } from "./state/store";
import { applyTheme } from "./theme";
import "./styles.css";

// Before the first render: the store reads the shell's configuration at
// once and starts its subscription (#124). Not awaited: the page renders
// while the snapshot is on its way.
void connect(api);

const { region, theme, selfTest } = atlasStore.getState().local.shell;
// On fallback the shell hides the test page and creates a docked top bar.
// Only start the overlay reporter if the shell actually adopts that page.
function startMotion() {
  const stop = watchMotion(api);
  import.meta.hot?.dispose(stop);
}
if (selfTest) window.addEventListener(SHELL_EVENT, startMotion, { once: true });
else if (region === "full" || region === "top") startMotion();
applyTheme(theme);

const root = document.getElementById("root");
if (!root) {
  throw new Error("missing #root element");
}
createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
