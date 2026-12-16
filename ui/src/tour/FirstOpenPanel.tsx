// First open (#367; SDD 11.1, 11.2; decisions 0039 and 0040): the briefing
// with the tour offer, the first-view rule, and the "Show me around" tour.
// Shown in the inspector with nothing selected, above the repository's
// Shape.
//
// - The first view (firstView.ts) is the app's default view; it is
//   recorded per repository (in its cache folder) and never forced.
// - The briefing shows three lines and folds the rest. "Show me around"
//   and Skip sit under the short form until the tour was taken or skipped;
//   afterwards a quiet "Show me around again" stays (help fades once used).
// - A stop lights its nodes with the highlight set (#348) and moves the
//   camera; "Explore from here" pauses, and selecting something does too;
//   the briefing then offers to return to the same stop. Close, Skip and
//   Finish clear what the tour lit.

import { startToolsWith } from "../tools/startWith";
import { useEffect, useRef } from "react";
import { useStore } from "zustand";
import { ApiFailure, api, type FirstOpen, type Handoff, type NodeRef, type TourStop } from "../api/client.ts";
import { useIndex, useLinks, useRepo } from "../state/selectors.ts";
import { litWriter } from "../state/litSet.ts";
import { atlasStore, setSearchOpen } from "../state/store.ts";
import { firstOpenStrings as t } from "../strings.ts";
import { BriefingView } from "./Briefing.tsx";
import { tourStore } from "./store.ts";
import { TourCard } from "./TourCard.tsx";
import { TOUR_OFF, arrivalLevel, cameraFor, focusIds, minutesFor, offerFor, recordAfter, step, type TourAction } from "./tour.ts";
import "./tour.css";

const warn = (what: string) => (e: unknown) => {
  console.error(`atlas: ${what}`, e);
};

/** Flies to a place a row or hand-off names; a file arrives at Files, never at its floors. */
function fly(p: NodeRef) {
  api.flyTo({ node: p.id, level: arrivalLevel(p) }).catch(warn("could not fly there"));
}

/** The tour's writer: it releases only a set it still owns (#518). */
const lit = litWriter();

function clearTourLight() {
  lit.release();
}

/** Lights a stop's nodes and moves the camera to it. */
function showStop(stop: TourStop) {
  const ids = focusIds(stop);
  if (ids.length > 0) {
    lit.light(t.litLabel(t.stop[stop.kind]), ids).catch(warn("could not light the tour stop"));
  }
  else clearTourLight();
  const move = cameraFor(stop);
  (move.kind === "fitAll" ? api.fitAll() : api.flyTo(move.target)).catch(warn("could not move to the tour stop"));
}

function record(seen: FirstOpen) {
  tourStore.setState({ seen });
  api.setFirstOpen(seen).catch(warn("could not record the tour"));
}

/** Applies a tour action: state, the record, the lit set and the camera. */
function act(action: TourAction) {
  const stops = tourStore.getState().briefing?.tour ?? [];
  const before = tourStore.getState().tour;
  const after = step(before, action, stops.length);
  const s = tourStore.getState().seen;
  if (s != null) record(recordAfter(s, before, action, stops.length));
  // The card or the offer that was used goes away: its replacement takes the focus.
  tourStore.setState({ tour: after, wantFocus: after.status !== "running" ? "offer" : null });
  if (after.status === "running" && (before.status !== "running" || before.stop !== after.stop)) {
    showStop(stops[after.stop]);
  } else if (after.status === "off" && before.status !== "off") {
    clearTourLight();
  }
}

/** Resumes a paused tour at its stop, from wherever the selection is (#578). */
export function returnToTour() {
  if (tourStore.getState().tour.status !== "paused") return;
  // The briefing and its card live in the inspector with nothing selected:
  // clear the selection first, then show the stop.
  const cleared = atlasStore.getState().mirror?.selection != null ? api.clearSelection() : Promise.resolve();
  cleared.catch(warn("could not clear the selection")).finally(() => act({ kind: "return" }));
}

