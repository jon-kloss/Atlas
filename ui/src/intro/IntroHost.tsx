// The shared mechanism for feature introductions (#368; decisions 0039,
// 0040; SDD 17.6): one card, bottom centre, naming a feature the first time
// the user reaches it. Mounted once per webview; the registry says what to
// watch (registry.ts), the rules are in core.ts.
//
// - Nothing shows before the user has pressed a key or a pointer button.
// - One card at a time; it takes no focus (the user is mid-action) and is
//   announced politely. Escape closes it, as do "Got it" and "Skip all tips".
// - Shown once: recorded when it appears.
// - No motion, except a short fade when the system allows motion.

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useStore } from "zustand";
import { atlasStore } from "../state/store.ts";
import { useRepo } from "../state/selectors.ts";
import { EMPTY_SNAPSHOT } from "../state/reduce.ts";
import { introStrings as t } from "../strings/intro.ts";
import { appeared, arrivals, stated, touched } from "./detect.ts";
import { introStore as defaultStore } from "./default.ts";
import { INTROS } from "./registry.ts";
import type { IntroStore } from "./store.ts";
import type { StoreApi } from "zustand";
import "./intro.css";

/** The room the card may use: between the corner panels and the inspector. */
function useRoom(active: boolean): { left: number; right: number } {
  const [room, setRoom] = useState({ left: 0, right: 0 });
  useLayoutEffect(() => {
    if (!active) return;
    const measure = () => {
      const corner = document.querySelector(".region-corner")?.getBoundingClientRect();
      const inspector = document.querySelector(".region-inspector")?.getBoundingClientRect();
      const left = corner ? Math.round(corner.right) : 0;
      const right = inspector && inspector.width > 0 ? Math.max(0, Math.round(window.innerWidth - inspector.left)) : 0;
      setRoom((r) => (r.left === left && r.right === right ? r : { left, right }));
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [active]);
  return room;
}

export function IntroHost({ store = defaultStore }: { store?: StoreApi<IntroStore> }) {
  const hasRepo = useRepo() != null;
  const showing = useStore(store, (s) => s.showing);
  const def = INTROS.find((d) => d.id === showing) ?? null;
  const hasRepoRef = useRef(hasRepo);
  hasRepoRef.current = hasRepo;

  useEffect(() => {
    store.getState().load();
    const seen = () => store.getState().seen;
    const reach = (id: string | null) => {
      if (id != null && hasRepoRef.current) store.getState().reach(id);
    };
    const arm = () => store.getState().arm();
    // What was true at the last look: only what turns true after the user
    // has acted is an arrival.
    let before: ReadonlySet<string> = new Set();
    const scan = () => {
      const now = [...stated(INTROS, atlasStore.getState().mirror ?? EMPTY_SNAPSHOT, seen()), ...appeared(INTROS, document, seen())];
      const arrived = store.getState().armed ? arrivals(INTROS, before, now) : null;
      before = new Set(now);
      reach(arrived);
    };
    const onPress = (e: Event) => {
      arm();
      reach(touched(INTROS, e.target instanceof Element ? e.target : null, seen()));
    };
    const onFocus = (e: Event) => {
      if (!store.getState().armed) return;
      reach(touched(INTROS, e.target instanceof Element ? e.target : null, seen()));
    };
    // In the capture phase: while a card is up, the first Escape closes it
    // and goes no further (not to a search box or panel that would close too).
    const onKey = (e: KeyboardEvent) => {
      arm();
      if (e.key === "Escape" && store.getState().showing != null) {
        e.preventDefault();
        e.stopPropagation();
        store.getState().dismiss();
      }
    };
    document.addEventListener("pointerdown", onPress, true);
    document.addEventListener("change", onFocus, true);
    document.addEventListener("focusin", onFocus, true);
    document.addEventListener("keydown", onKey, true);
    // Elements that show up, and state that reaches a value, after the user has acted.
    let frame = 0;
    const later = () => {
      if (frame !== 0) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        scan();
      });
    };
    const watch = new MutationObserver(later);
    watch.observe(document.body, { childList: true, subtree: true });
    const unsubscribe = atlasStore.subscribe(later);
    later();
    return () => {
      document.removeEventListener("pointerdown", onPress, true);
      document.removeEventListener("change", onFocus, true);
      document.removeEventListener("focusin", onFocus, true);
      document.removeEventListener("keydown", onKey, true);
      watch.disconnect();
      unsubscribe();
      if (frame !== 0) cancelAnimationFrame(frame);
    };
  }, [store]);

  const room = useRoom(def != null);
  return (
    <>
      {/* Persistent, so a screen reader announces the text when it changes. */}
      <div className="intro-sr" role="status" aria-live="polite">
        {def ? `${def.title}. ${def.lines.join(" ")}` : ""}
      </div>
      {def && (
        <div className="intro-wrap" style={{ left: room.left, right: room.right }}>
          <section className="intro-card" data-panel data-testid="intro-card" data-intro={def.id} aria-label={t.region}>
            <h3 className="intro-title">{def.title}</h3>
            {def.lines.map((line, i) => (
              <p key={i} className={`intro-line${i > 0 ? " quiet" : ""}`}>
                {line}
              </p>
            ))}
            <div className="intro-buttons">
              <button type="button" className="intro-ok" onClick={() => store.getState().dismiss()}>
                {t.gotIt}
              </button>
              <button type="button" className="link-button" onClick={() => store.getState().skipAll()}>
                {t.skipAll}
              </button>
              <span className="quiet intro-hint">{t.escapeHint}</span>
            </div>
          </section>
        </div>
      )}
    </>
  );
}
