import { useLayoutEffect, useRef } from "react";

// This is a non-modal panel. On narrow windows move keyboard focus into
// the overlay and restore it when dismissed. A tab into the covered map
// should reveal the newly focused control, not leave it behind the panel.
export function usePanelFocus(name: string | undefined, close: () => void) {
  const pane = useRef<HTMLElement>(null);
  const previous = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (!name) {
      if (previous.current?.isConnected && document.activeElement === document.body)
        previous.current.focus();
      previous.current = null;
      return;
    }
    const panel = pane.current;
    if (!panel) return;
    const input = panel.querySelector<HTMLInputElement>(".bw-filter");
    const overlay = window.matchMedia("(width < 1200px)");
    function focusPanel() {
      if (!panel || (!overlay.matches && !input) || panel.contains(document.activeElement)) return;
      if (document.activeElement instanceof HTMLElement && document.activeElement !== document.body)
        previous.current = document.activeElement;
      (input ?? panel.querySelector("button"))?.focus();
    }
    focusPanel();
    overlay.addEventListener("change", focusPanel);
    function reveal(event: FocusEvent) {
      if (!overlay.matches || !(event.target instanceof HTMLElement) || !event.target.closest(".bw-map")) return;
      if (!event.target.matches(":focus-visible")) return;
      if (event.target.getBoundingClientRect().left < panel!.getBoundingClientRect().right) close();
    }
    document.addEventListener("focusin", reveal);
    return () => {
      overlay.removeEventListener("change", focusPanel);
      document.removeEventListener("focusin", reveal);
    };
  }, [name]);
  return pane;
}
