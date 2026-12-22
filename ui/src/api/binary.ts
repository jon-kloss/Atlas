// Hand-written wrappers for the raw-byte commands (#122). tauri-specta cannot
// describe a command whose answer is raw bytes, so each wrapper states its
// signature here; the metadata types come from the generated bindings.ts.
// Rust side: crates/atlas-app/src/api/binary.rs. Frame format: frame.ts.

import { invoke } from "@tauri-apps/api/core";
import type { ApiError, Briefing, BytesMeta, EdgeKind, LensId, NodeId, SaveOutcome, Theme } from "./bindings.ts";
import { briefingOf } from "./briefing.ts";
import {
  decodeBytes,
  decodeFile,
  decodeLinks,
  decodeNodeList,
  decodeRects,
  decodeSpans,
  type Decoded,
  type FileFrame,
  type LinksFrame,
  type NodeListFrame,
  type RectsFrame,
  type SpansFrame,
} from "./frame.ts";

/** What an invoke of a raw-byte command can fail with. */
export type BinaryError = ApiError | { code: "internal"; message: string };

export type Result<T> = { status: "ok"; data: T } | { status: "error"; error: BinaryError };

const asError = (e: unknown): BinaryError =>
  typeof e === "object" && e !== null && "code" in e && "message" in e
    ? (e as ApiError)
    : { code: "internal", message: String(e) };

async function call<T>(
  cmd: string,
  args: Record<string, unknown> | Uint8Array | undefined,
  headers: Record<string, string> | undefined,
  decode: (buf: ArrayBuffer) => Decoded<T>,
): Promise<Result<T>> {
  try {
    const answer = await invoke<ArrayBuffer | number[]>(cmd, args, headers ? { headers } : undefined);
    // The postMessage fallback hands back a JSON array of numbers.
    const buf = answer instanceof ArrayBuffer ? answer : Uint8Array.from(answer).buffer;
    const d = decode(buf);
    return d.ok
      ? { status: "ok", data: d.value }
      : { status: "error", error: { code: "internal", message: d.error } };
  } catch (e) {
    return { status: "error", error: asError(e) };
  }
}

/** Debug builds only: sends `bytes` as a raw body; the answer is them again in a `bytes` frame. */
export const debugEchoFrame = (bytes: Uint8Array, mediaType = "application/octet-stream") =>
  call("debug_echo_frame", bytes, { "x-atlas-media-type": mediaType }, decodeBytes) as Promise<
    Result<{ meta: BytesMeta; payload: Uint8Array }>
  >;

/**
 * The briefing and the six tour stops of the open repository (#367), as a
 * `bytes` frame holding JSON (it can pass 8 KB).
 */
export const getBriefing = () =>
  call("get_briefing", undefined, undefined, (buf) => {
    const d = decodeBytes(buf);
    return d.ok ? briefingOf(d.value.meta.mediaType, d.value.payload) : d;
  }) as Promise<Result<Briefing>>;

/** The files that parsed with errors, as a `nodeList` frame (#136). */
export const listParseProblems = () =>
  call("list_parse_problems", undefined, undefined, decodeNodeList) as Promise<Result<NodeListFrame>>;

/**
 * Every symbol of the file `file` names, in source order, as a `nodeList`
 * frame (#138). Row `flags`: depth in the low four bits, kind of symbol in
 * the high four; `value` is the start line.
 */
export const listSymbols = (file: NodeId) =>
  call("list_symbols", { file }, undefined, decodeNodeList) as Promise<Result<NodeListFrame>>;

/**
 * The files below the module, district or region `container`, ranked for
 * `lens`, as a `nodeList` frame (#139): `name` is the path, `value` the lens
 * value (0 under the Structure lens), most first, ties by path. At most 10,000
 * rows; `meta.total` is how many files there are.
 */
export const listRankedFiles = (container: NodeId | null, lens: LensId, blockMap = false) =>
  call("list_ranked_files", blockMap ? { container, lens, blockMap } : { container, lens }, undefined, decodeNodeList) as Promise<Result<NodeListFrame>>;

