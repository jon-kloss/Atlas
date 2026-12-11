// DOM events to records on a transport. Nothing is coalesced: each DOM event
// is one record, so a measurement sees the worst case (#12).

import { now } from "./clock.ts";
import {
  BUTTON_NONE,
  encode,
  eventKind,
  Flag,
  keyOf,
  type InputRecord,
  type KindName,
} from "./message.ts";
import type { InputTransport } from "./transport.ts";

export type ReportKind = "pointer" | "wheel" | "key";
export type Source = "real" | "synthetic";

/** Page-side numbers for the bench: sent counts and round trips. */
export class SendStats {
  sent = new Map<string, number>();
  rtt = new Map<string, number[]>();

  add(kind: ReportKind, source: Source): void {
    const k = `${kind}.${source}`;
    this.sent.set(k, (this.sent.get(k) ?? 0) + 1);
  }

  addRtt(kind: ReportKind, source: Source, ms: number): void {
    const k = `${kind}.${source}`;
    let list = this.rtt.get(k);
    if (!list) {
      list = [];
      this.rtt.set(k, list);
    }
    list.push(ms);
  }

  total(source: Source): number {
    let n = 0;
    for (const [k, v] of this.sent) if (k.endsWith(source)) n += v;
    return n;
  }
}

function flagsOf(e: MouseEvent | KeyboardEvent): number {
  let f = 0;
  if (e.shiftKey) f |= Flag.shift;
  if (e.ctrlKey) f |= Flag.ctrl;
  if (e.altKey) f |= Flag.alt;
  if (e.metaKey) f |= Flag.meta;
  if (!e.isTrusted) f |= Flag.synthetic;
  return f;
}

/** Wheel delta in physical pixels, whatever unit the event used. */
function wheelPx(delta: number, mode: number, dpr: number): number {
  switch (mode) {
    case WheelEvent.DOM_DELTA_LINE:
      return delta * 16 * dpr;
    case WheelEvent.DOM_DELTA_PAGE:
      return delta * window.innerHeight * dpr;
    default:
      return delta * dpr;
  }
}

export class Forwarder {
  private seq = 0;
  private inFlight = 0;
  private buf = new Uint8Array(40);
  /** Set in bench mode to collect sent counts and round trips. */
  stats: SendStats | null = null;
  /**
   * Bench mode with no real-input phase (`--real-secs 0`): drop events the
   * system produced (a pointer resting over the window, focus changes) so the
   * run records no real rows (#46). Synthetic events are unaffected.
   */
  ignoreReal = false;
  errors = 0;

  private transport: InputTransport;

  constructor(transport: InputTransport) {
    this.transport = transport;
  }

  get pending(): number {
    return this.inFlight;
  }

  /** `t` must be the page clock read first thing in the handler. */
  private send(t: number, kind: KindName, synthetic: boolean, fields: Partial<InputRecord>): void {
    if (this.ignoreReal && !synthetic) return;
    const seq = this.seq++ >>> 0;
    const rec: InputRecord = {
      kind,
      button: BUTTON_NONE,
      buttons: 0,
      flags: 0,
      transport: this.transport.id,
      key: 0,
      seq,
      x: 0,
      y: 0,
      dx: 0,
      dy: 0,
      tJs: t,
      ...fields,
    };
    // The transport may hold the buffer until it is sent; give it a copy.
    const bytes = encode(rec, this.buf).slice();
    const stats = this.stats;
    const rk = eventKind(kind);
    const source: Source = synthetic ? "synthetic" : "real";
    stats?.add(rk, source);
    this.inFlight++;
    this.transport.send(bytes, seq).then(
      () => {
        this.inFlight--;
        stats?.addRtt(rk, source, now() - t);
      },
      (err: unknown) => {
        this.inFlight--;
        if (this.errors++ < 5) console.warn("atlas: input not forwarded", err);
      },
    );
  }

  pointer(t: number, kind: KindName, e: PointerEvent): void {
    const dpr = window.devicePixelRatio || 1;
    this.send(t, kind, !e.isTrusted, {
      button: kind === "pointermove" ? BUTTON_NONE : e.button,
      buttons: e.buttons,
      flags: flagsOf(e),
      x: e.clientX * dpr,
      y: e.clientY * dpr,
    });
  }

  wheel(t: number, e: WheelEvent): void {
    const dpr = window.devicePixelRatio || 1;
    this.send(t, "wheel", !e.isTrusted, {
      buttons: e.buttons,
      flags: flagsOf(e),
      x: e.clientX * dpr,
      y: e.clientY * dpr,
      dx: wheelPx(e.deltaX, e.deltaMode, dpr),
      dy: wheelPx(e.deltaY, e.deltaMode, dpr),
    });
  }

  key(t: number, kind: "keydown" | "keyup", e: KeyboardEvent): void {
    this.send(t, kind, !e.isTrusted, {
      flags: flagsOf(e) | (e.repeat ? Flag.repeat : 0),
      key: keyOf(e),
    });
  }

  close(): void {
    this.transport.close();
  }
}
