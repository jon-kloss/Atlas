// The open files as tabs (#143, SDD 13.1). Names are repository text, shown
// as text; the full path is the title. Roving focus with the arrow keys. A
// tab with unsaved edits shows a dot, named "unsaved" for screen readers
// (#144).

import { useRef, type KeyboardEvent } from "react";
import { codeStrings as t } from "../strings.ts";
import type { OpenTab } from "./tabs.ts";

interface Props {
  tabs: readonly OpenTab[];
  active: string | null;
  onSelect: (node: string) => void;
  onClose: (node: string) => void;
}

export function TabStrip({ tabs, active, onSelect, onClose }: Props) {
  const refs = useRef(new Map<string, HTMLButtonElement>());
  const key = (e: KeyboardEvent<HTMLDivElement>) => {
    const i = tabs.findIndex((x) => x.node === active);
    let next = i;
    if (e.key === "ArrowRight") next = (i + 1) % tabs.length;
    else if (e.key === "ArrowLeft") next = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = tabs.length - 1;
    else return;
    e.preventDefault();
    onSelect(tabs[next].node);
    refs.current.get(tabs[next].node)?.focus();
  };
  return (
    <div className="code-tabs" role="group" aria-label={t.openFilesLabel} onKeyDown={key}>
      {tabs.map((tab) => (
        <div key={tab.node} className="code-tab" data-active={tab.node === active ? "true" : undefined}>
          <button
            ref={(el) => {
              if (el) refs.current.set(tab.node, el);
              else refs.current.delete(tab.node);
            }}
            type="button"
            aria-current={tab.node === active ? "true" : undefined}
            tabIndex={tab.node === active ? 0 : -1}
            title={tab.path ?? tab.name}
            className="code-tab-name"
            onClick={() => onSelect(tab.node)}
          >
            {tab.name}
            {tab.dirty && (
              <span className="code-tab-dot" role="img" aria-label={t.unsaved} data-testid="unsaved-dot">
                ●
              </span>
            )}
          </button>
          <button
            type="button"
            className="code-tab-close"
            aria-label={t.closeTab(tab.name)}
            tabIndex={-1}
            onClick={() => onClose(tab.node)}
          >
            <span aria-hidden="true">×</span>
          </button>
        </div>
      ))}
    </div>
  );
}