/** Missing ids are omitted. Style rows have #RRGGBB and normalized height.
 * Fact rows have a class label and raw measure, with flag 1 when known. */
export const getBlockMetrics = (ids: NodeId[], lens: LensId, theme: Theme, facts = false) => {
  const headers: Record<string, string> = { "x-atlas-view": JSON.stringify([lens, theme]) };
  if (facts) headers["x-atlas-facts"] = "1";
  return call("get_block_metrics", encodeNodeIds(ids), headers, decodeNodeList) as Promise<Result<NodeListFrame>>;
};

/** Debug builds only: a `nodeList` frame of `count` made-up rows. */
export const debugNodeListFrame = (count: number) =>
  call("debug_node_list_frame", { count }, undefined, decodeNodeList) as Promise<Result<NodeListFrame>>;

/**
 * The city's outline for the minimap (#134): one rectangle per district, or
 * per region when the project has regions. Fetch again on `layoutChanged`.
 */
export const getMinimap = () =>
  call("get_minimap", undefined, undefined, decodeRects) as Promise<Result<RectsFrame>>;

/**
 * Highlight spans of the file `node` names, read from disk by Rust. Offsets
 * are editor offsets (UTF-16 units) into the text `read_file` sends. A newer
 * highlight request stops this one (its answer then has `meta.skipped` set).
 */
export const highlightFile = (node: NodeId) =>
  call("highlight_file", { node }, undefined, decodeSpans) as Promise<Result<SpansFrame>>;

/**
 * Highlight spans of `text`, exactly what the editor holds, in the language of
 * the file `node` names. Send it again after edits (#144).
 */
export const highlightText = (node: NodeId, text: string) =>
  call("highlight_text", new TextEncoder().encode(text), { "x-atlas-node": node }, decodeSpans) as Promise<
    Result<SpansFrame>
  >;

/**
 * The file `node` names, for the code panel (#142): metadata and the editor
 * text (`null` for a binary file or one over 64 MB). The page never sends a
 * path.
 */
export const readFile = (node: NodeId) =>
  call("read_file", { node }, undefined, decodeFile) as Promise<Result<FileFrame>>;

/**
 * As `readFile`, and Rust watches the file: a change on disk by anything but
 * Atlas's own save arrives as a `fileChangedOnDisk` event until `closeFile`.
 */
export const openFile = (node: NodeId) =>
  call("open_file", { node }, undefined, decodeFile) as Promise<Result<FileFrame>>;

/**
 * Saves `text`, exactly what the editor holds, to the file `node` names, if
 * the bytes on disk still hash to `expectedHash` (`meta.diskHash` from the
 * last read or save; `null` when the file was deleted on disk and the user
 * keeps theirs). Rust restores the byte-order mark and line endings. Answers
 * `saved` with the new hash, `conflict` (nothing written), or `refused`.
 */
export async function saveFile(node: NodeId, expectedHash: string | null, text: string): Promise<Result<SaveOutcome>> {
  try {
    const data = await invoke<SaveOutcome>("save_file", new TextEncoder().encode(text), {
      headers: { "x-atlas-node": node, "x-atlas-expected-hash": expectedHash ?? "" },
    });
    return { status: "ok", data };
  } catch (e) {
    return { status: "error", error: asError(e) };
  }
}

// Connection and tool queries (#423): each answers a `links` frame, whose
// `meta.summary.query` says which. Row fields per query: frame.ts `LinkRow`.

/** Everything in and out of `node`, every kind and confidence, grouped in the summary. */
export const getConnections = (node: NodeId) =>
  call("get_connections", { node }, undefined, decodeLinks) as Promise<Result<LinksFrame>>;

/** The code sites of one edge, by path then line. */
export const getEdgeSites = (src: NodeId, dst: NodeId, kind: EdgeKind) =>
  call("get_edge_sites", { src, dst, kind }, undefined, decodeLinks) as Promise<Result<LinksFrame>>;

/** What depends on `node`, to `depth` layers (`null`: 2), by layer. */
export const getBlastRadius = (node: NodeId, depth: number | null, includePossible: boolean) =>
  call("get_blast_radius", { node, depth, includePossible }, undefined, decodeLinks) as Promise<Result<LinksFrame>>;

