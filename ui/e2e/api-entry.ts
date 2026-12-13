// Built only for the end-to-end tests: hands the page's API client to the
// test as `window.__atlasApi`.
import { api } from "../src/api/client.ts";

(window as unknown as { __atlasApi: typeof api }).__atlasApi = api;

// The page's store, so a test can show state that only the native shell
// produces (a hover target picked under the pointer, #131).
import { atlasStore } from "../src/state/store.ts";

(window as unknown as { __atlasStore: typeof atlasStore }).__atlasStore = atlasStore;

// The mock backend's test helpers (#144): a change on disk, a close request.
import { mockBackendForTests } from "../src/api/client.ts";

(window as unknown as { __atlasMock: typeof mockBackendForTests }).__atlasMock = mockBackendForTests;