function handoff(h: Handoff) {
  switch (h.feature) {
    case "map":
      // The briefing's offer to return takes the focus, as after Close (#609).
      act({ kind: "close" });
      api.fitAll().catch(warn("could not show the map"));
      return;
    case "code":
      act({ kind: "explore" });
      tourStore.setState({ wantFocus: "bar" });
      api.select(h.node.id).catch((e: unknown) => {
        tourStore.setState({ wantFocus: null });
        warn("could not show the file")(e);
      });
      return;
    case "blastRadius":
      // The Tools panel's Blast radius answers about the selection
      // (#449): select the file, then open the panel (open, never toggle).
      act({ kind: "explore" });
      tourStore.setState({ wantFocus: "bar" });
      api.select(h.node.id).catch((e: unknown) => {
        tourStore.setState({ wantFocus: null });
        warn("could not select the file")(e);
      });
      startToolsWith("blast");
      atlasStore.setState((s) => ({ local: { ...s.local, openTool: "tools" } }));
      return;
    case "search":
      // The search box (#466) opens in place, in either layout. It has
      // no way yet to be handed a query, so a stop's suggested query is
      // not filled in.
      // The offer to return waits for the box to close, then takes the
      // focus if nothing else has it (#609).
      act({ kind: "explore" });
      setSearchOpen(true);
      return;
    default:
      // Not in this build (features.ts hides it).
      return;
  }
}

/**
 * Takes the focus once when `wantFocus` was asked: the first button inside.
 * Only from the page body, and not while the search box is open: focus that
 * went somewhere on purpose stays there (#609).
 */
function useTakeFocus(who: "offer" | "bar") {
  const ref = useRef<HTMLDivElement>(null);
  const want = useStore(tourStore, (s) => s.wantFocus === who);
  const searchOpen = useStore(atlasStore, (s) => s.local.searchOpen);
  useEffect(() => {
    if (!want || searchOpen) return;
    const now = document.activeElement;
    // The map's own surface counts as nowhere: the search box leaves the focus there (#492).
    if (now != null && now !== document.body && !now.classList.contains("input-surface")) {
      // The focus went somewhere on purpose: the request is dropped, never left pending.
      tourStore.setState({ wantFocus: null });
      return;
    }
    const el = ref.current?.querySelector<HTMLElement>("button");
    if (el == null) return;
    tourStore.setState({ wantFocus: null });
    el.focus();
  });
  return ref;
}

/** The bar shown over a selection while the tour is paused: the way back (#578). */
export function TourReturnBar() {
  const { tour, briefing } = useStore(tourStore);
  const ref = useTakeFocus("bar");
  const stops = briefing?.tour.length ?? 0;
  if (tour.status !== "paused" || stops === 0) return null;
  return (
    <div className="tour-offer tour-return-bar" data-testid="tour-return" ref={ref}>
      <button type="button" className="tour-start" onClick={returnToTour}>
        {t.returnTo(Math.min(tour.stop, stops - 1) + 1, stops)}
      </button>
    </div>
  );
}

/** First-open panels mounted now (one per webview in practice). */
let panels = 0;

