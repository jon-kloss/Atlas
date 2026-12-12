// The key rule at the input surface: keys go to the map from the surface and
// the body, never from inside a panel (#127). Real forwarding needs the
// shell; here the transport is a recorder.
import { expect, test, vi } from "vitest";
import { keyGoesToMap } from "../input/keyRule";

function targets() {
  const surface = document.createElement("div");
  surface.className = "input-surface";
  surface.tabIndex = -1;
  const panel = document.createElement("section");
  panel.setAttribute("data-panel", "");
  const button = document.createElement("button");
  panel.append(button);
  document.body.append(surface, panel);
  const where = { surface, body: document.body, others: [document.documentElement, document] };
  return { surface, panel, button, where };
}

test("a key from a button in a panel is not forwarded; from the surface or the body it is", () => {
  const { surface, button, panel, where } = targets();
  const seen: Array<boolean> = [];
  window.addEventListener("keydown", (e) => seen.push(keyGoesToMap(e.target, where)), {
    once: false,
  });
  button.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  surface.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
  document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
  panel.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
  expect(seen).toEqual([false, true, true, false]);
  vi.restoreAllMocks();
});
