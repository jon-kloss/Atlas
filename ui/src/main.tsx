import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { api } from "./api/client";
import { watchMotion } from "./motion";
import { atlasStore, connect } from "./state/store";
import { applyTheme } from "./theme";
import "./styles.css";

// Before the first render: the store reads the shell's configuration at
// once and starts its subscription (#124). Not awaited: the page renders
// while the snapshot is on its way.
void connect(api);

const { region, theme } = atlasStore.getState().local.shell;
// One reporter per window, including the top bar of a docked layout.
if (region === "full" || region === "top") {
  const stop = watchMotion(api);
  if (stop) import.meta.hot?.dispose(stop);
}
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
