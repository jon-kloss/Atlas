// The introductions' store for the page: the real commands, and no
// introduction while the first-open tour is open (#367).

import { api } from "../api/client.ts";
import { tourStore } from "../tour/store.ts";
import { createIntroStore } from "./store.ts";
import { INTRO_IDS } from "./registry.ts";

export const introStore = createIntroStore({
  load: () => api.getIntrosSeen(),
  mark: (ids) => api.markIntrosSeen([...ids]),
  blocked: () => tourStore.getState().tour.status !== "off",
  allIds: INTRO_IDS,
});
