import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { EMPTY_SNAPSHOT, applyEvent } from "./reduce.ts";
import type { Envelope, Snapshot } from "../api/bindings.ts";

// Written by the Rust test `session::tests::shared_fixture_is_fresh_and_consistent`
// (crates/atlas-app/src/session/tests.rs) from a real session and event hub.
interface Fixture {
  default: Snapshot;
  snapshot: Snapshot;
  envelopes: Envelope[];
  final: Snapshot;
}
const fixture: Fixture = JSON.parse(readFileSync(join(import.meta.dirname, "fixture.json"), "utf8"));

test("the shared fixture: snapshot plus events ends equal to Rust's final snapshot", () => {
  assert.ok(fixture.envelopes.length > 5);
  const mirror = fixture.envelopes.reduce(applyEvent, fixture.snapshot);
  assert.deepEqual(mirror, fixture.final);
});

test("the store's empty snapshot is Rust's default", () => {
  assert.deepEqual(EMPTY_SNAPSHOT, fixture.default);
});

test("duplicates and out-of-order envelopes change nothing", () => {
  const shuffled = [...fixture.envelopes];
  const mirror = fixture.envelopes.reduce(applyEvent, fixture.snapshot);
  // Every envelope again, then in reverse: all at or below the mirror's seq.
  const again = [...shuffled, ...shuffled.reverse()].reduce(applyEvent, mirror);
  assert.equal(again, mirror, "the same object: a store sees no change");
  // One envelope older than the snapshot is dropped too.
  const stale: Envelope = { seq: fixture.snapshot.seq, event: { type: "lensChanged", lens: "size" } };
  assert.equal(applyEvent(fixture.snapshot, stale), fixture.snapshot);
});

test("an event replaces only its own field", () => {
  const before = fixture.snapshot;
  const after = applyEvent(before, {
    seq: before.seq + 1,
    event: { type: "cameraChanged", camera: { ...before.camera, heading: 2 } },
  });
  assert.notEqual(after.camera, before.camera);
  for (const key of Object.keys(before) as (keyof Snapshot)[]) {
    if (key !== "camera" && key !== "seq") assert.equal(after[key], before[key], key);
  }
  assert.equal(after.seq, before.seq + 1);
});

test("an unknown event only advances seq", () => {
  const unknown = { seq: 99, event: { type: "fromTheFuture" } } as unknown as Envelope;
  const after = applyEvent(EMPTY_SNAPSHOT, unknown);
  assert.deepEqual(after, { ...EMPTY_SNAPSHOT, seq: 99 });
});
