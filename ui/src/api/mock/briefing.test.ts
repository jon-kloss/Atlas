// The mock's first-open commands (#367), the briefing frame's decoding, and
// the privacy rule: no e-mail address outside example.invalid in the mock
// data, and no who-to-ask row.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createMockBackend } from "./index.ts";
import { MOCK_BRIEFING } from "./briefing.ts";
import { ApiFailure } from "../backend.ts";
import { BRIEFING_MEDIA_TYPE, briefingOf } from "../briefing.ts";

const code = (c: string) => (e: unknown) => e instanceof ApiFailure && e.error.code === c;

test("the briefing scenario answers its briefing and keeps what was seen", async () => {
  const b = createMockBackend("briefing");
  const got = await b.getBriefing();
  assert.deepEqual(got, MOCK_BRIEFING);
  assert.equal(got.tour.length, 6);
  assert.deepEqual(await b.getFirstOpen(), { firstViewDone: false, tour: "notStarted", stop: 0 });
  await b.setFirstOpen({ firstViewDone: true, tour: "paused", stop: 2 });
  assert.deepEqual(await b.getFirstOpen(), { firstViewDone: true, tour: "paused", stop: 2 });
});

test("other scenarios have no briefing and count the first open as seen", async () => {
  const b = createMockBackend("small");
  await assert.rejects(b.getBriefing(), code("notFound"));
  assert.equal((await b.getFirstOpen()).firstViewDone, true);
  await assert.rejects(createMockBackend("first").getBriefing(), code("noRepository"));
});

test("a briefing frame decodes; a wrong media type or bad JSON does not", () => {
  const bytes = new TextEncoder().encode(JSON.stringify(MOCK_BRIEFING));
  assert.deepEqual(briefingOf(BRIEFING_MEDIA_TYPE, bytes), { ok: true, value: MOCK_BRIEFING });
  assert.equal(briefingOf("text/utf-8", bytes).ok, false);
  assert.equal(briefingOf(BRIEFING_MEDIA_TYPE, new TextEncoder().encode("{")).ok, false);
  assert.equal(briefingOf(BRIEFING_MEDIA_TYPE, new TextEncoder().encode("{}")).ok, false);
});

test("the mock briefing holds no author data", () => {
  const text = readFileSync(new URL("./briefing.ts", import.meta.url), "utf8") + JSON.stringify(MOCK_BRIEFING);
  for (const m of text.matchAll(/@([A-Za-z0-9.-]+\.[A-Za-z]{2,})/g)) {
    assert.equal(m[1], "example.invalid", `an address outside example.invalid: ${m[0]}`);
  }
  assert.ok(!MOCK_BRIEFING.rows.some((r) => (r.kind as string) === "whoToAsk"));
});
