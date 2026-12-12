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
import type { FileFrame } from "../frame.ts";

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
export const mockText = (n: NodeRef): string => `// ${n.path ?? n.name}\nfn main() {}\n`;

export interface MockFiles {
  readFile(node: NodeId): Promise<FileFrame>;
  openFile(node: NodeId): Promise<FileFrame>;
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
    if (!disk.has(n.id)) disk.set(n.id, mockText(n));
    return disk.get(n.id) ?? null;
  };
  const meta = (n: NodeRef, text: string): FileMeta => {
    const len = new TextEncoder().encode(text).length;
    const endings = text.split("\n").length - 1;
    return {
      node: n.id,
      name: n.name,
      len,
      lines: endings + (text === "" || text.endsWith("\n") ? 0 : 1),
      encoding: "utf8",
      lineEnding: endings > 0 ? "lf" : "none",
      readOnly: null,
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
    return { meta: meta(n, text), text };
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
