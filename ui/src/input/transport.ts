// Input transports, page side. One interface here, one Rust trait in
// crates/atlas-app/src/input/transport.rs; the shell picks one at start-up.

import { invoke } from "@tauri-apps/api/core";
import { TransportId, type TransportName } from "./message.ts";

export interface InputTransport {
  readonly name: TransportName;
  /** The id written into each record. */
  readonly id: number;
  /** Sends one encoded record. Resolves when Rust has acknowledged it. */
  send(record: Uint8Array<ArrayBuffer>, seq: number): Promise<void>;
  close(): void;
}

/** What `input_config` returns. */
export interface InputConfig {
  transport: TransportName;
  /** WebSocket only: `ws://127.0.0.1:<port>/?token=...`. */
  url?: string;
  bench?: BenchConfig;
}

export interface BenchConfig {
  index: number;
  count: number;
  realSecs: number;
  syntheticPerKind: number;
  rateHz: number;
  /** Diagnostic pacing (#50): no catch-up bursts; overdue slots are dropped. */
  noCatchUp?: boolean;
  /** Longest wait for the window and page to be visible before measuring (#50). */
  readyTimeoutMs?: number;
}

/** Whether the page runs inside the Tauri shell. */
export function inShell(): boolean {
  return "__TAURI_INTERNALS__" in window;
}

/** Tauri `invoke`: a `fetch` to the `ipc:` protocol with the raw record. */
class IpcTransport implements InputTransport {
  readonly id: number;
  constructor(readonly name: "invoke" | "post-message") {
    this.id = TransportId[name];
  }
  async send(record: Uint8Array<ArrayBuffer>): Promise<void> {
    await invoke("input_event", record);
  }
  close(): void {}
}

/**
 * Makes Tauri's IPC use `window.ipc.postMessage` for the rest of this page
 * load. Tauri 2.13 offers no public handler for raw postMessage; its own
 * postMessage path is the fallback it takes when a `fetch` to the `ipc:`
 * protocol fails (scripts/ipc-protocol.js in Tauri). So the next such fetch
 * is made to fail once. Rust records which path each record actually took.
 */
export function forcePostMessage(): void {
  const original = window.fetch;
  window.fetch = function (input: RequestInfo | URL, init?: RequestInit) {
    const url =
      typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    if (isIpcUrl(url)) {
      window.fetch = original;
      return Promise.reject(new TypeError("atlas: ipc fetch disabled to measure postMessage"));
    }
    return original.call(window, input, init);
  };
}

/** Tauri's IPC origin: `ipc://localhost` (macOS, Linux) or `ipc.localhost` over http (Windows). */
function isIpcUrl(url: string): boolean {
  try {
    const u = new URL(url);
    return u.protocol === "ipc:" || u.hostname === "ipc.localhost";
  } catch {
    return false;
  }
}

/** A WebSocket to the shell on 127.0.0.1; each record is acknowledged with its seq. */
class WebSocketTransport implements InputTransport {
  readonly name = "websocket" as const;
  readonly id = TransportId.websocket;
  private pending = new Map<number, { resolve: () => void; reject: (e: Error) => void }>();
  private constructor(private ws: WebSocket) {
    ws.binaryType = "arraybuffer";
    // A dropped socket fails every send in flight instead of leaving it hanging.
    ws.onclose = () => this.failAll("atlas: input WebSocket closed");
    ws.onerror = () => this.failAll("atlas: input WebSocket error");
    ws.onmessage = (e) => {
      if (!(e.data instanceof ArrayBuffer) || e.data.byteLength !== 4) return;
      const seq = new DataView(e.data).getUint32(0, true);
      const p = this.pending.get(seq);
      if (p) {
        this.pending.delete(seq);
        p.resolve();
      }
    };
  }
  static open(url: string): Promise<WebSocketTransport> {
    return new Promise((resolve, reject) => {
      const ws = new WebSocket(url);
      ws.onopen = () => resolve(new WebSocketTransport(ws));
      ws.onerror = () => reject(new Error("atlas: input WebSocket did not open"));
    });
  }
  send(record: Uint8Array<ArrayBuffer>, seq: number): Promise<void> {
    return new Promise((resolve, reject) => {
      if (this.ws.readyState !== WebSocket.OPEN) {
        reject(new Error("atlas: input WebSocket closed"));
        return;
      }
      this.pending.set(seq, { resolve, reject });
      this.ws.send(record);
    });
  }
  private failAll(why: string): void {
    for (const p of this.pending.values()) p.reject(new Error(why));
    this.pending.clear();
  }
  close(): void {
    this.ws.close();
    this.failAll("atlas: input WebSocket closed by the page");
  }
}

/** Opens the transport the shell asked for. */
export async function openTransport(config: InputConfig): Promise<InputTransport> {
  switch (config.transport) {
    case "invoke":
      return new IpcTransport("invoke");
    case "post-message":
      forcePostMessage();
      return new IpcTransport("post-message");
    case "websocket":
      if (!config.url) throw new Error("atlas: no WebSocket URL from the shell");
      return WebSocketTransport.open(config.url);
  }
}