/** The shortest dependency paths between two nodes (`null` or 0: at most 20). */
export const getPathsBetween = (from: NodeId, to: NodeId, maxPaths: number | null, includePossible = false) =>
  call("get_paths_between", { from, to, maxPaths, includePossible }, undefined, decodeLinks) as Promise<Result<LinksFrame>>;

/** Every dependency cycle between files, or between modules, largest first. */
export const listCycles = (modules: boolean, includePossible: boolean) =>
  call("list_cycles", { modules, includePossible }, undefined, decodeLinks) as Promise<Result<LinksFrame>>;

/** Unused files, then unused symbols (provisional). */
export const listUnused = (includePossible: boolean) =>
  call("list_unused", { includePossible }, undefined, decodeLinks) as Promise<Result<LinksFrame>>;

/** The hub files, most depended on first. */
export const listHubs = (includePossible: boolean) =>
  call("list_hubs", { includePossible }, undefined, decodeLinks) as Promise<Result<LinksFrame>>;

/** The header `set_highlight` reads the label from. */
export const LABEL_HEADER = "x-atlas-label";
/** Set to "1" when a tier byte per id follows the ids (#449). */
export const TIERS_HEADER = "x-atlas-tiers";

/**
 * Node ids as `set_highlight`'s body (#348): each id (16 lowercase hex
 * digits) as an unsigned 64-bit little-endian integer, 8 bytes each, in the
 * order given. Throws on an id that is not 16 hex digits.
 */
export function encodeNodeIds(nodes: readonly NodeId[]): Uint8Array {
  const out = new Uint8Array(nodes.length * 8);
  const v = new DataView(out.buffer);
  nodes.forEach((id, i) => {
    if (!/^[0-9a-fA-F]{16}$/.test(id)) throw new Error(`not a node id: ${JSON.stringify(id)}`);
    v.setBigUint64(i * 8, BigInt(`0x${id}`), true);
  });
  return out;
}

/**
 * Lights the files (and the files of the symbols) `nodes` names and dims
 * everything else (#348). The label (repository text may be in it) goes in
 * the `x-atlas-label` header, percent-encoded. With `tiers` (one per node,
 * 0 brightest, #449) the body carries a byte per id after the ids and the
 * `x-atlas-tiers` header says so. Resolves once Rust queued the request;
 * what is lit arrives as `highlightChanged`.
 */
export async function setHighlight(
  label: string,
  nodes: readonly NodeId[],
  tiers?: readonly number[] | null,
): Promise<Result<null>> {
  let body: Uint8Array;
  try {
    const ids = encodeNodeIds(nodes);
    if (tiers == null) {
      body = ids;
    } else {
      if (tiers.length !== nodes.length) throw new Error("one tier per node");
      body = new Uint8Array(ids.length + tiers.length);
      body.set(ids);
      tiers.forEach((t, i) => {
        if (!Number.isInteger(t) || t < 0 || t > 255) throw new Error(`not a tier: ${t}`);
        body[ids.length + i] = t;
      });
    }
  } catch (e) {
    return { status: "error", error: { code: "refused", message: e instanceof Error ? e.message : String(e) } };
  }
  const headers: Record<string, string> = { [LABEL_HEADER]: encodeURIComponent(label) };
  if (tiers != null) headers[TIERS_HEADER] = "1";
  try {
    await invoke("set_highlight", body, { headers });
    return { status: "ok", data: null };
  } catch (e) {
    return { status: "error", error: asError(e) };
  }
}

/**
 * The lit buildings for the minimap (#348), as a `rects` frame in the
 * minimap's coordinates: kind 2 is one building, kind 3 a district with lit
 * files (when more than 2,000 are lit, `meta.simplified`), its `category`
 * the lit share of its files in thousandths. `notFound` while nothing is
 * lit. Fetch again when `highlight.generation` moves.
 */
export const getHighlightMarks = () =>
  call("get_highlight_marks", undefined, undefined, decodeRects) as Promise<Result<RectsFrame>>;
