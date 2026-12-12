// Built only for the end-to-end tests: hands the page's API client to the
// test as `window.__atlasApi`.
import { api } from "../src/api/client.ts";

(window as unknown as { __atlasApi: typeof api }).__atlasApi = api;
