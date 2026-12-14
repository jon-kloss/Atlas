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

import { useCallback, useEffect, useState } from "react";
import { useStore } from "zustand";
import { ApiFailure, api, type Briefing, type FirstOpen, type Handoff, type NodeRef, type TourStop } from "../api/client.ts";
import { useChangedFiles, useIndex, useLinks, useRepo } from "../state/selectors.ts";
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

/** Lights a stop's nodes and moves the camera to it. */
function showStop(stop: TourStop) {
  const ids = focusIds(stop);
  const lit = ids.length > 0 ? api.setHighlight(t.litLabel(t.stop[stop.kind]), ids) : api.clearHighlight();
  lit.catch(warn("could not light the tour stop"));
  const move = cameraFor(stop);
  (move.kind === "fitAll" ? api.fitAll() : api.flyTo(move.target)).catch(warn("could not move to the tour stop"));
}

function record(seen: FirstOpen) {
  tourStore.setState({ seen });
  api.setFirstOpen(seen).catch(warn("could not record the tour"));
}

export function FirstOpenPanel() {
  const index = useIndex();
  const repo = useRepo();
  const links = useLinks();
  const changed = useChangedFiles();
  const ready = index.phase === "ready" || index.phase === "updating";
  const name = repo?.name ?? null;
  const { tour, seen, repo: tourRepo } = useStore(tourStore);
  const [briefing, setBriefing] = useState<{ name: string; data: Briefing } | null>(null);

  // A new repository starts with no tour and reads what was seen of it.
  useEffect(() => {
    if (!ready || name == null) return;
    let live = true;
    if (tourStore.getState().repo !== name) tourStore.setState({ tour: TOUR_OFF, seen: null, repo: name });
    api
      .getFirstOpen()
      .then((s) => {
        if (!live) return;
        if (!s.firstViewDone) {
          // The first view is the default view (firstView.ts): recorded, never forced.
          s = { ...s, firstViewDone: true };
          api.setFirstOpen(s).catch(warn("could not record the first view"));
        }
        if (live && tourStore.getState().seen == null) tourStore.setState({ seen: s });
      })
      .catch(warn("could not read the first open"));
    return () => {
      live = false;
    };
  }, [ready, name]);

  // The briefing, once per repository after Ready, and again after a change
  // on disk or when the connections change (found after the city is shown).
  useEffect(() => {
    if (!ready || name == null) {
      setBriefing(null);
      return;
    }
    let live = true;
    api
      .getBriefing()
      .then((data) => {
        if (live) setBriefing({ name, data });
      })
      .catch((e: unknown) => {
        if (live) setBriefing(null);
        // `notFound`: no briefing for this index (yet).
        if (!(e instanceof ApiFailure && e.error.code === "notFound")) warn("could not load the briefing")(e);
      });
    return () => {
      live = false;
    };
  }, [ready, name, changed.generation, links.generation]);

  // Leaving the panel (a selection replaces it) pauses a running tour.
  useEffect(
    () => () => {
      const s = tourStore.getState();
      if (s.tour.status === "running") tourStore.setState({ tour: step(s.tour, { kind: "pause" }, 1) });
    },
    [],
  );

  const stops = briefing?.data.tour ?? [];
  const act = useCallback(
    (action: TourAction) => {
      const before = tourStore.getState().tour;
      const after = step(before, action, stops.length);
      const s = tourStore.getState().seen;
      if (s != null) record(recordAfter(s, before, action, stops.length));
      tourStore.setState({ tour: after });
      if (after.status === "running" && (before.status !== "running" || before.stop !== after.stop)) {
        showStop(stops[after.stop]);
      } else if (after.status === "off" && before.status !== "off") {
        api.clearHighlight().catch(warn("could not clear the tour's light"));
      }
    },
    [stops],
  );

  const handoff = useCallback(
    (h: Handoff) => {
      switch (h.feature) {
        case "map":
          act({ kind: "close" });
          api.fitAll().catch(warn("could not show the map"));
          return;
        case "code":
          act({ kind: "explore" });
          api.select(h.node.id).catch(warn("could not show the file"));
          return;
        default:
          // Not in this build (features.ts hides it).
          return;
      }
    },
    [act],
  );

  if (!ready || briefing == null || briefing.name !== name || tourRepo !== name) return null;
  const b = briefing.data;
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
              tourStore.setState({ tour: { status: "off", stop: 0 } });
              api.clearHighlight().catch(warn("could not clear the tour's light"));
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
    </BriefingView>
  );
}
