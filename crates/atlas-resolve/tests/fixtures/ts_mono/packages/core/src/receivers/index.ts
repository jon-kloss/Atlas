// A barrel: named and star re-exports, and an imported name exported
// without `from`.
import Svc from "./service_default";
import { Store } from "./store";
export { Item } from "./store";
export type { Repo } from "./store";
export * from "./service";

const own = 1;
export { Svc, Store as Box, own };
