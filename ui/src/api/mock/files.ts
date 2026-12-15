// The file commands of the mock backend (#142): an in-memory repository
// with the same rules as Rust (crates/atlas-app/src/files): the page names a
// file by node id, a save with a stale hash writes nothing, and a change
// "on disk" (`simulateDiskChange`) to an open file publishes
// `fileChangedOnDisk` while Atlas's own saves do not.
//
// Mock files hold `\n` endings only, so editor text and file text are the
// same. Kept free of non-erasable syntax (Node type stripping).

import type { ApiEvent, FileMeta, NodeId, NodeRef, SaveOutcome } from "../bindings.ts";
import { ApiFailure } from "../backend.ts";
import type { FileFrame, SpansFrame } from "../frame.ts";
import { BIG, BROKEN, LOGO, MAIN, mockSymbols } from "./overview.ts";

/** A deterministic stand-in for BLAKE3: 64 hex digits from FNV-1a. */
export function mockHash(text: string): string {
  let h = 0xcbf29ce484222325n;
  for (const b of new TextEncoder().encode(text)) {
    h ^= BigInt(b);
    h = (h * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return h.toString(16).padStart(16, "0").repeat(4);
}

/** What the mock repository holds for a file node. */
export function mockText(n: NodeRef): string {
  const head = `// ${n.path ?? n.name}\n`;
  if (n.id === MAIN.id) {
    // Symbols sit on the lines `mockSymbols` names.
    const at = new Map((mockSymbols(n.id) ?? []).map((x) => [x.startLine, x.name]));
    const lines = Array.from({ length: 60 }, (_, i) =>
      i === 0 ? head.trimEnd() : at.has(i + 1) ? `pub fn ${at.get(i + 1)}() {}` : `    // line ${i + 1}`,
    );
    return `${lines.join("\n")}\n`;
  }
  if (n.id === BIG.id) {
    return head + Array.from({ length: 1999 }, (_, i) => `fn function_${i}() { /* ${i} */ }`).join("\n") + "\n";
  }
  return `${head}fn main() {}\n`;
}

/** The mock's highlight classes, in the order of `CLASS_NAMES` in atlas-parse. */
export const MOCK_CLASSES = ["keyword", "string", "comment", "function", "type", "variable", "constant", "number"];

/** Comments and a few keywords: enough to see colour. Offsets are UTF-16 units, as in Rust's answer. */
export function mockSpans(text: string): SpansFrame {
  const starts: number[] = [];
  const ends: number[] = [];
  const classes: number[] = [];
  for (const m of text.matchAll(/\/\/[^\n]*|\/\*[^]*?\*\/|\b(?:fn|pub|struct|let|impl)\b/g)) {
    starts.push(m.index);
    ends.push(m.index + m[0].length);
    classes.push(m[0].startsWith("/") ? 2 : 0);
  }
  return {
    meta: { count: starts.length, skipped: null, classNames: MOCK_CLASSES },
    starts: Uint32Array.from(starts),
    ends: Uint32Array.from(ends),
    classes: Uint8Array.from(classes),
  };
}

export interface MockFiles {
  readFile(node: NodeId): Promise<FileFrame>;
  openFile(node: NodeId): Promise<FileFrame>;
  highlightFile(node: NodeId): Promise<SpansFrame>;
  highlightText(node: NodeId, text: string): Promise<SpansFrame>;
  closeFile(node: NodeId): Promise<void>;
  statFile(node: NodeId): Promise<FileMeta>;
  saveFile(node: NodeId, expectedHash: string | null, text: string): Promise<SaveOutcome>;
  /** Test helper: another program writes (`text`) or deletes (`null`) the file. */
  simulateDiskChange(node: NodeId, text: string | null): void;
}

export function createMockFiles(
  nodes: () => NodeRef[],
  hasRepo: () => boolean,
  publish: (event: ApiEvent) => void,
  /** A scenario's own text for a file, before the mock's (#521). */
  textFor: (n: NodeRef) => string | null = () => null,
): MockFiles {
  /** Text on disk by node; `null` once deleted. Filled on first use. */
  const disk = new Map<NodeId, string | null>();
  /** Open files and the hash Atlas last knew. */
  const open = new Map<NodeId, string | null>();
  let generation = 0;

  const node = (id: NodeId): NodeRef => {
    if (!hasRepo()) throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
    const n = nodes().find((x) => x.id === id && x.kind === "file");
    if (!n) throw new ApiFailure({ code: "notFound", message: `mock: no file ${id}` });
    return n;
  };
  const textOf = (n: NodeRef): string | null => {
    if (!disk.has(n.id)) disk.set(n.id, textFor(n) ?? mockText(n));
    return disk.get(n.id) ?? null;
  };
  const meta = (n: NodeRef, text: string): FileMeta => {
    if (n.id === LOGO.id) {
      return {
        node: n.id, name: n.name, len: 90_000, lines: 0, encoding: "other", lineEnding: "none",
        readOnly: "binary", binary: true, hasText: false, textLimit: 64_000_000, diskHash: mockHash(n.id),
      };
    }
    const len = new TextEncoder().encode(text).length;
    const endings = text.split("\n").length - 1;
    return {
      node: n.id,
      name: n.name,
      len,
      lines: endings + (text === "" || text.endsWith("\n") ? 0 : 1),
      encoding: "utf8",
      lineEnding: endings > 0 ? "lf" : "none",
      readOnly: n.id === BROKEN.id ? "tooManyLines" : null,
      binary: false,
      hasText: true,
      textLimit: 64_000_000,
      diskHash: mockHash(text),
    };
  };
  const read = (id: NodeId): FileFrame => {
    const n = node(id);
    const text = textOf(n);
    if (text === null) throw new ApiFailure({ code: "notFound", message: "mock: the file is not on disk" });
    const m = meta(n, text);
    return { meta: m, text: m.hasText ? text : null };
  };

  return {
    async readFile(id) {
      return read(id);
    },
    async openFile(id) {
      const f = read(id);
      open.set(id, f.meta.diskHash);
      return f;
    },
    async highlightFile(id) {
      const n = node(id);
      return mockSpans(textOf(n) ?? "");
    },
    async highlightText(id, text) {
      node(id);
      return mockSpans(text);
    },
    async closeFile(id) {
      open.delete(id);
    },
    async statFile(id) {
      return read(id).meta;
    },
    async saveFile(id, expectedHash, text) {
      const n = node(id);
      const now = textOf(n);
      const diskHash = now === null ? null : mockHash(now);
      if (diskHash !== expectedHash) return { type: "conflict", diskHash };
      disk.set(id, text);
      const written = mockHash(text);
      if (open.has(id)) open.set(id, written);
      return { type: "saved", diskHash: written };
    },
    simulateDiskChange(id, text) {
      const n = node(id);
      disk.set(n.id, text);
      const now = text === null ? null : mockHash(text);
      if (!open.has(id) || open.get(id) === now) return;
      open.set(id, now);
      generation += 1;
      publish({
        type: "fileChangedOnDisk",
        diskChange: { generation, node: id, diskHash: now, deleted: text === null },
      });
    },
  };
}