export function FirstOpenPanel() {
  const index = useIndex();
  const repo = useRepo();
  const links = useLinks();
  const ready = index.phase === "ready" || index.phase === "updating";
  // The repository by its folder, not its name: two folders may share a name.
  const name = repo?.rootLabel ?? null;
  const { tour, seen, repo: tourRepo, briefing } = useStore(tourStore);
  const slot = useTakeFocus("offer");

  // A new repository starts with no tour and reads what was seen of it.
  useEffect(() => {
    if (!ready || name == null) return;
    let live = true;
    if (tourStore.getState().repo !== name) tourStore.setState({ tour: TOUR_OFF, seen: null, briefing: null, repo: name });
    api
      .getFirstOpen()
      .then((s) => {
        if (!live) return;
        if (!s.firstViewDone) {
          // The first view is the default view (firstView.ts): recorded, never forced.
          s = { ...s, firstViewDone: true };
          api.setFirstOpen(s).catch(warn("could not record the first view"));
        }
        if (live && tourStore.getState().repo === name && tourStore.getState().seen == null) tourStore.setState({ seen: s });
      })
      .catch(warn("could not read the first open"));
    return () => {
      live = false;
    };
  }, [ready, name]);

  // The briefing, once per repository after Ready, and again when the
  // connections change (found after the city is shown, or after a save that
  // changed them). Not on every save: each read loads the index. A failed
  // refresh keeps the last briefing.
  useEffect(() => {
    if (!ready || name == null) return;
    let live = true;
    api
      .getBriefing()
      .then((data) => {
        if (!live || tourStore.getState().repo !== name) return;
        const { tour: now } = tourStore.getState();
        // A running tour follows the new stops: clamped, and shown again.
        if (now.status !== "off" && data.tour.length === 0) {
          tourStore.setState({ briefing: data, tour: TOUR_OFF });
          clearTourLight();
          return;
        }
        // The stop list can change (connections found later add stops): the
        // tour stays on the same kind of stop when it is still there (#609).
        // The stop recorded for "return to the tour" follows it the same way.
        const old = tourStore.getState().briefing?.tour ?? [];
        const follow = (at: number) => {
          const kind = old[at]?.kind;
          const same = kind == null ? -1 : data.tour.findIndex((s) => s.kind === kind);
          return same >= 0 ? same : Math.min(at, Math.max(0, data.tour.length - 1));
        };
        const clamped = { ...now, stop: follow(now.stop) };
        const seen = tourStore.getState().seen;
        if (seen != null && seen.tour === "paused" && old.length > 0 && follow(seen.stop) !== seen.stop) record({ ...seen, stop: follow(seen.stop) });
        tourStore.setState({ briefing: data, tour: clamped });
        if (clamped.status === "running") showStop(data.tour[clamped.stop]);
      })
      .catch((e: unknown) => {
        // `notFound`: no briefing for this index (yet).
        if (!(e instanceof ApiFailure && e.error.code === "notFound")) warn("could not load the briefing")(e);
      });
    return () => {
      live = false;
    };
  }, [ready, name, links.generation]);

  // Leaving the panel (a selection replaces it) pauses a running tour. Only
  // once no panel is mounted after the commit: React's development mode runs
  // an effect's cleanup and the effect again on mount, and that must not
  // pause the tour a Return just resumed (#609).
  useEffect(() => {
    panels += 1;
    return () => {
      panels -= 1;
      queueMicrotask(() => {
        if (panels > 0) return;
        const s = tourStore.getState();
        if (s.tour.status === "running") tourStore.setState({ tour: step(s.tour, { kind: "pause" }, 1) });
      });
    };
  }, []);

  if (!ready || briefing == null || tourRepo !== name) return null;
  const b = briefing;
  const stops = briefing.tour;
  if (tour.status === "running" && stops[tour.stop] != null) {
    return (
      <TourCard
        stop={stops[tour.stop]}
        index={tour.stop}
        stops={stops.length}
        onBack={() => act({ kind: "back" })}
        onNext={() => act({ kind: "next" })}
        onExplore={() => act({ kind: "explore" })}
        onClose={() => act({ kind: "close" })}
        onHandoff={handoff}
      />
    );
  }
  const offer = stops.length > 0 ? offerFor(seen, tour) : null;
  const resumeAt = tour.status === "paused" ? tour.stop : (seen?.stop ?? 0);
  return (
    <BriefingView briefing={b} onFly={fly} linksPending={links.phase === "resolving"}>
      <div className="tour-slot" ref={slot}>
      {offer === "start" && (
        <div className="tour-offer" data-testid="tour-offer">
          <button type="button" className="tour-start" onClick={() => act({ kind: "start" })}>
            {t.start(stops.length, minutesFor(stops.length))}
          </button>
          <button type="button" className="link-button" onClick={() => act({ kind: "close" })}>
            {t.skip}
          </button>
        </div>
      )}
      {offer === "return" && (
        <div className="tour-offer" data-testid="tour-offer">
          <button
            type="button"
            className="tour-start"
            onClick={() => {
              if (tour.status !== "paused") tourStore.setState({ tour: { status: "paused", stop: Math.min(resumeAt, stops.length - 1) } });
              act({ kind: "return" });
            }}
          >
            {t.returnTo(Math.min(resumeAt, stops.length - 1) + 1, stops.length)}
          </button>
          <button
            type="button"
            className="link-button"
            onClick={() => {
              tourStore.setState({ tour: { status: "off", stop: 0 }, wantFocus: "offer" });
              clearTourLight();
              if (seen != null) record({ ...seen, tour: "skipped", stop: 0 });
            }}
          >
            {t.skip}
          </button>
        </div>
      )}
      {offer === "again" && (
        <div className="tour-offer" data-testid="tour-offer">
          <button type="button" className="link-button" onClick={() => act({ kind: "start" })}>
            {t.again}
          </button>
        </div>
      )}
      </div>
    </BriefingView>
  );
}
