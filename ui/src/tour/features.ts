// The seam between the tour and the features it hands the user to
// (decision 0039: "a stop can hand the user to a feature once that feature
// exists"). A hand-off whose feature is not in this build is not shown.
//
// Waiting: blast radius (tools panel, #449), the search box (story 05),
// reading order (SDD 11.3), the timeline and learning mode (later
// milestones). Turn each on here when its feature lands. Pure.

import type { Handoff } from "../api/bindings.ts";

export const TOUR_FEATURES: Record<Handoff["feature"], boolean> = {
  map: true,
  code: true,
  readingOrder: false,
  blastRadius: false,
  search: false,
  timeline: false,
  learningMode: false,
};
