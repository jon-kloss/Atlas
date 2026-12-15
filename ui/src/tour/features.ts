// The seam between the tour and the features it hands the user to
// (decision 0039: "a stop can hand the user to a feature once that feature
// exists"). A hand-off whose feature is not in this build is not shown.
//
// Blast radius is the Tools panel's tool (#449). Waiting: the search box
// (story 05), reading order (SDD 11.3), the timeline and learning mode
// (later milestones). Turn each on here when its feature lands. Pure.

import type { Handoff } from "../api/bindings.ts";

export const TOUR_FEATURES: Record<Handoff["feature"], boolean> = {
  map: true,
  code: true,
  readingOrder: false,
  blastRadius: true,
  search: false,
  timeline: false,
  learningMode: false,
};
