// Setup for DOM tests. Runs after happy-dom is installed and before each test
// file. Freezes Object.prototype as the shell does (`freezePrototype: true` in
// crates/atlas-app/tauri.conf.json), so code that would break there breaks
// here. Testing Library and happy-dom are already loaded when this runs
// (setup files import them first), so their own setup is not subject to it.

import { afterEach } from "vitest";
import { cleanup } from "@testing-library/react";

afterEach(cleanup);

Object.freeze(Object.prototype);
