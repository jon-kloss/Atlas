// The highlight set's raw-byte wrappers (#348): ids as unsigned 64-bit
// little-endian integers, the label percent-encoded in a header.
import { beforeEach, expect, test, vi } from "vitest";

const core = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => core);

import { encodeNodeIds, getHighlightMarks, setHighlight } from "./binary";
import { encodeRects } from "./frame";

beforeEach(() => {
  core.invoke.mockReset();
});

test("ids are 8 bytes each, little-endian, in the order given", () => {
  const bytes = encodeNodeIds(["0000000000000001", "0102030405060708", "ffffffffffffffff"]);
  expect(Array.from(bytes)).toEqual([
    1, 0, 0, 0, 0, 0, 0, 0,
    8, 7, 6, 5, 4, 3, 2, 1,
    255, 255, 255, 255, 255, 255, 255, 255,
  ]);
  expect(encodeNodeIds([]).length).toBe(0);
  expect(() => encodeNodeIds(["12"])).toThrow(/not a node id/);
});

test("setHighlight sends the ids as the body and the label in x-atlas-label", async () => {
  core.invoke.mockResolvedValue(null);
  const got = await setHighlight("Search: café & <b>", ["00000000000000ff"]);
  expect(got).toEqual({ status: "ok", data: null });
  expect(core.invoke).toHaveBeenCalledTimes(1);
  const [cmd, body, options] = core.invoke.mock.calls[0];
  expect(cmd).toBe("set_highlight");
  expect(Array.from(body as Uint8Array)).toEqual([255, 0, 0, 0, 0, 0, 0, 0]);
  expect(options).toEqual({ headers: { "x-atlas-label": "Search%3A%20caf%C3%A9%20%26%20%3Cb%3E" } });
  expect(decodeURIComponent(options.headers["x-atlas-label"])).toBe("Search: café & <b>");
});

test("setHighlight passes Rust's error on, and refuses a bad id without a call", async () => {
  core.invoke.mockRejectedValue({ code: "noRepository", message: "no repository is open" });
  expect(await setHighlight("x", [])).toEqual({
    status: "error",
    error: { code: "noRepository", message: "no repository is open" },
  });
  core.invoke.mockReset();
  const bad = await setHighlight("x", ["not-an-id"]);
  expect(bad.status).toBe("error");
  expect(core.invoke).not.toHaveBeenCalled();
});

test("getHighlightMarks decodes the rects frame, and notFound is an error", async () => {
  const frame = encodeRects(
    { bounds: [-10, -10, 10, 10], generation: 3, regions: false, simplified: false },
    [[1, 2, 1, 1, 0, 2]],
  );
  core.invoke.mockResolvedValue(frame.slice().buffer);
  const got = await getHighlightMarks();
  expect(core.invoke.mock.calls[0][0]).toBe("get_highlight_marks");
  if (got.status !== "ok") throw new Error(`expected ok: ${JSON.stringify(got)}`);
  expect(got.data.meta.generation).toBe(3);
  expect(Array.from(got.data.kind)).toEqual([2]);
  core.invoke.mockRejectedValue({ code: "notFound", message: "nothing is lit" });
  expect(await getHighlightMarks()).toEqual({ status: "error", error: { code: "notFound", message: "nothing is lit" } });
});

test("setHighlight with tiers sends a byte per id after the ids and the x-atlas-tiers header (#449)", async () => {
  core.invoke.mockResolvedValue(null);
  const got = await setHighlight("Blast radius", ["0000000000000001", "0000000000000002"], [0, 3]);
  expect(got).toEqual({ status: "ok", data: null });
  const [, body, options] = core.invoke.mock.calls[0];
  expect(Array.from(body as Uint8Array)).toEqual([1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 3]);
  expect(options.headers["x-atlas-tiers"]).toBe("1");
  core.invoke.mockReset();
  for (const tiers of [[0], [0, 256], [0, 1.5]]) {
    const bad = await setHighlight("x", ["0000000000000001", "0000000000000002"], tiers);
    expect(bad.status).toBe("error");
  }
  expect(core.invoke).not.toHaveBeenCalled();
});
