import test from "node:test";

export function run() {}
const hidden = () => {};
export default hidden;
test("x", () => {});
