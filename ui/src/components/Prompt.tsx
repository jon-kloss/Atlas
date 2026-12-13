// A small modal question (#144): a title, a body and a row of answers. Focus
// moves to the first answer and stays inside the dialog (Tab and Shift+Tab
// wrap); Esc cancels; focus goes back where it was when the dialog closes.
// Drawn on the body above everything, so the map behind takes no input.
// Text is inserted as text (file names are repository text, SDD 20).

import { useEffect, useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import "./prompt.css";

export interface PromptAction {
  label: string;
  onSelect: () => void;
  /** Drawn as the main answer. */
  primary?: boolean;
}

interface Props {
  title: string;
  children?: ReactNode;
  actions: readonly PromptAction[];
  /** Esc, and the answer meaning "do nothing". */
  onCancel: () => void;
}

export function Prompt({ title, children, actions, onCancel }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  useEffect(() => {
    const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    box.current?.querySelector<HTMLButtonElement>("button")?.focus();
    return () => {
      if (before?.isConnected) before.focus();
    };
  }, []);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // Keys typed in the dialog never reach the map or the editor behind it.
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      onCancel();
      return;
    }
    if (e.key !== "Tab") return;
    const buttons = [...(box.current?.querySelectorAll<HTMLButtonElement>("button") ?? [])];
    if (buttons.length === 0) return;
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const next = e.shiftKey ? (at <= 0 ? buttons.length - 1 : at - 1) : at < 0 || at === buttons.length - 1 ? 0 : at + 1;
    e.preventDefault();
    buttons[next].focus();
  };
  // On the body, so it covers the window whatever panel asked.
  return createPortal(
    <div className="prompt-backdrop" data-panel>
      <div
        ref={box}
        className="prompt"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onKeyDown={onKeyDown}
      >
        <h2 id={titleId} className="prompt-title">
          {title}
        </h2>
        {children && <div className="prompt-body">{children}</div>}
        <div className="prompt-actions">
          {actions.map((a) => (
            <button
              key={a.label}
              type="button"
              className={a.primary ? "prompt-button is-primary" : "prompt-button"}
              onClick={a.onSelect}
            >
              {a.label}
            </button>
          ))}
        </div>
      </div>
    </div>,
    document.body,
  );
}
