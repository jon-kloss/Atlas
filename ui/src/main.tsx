import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { api } from "./api/client";
import { connect } from "./state/store";
import { atlasStore } from "./state/store";
import { applyTheme } from "./theme";
import "./styles.css";

// Before the first render: the store reads the shell's configuration at
// once and starts its subscription (#124). Not awaited: the page renders
// while the snapshot is on its way.
void connect(api);

applyTheme(atlasStore.getState().local.shell.theme);

const root = document.getElementById("root");
if (!root) {
  throw new Error("missing #root element");
}
createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
