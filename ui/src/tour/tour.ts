// The "Show me around" tour (#367; SDD 11.2; decision 0040) as plain data
// and functions: where the tour stands, what each stop lights and where the
// camera goes, and what is recorded. Pure, so Node's test runner loads it.
//
// The stops come from Rust (`getBriefing().tour`), computed with no model.
// A stop lights its nodes with the highlight set (#348) and frames its
// camera nodes; the city stop frames everything.

import type { FirstOpen, Handoff, NavTarget, NodeRef, TourStop, ZoomLevel } from "../api/bindings.ts";
import { TOUR_FEATURES } from "./features.ts";

/** Off: no tour. Running: a stop is shown. Paused: the user is exploring and can return. */
export type TourStatus = "off" | "running" | "paused";

export interface TourState {
  status: TourStatus;
  /** The stop shown, or the one to return to (0-based). */
  stop: number;
}

export const TOUR_OFF: TourState = { status: "off", stop: 0 };

/** What the user can do. */
export type TourAction =
  | { kind: "start" }
  | { kind: "next" }
  | { kind: "back" }
  | { kind: "explore" }
  | { kind: "return" }
  | { kind: "close" }
  | { kind: "pause" };

const clamp = (stop: number, stops: number) => Math.max(0, Math.min(stop, Math.max(0, stops - 1)));

/**
 * The tour after `action`, with `stops` stops. Next on the last stop ends
 * the tour; Back on the first does nothing.
 */
export function step(state: TourState, action: TourAction, stops: number): TourState {
  if (stops <= 0) return TOUR_OFF;
  switch (action.kind) {
    case "start":
      return { status: "running", stop: 0 };
    case "next":
      if (state.status !== "running") return state;
      return state.stop + 1 >= stops ? { status: "off", stop: 0 } : { status: "running", stop: state.stop + 1 };
    case "back":
      if (state.status !== "running") return state;
      return { status: "running", stop: clamp(state.stop - 1, stops) };
    case "explore":
    case "pause":
      return state.status === "running" ? { status: "paused", stop: state.stop } : state;
    case "return":
      return state.status === "paused" ? { status: "running", stop: clamp(state.stop, stops) } : state;
    case "close":
      return TOUR_OFF;
  }
}

/** True when `action` from `state` finishes the tour (Next on the last stop). */
export function finishes(state: TourState, action: TourAction, stops: number): boolean {
  return action.kind === "next" && state.status === "running" && state.stop + 1 >= stops;
}

/**
 * What is recorded in the repository's first-open file after `action`:
 * started or left part-way is `paused` at its stop (the briefing offers to
 * return), the last Next is `done`, Close before the end is `paused`, and
 * Skip (closing before starting) is `skipped`.
 */
export function recordAfter(seen: FirstOpen, before: TourState, action: TourAction, stops: number): FirstOpen {
  const after = step(before, action, stops);
  if (finishes(before, action, stops)) return { ...seen, tour: "done", stop: 0 };
  if (action.kind === "close" && before.status === "off") return { ...seen, tour: "skipped", stop: 0 };
  if (after.status === "off") return { ...seen, tour: seen.tour === "done" ? "done" : "paused", stop: before.stop };
  return { ...seen, tour: seen.tour === "done" ? "done" : "paused", stop: after.stop };
}

/** The level the camera arrives at for a place: a file at Files, never at its floors (the first-view rule). */
export function arrivalLevel(node: NodeRef): ZoomLevel | null {
  return node.kind === "file" || node.kind === "symbol" ? "files" : null;
}

/** Where the camera goes for a stop: everything, or the first camera node. */
export type CameraMove = { kind: "fitAll" } | { kind: "flyTo"; target: NavTarget };

export function cameraFor(stop: TourStop): CameraMove {
  const first = stop.camera[0];
  if (first == null) return { kind: "fitAll" };
  return { kind: "flyTo", target: { node: first.id, level: arrivalLevel(first) } };
}

/**
 * The node ids a stop lights, once each, in order: its files and symbols.
 * The highlight set lights buildings, so a district named at the city stop
 * lights nothing; that stop frames the whole city instead.
 */
export function focusIds(stop: TourStop): string[] {
  return [...new Set(stop.focus.filter((n) => n.kind === "file" || n.kind === "symbol").map((n) => n.id))];
}

/** The hand-offs of a stop whose feature exists in this build (features.ts). */
export function shownHandoffs(stop: TourStop, features: Record<Handoff["feature"], boolean> = TOUR_FEATURES): Handoff[] {
  return stop.handoffs.filter((h) => features[h.feature]);
}

/** The tour offer to show in the briefing, from what the user has seen. */
export type Offer = "start" | "return" | "again";

export function offerFor(seen: FirstOpen | null, state: TourState): Offer | null {
  if (state.status === "running") return null;
  if (state.status === "paused") return "return";
  if (seen == null) return null;
  switch (seen.tour) {
    case "notStarted":
      return "start";
    case "paused":
      return "return";
    case "done":
    case "skipped":
      return "again";
  }
}

/** About how long the tour takes, in whole minutes: half a minute a stop (research 3.4). */
export function minutesFor(stops: number): number {
  return Math.max(1, Math.round(stops / 2));
}
