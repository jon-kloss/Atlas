// The backend inside the Tauri shell: the generated commands.

import { Channel } from "@tauri-apps/api/core";
import { commands, type Envelope } from "./bindings.ts";
import { unwrap, type ApiBackend } from "./backend.ts";
import {
  getBlastRadius,
  getBlockMetrics,
  getBriefing,
  getConnections,
  getEdgeSites,
  getHighlightMarks,
  getMinimap,
  getPathsBetween,
  listCycles,
  listHubs,
  listUnused,
  highlightFile,
  highlightText,
  listParseProblems,
  listRankedFiles,
  listSymbols,
  openFile,
  readFile,
  saveFile,
  setHighlight,
} from "./binary.ts";

export function createTauriBackend(): ApiBackend {
  return {
    // Connection and tool queries (#423).
    getConnections: async (node) => unwrap(await getConnections(node)),
    getEdgeSites: async (src, dst, kind) => unwrap(await getEdgeSites(src, dst, kind)),
    getBlastRadius: async (node, depth, possible) => unwrap(await getBlastRadius(node, depth, possible)),
    getPathsBetween: async (from, to, max, possible) => unwrap(await getPathsBetween(from, to, max, possible)),
    listCycles: async (modules, possible) => unwrap(await listCycles(modules, possible)),
    listUnused: async (possible) => unwrap(await listUnused(possible)),
    listHubs: async (possible) => unwrap(await listHubs(possible)),
    // First open (#367).
    getBriefing: async () => unwrap(await getBriefing()),
    getFirstOpen: async () => unwrap(await commands.getFirstOpen()),
    async setFirstOpen(seen) {
      unwrap(await commands.setFirstOpen(seen));
    },
    // Feature introductions (#368).
    getIntrosSeen: async () => unwrap(await commands.getIntrosSeen()),
    async markIntrosSeen(ids) {
      unwrap(await commands.markIntrosSeen(ids));
    },
    async getSnapshot() {
      return unwrap(await commands.getSnapshot());
    },
    async subscribe(onEnvelope) {
      // A channel serves one call (see the doc on `subscribe` in bindings.ts).
      const channel = new Channel<Envelope>();
      channel.onmessage = onEnvelope;
      return unwrap(await commands.subscribe(channel));
    },
    async select(id) {
      unwrap(await commands.select(id));
    },
    async clearSelection() {
      unwrap(await commands.clearSelection());
    },
    async previewNode(node, restore) {
      unwrap(await commands.previewNode(node, restore));
    },
    async setLens(lens) {
      unwrap(await commands.setLens(lens));
    },
    async setTimeWindow(window) {
      unwrap(await commands.setTimeWindow(window));
    },
    async loadCustomLens(path) {
      return unwrap(await commands.loadCustomLens(path));
    },
    async listLenses() {
      return unwrap(await commands.listLenses());
    },
    async setMode(mode) {
      unwrap(await commands.setMode(mode));
    },
    async setTheme(theme) {
      unwrap(await commands.setTheme(theme));
    },
    async setReducedMotion(on) {
      unwrap(await commands.setReducedMotion(on));
    },
    async setMapInsets(insets) {
      unwrap(await commands.setMapInsets(insets));
    },
    async setDockedSizes({ left, right }) {
      unwrap(await commands.setDockedSizes(left ?? null, right ?? null));
    },
    async openRepository(path) {
      unwrap(await commands.openRepository(path));
    },
    async rebuildIndex() {
      unwrap(await commands.rebuildIndex());
    },
    async useScipIndex(path) {
      unwrap(await commands.useScipIndex(path));
    },
    async listRecent() {
      return unwrap(await commands.listRecent());
    },
    async openRecent(id) {
      unwrap(await commands.openRecent(id));
    },
    async forgetRecent(id) {
      unwrap(await commands.forgetRecent(id));
    },
    async listParseProblems() {
      return unwrap(await listParseProblems());
    },
    async getOverview(node) {
      return unwrap(await commands.getOverview(node));
    },
    async editorOptions() {
      return unwrap(await commands.editorOptions());
    },
    async setEditor(id, args, browse) {
      return unwrap(await commands.setEditor(id, args, browse));
    },
    async openInEditor(node, line, column) {
      unwrap(await commands.openInEditor(node, line, column));
    },
    async listSymbols(file) {
      return unwrap(await listSymbols(file));
    },
    async getHistory(node) {
      return unwrap(await commands.getHistory(node));
    },
    async getRepoOverview() {
      return unwrap(await commands.getRepoOverview());
    },
    getBlockMetrics: async (...args) => unwrap(await getBlockMetrics(...args)),
    async listRankedFiles(container, lens, blockMap) {
      return unwrap(await listRankedFiles(container, lens, blockMap));
    },
    async searchNames(query, limit) {
      return unwrap(await commands.searchNames(query, limit));
    },
    async searchText(query, limit) {
      return unwrap(await commands.searchText(query, limit));
    },
    async searchTopic(query, limit) {
      return unwrap(await commands.searchTopic(query, limit));
    },
    async exportList(table, format) {
      return unwrap(await commands.exportList(table, format));
    },
    async flyTo(target) {
      unwrap(await commands.flyTo(target));
    },
    async jumpToLevel(level) {
      unwrap(await commands.jumpToLevel(level));
    },
    async goUp() {
      unwrap(await commands.goUp());
    },
    async zoomInto(node) {
      unwrap(await commands.zoomInto(node));
    },
    async fitAll() {
      unwrap(await commands.fitAll());
    },
    async setHeading(heading) {
      unwrap(await commands.setHeading(heading));
    },
    async panTo(centre) {
      unwrap(await commands.panTo(centre));
    },
    async historyBack() {
      unwrap(await commands.historyBack());
    },
    async historyForward() {
      unwrap(await commands.historyForward());
    },
    async getMinimap() {
      return unwrap(await getMinimap());
    },
    async setHighlight(label, nodes, tiers) {
      unwrap(await setHighlight(label, nodes, tiers));
    },
    async clearHighlight() {
      unwrap(await commands.clearHighlight());
    },
    async setFocusPossible(include) {
      unwrap(await commands.setFocusPossible(include));
    },
    async getHighlightMarks() {
      return unwrap(await getHighlightMarks());
    },
    async readFile(node) {
      return unwrap(await readFile(node));
    },
    async openFile(node) {
      return unwrap(await openFile(node));
    },
    async highlightFile(node) {
      return unwrap(await highlightFile(node));
    },
    async closeFile(node) {
      unwrap(await commands.closeFile(node));
    },
    async statFile(node) {
      return unwrap(await commands.statFile(node));
    },
    async saveFile(node, expectedHash, text) {
      return unwrap(await saveFile(node, expectedHash, text));
    },
    async highlightText(node, text) {
      return unwrap(await highlightText(node, text));
    },
    async setUnsaved(node, unsaved) {
      unwrap(await commands.setUnsaved(node, unsaved));
    },
    async confirmClose(discard) {
      unwrap(await commands.confirmClose(discard));
    },
    async showCode(node, line) {
      unwrap(await commands.showCode(node, line));
    },
  };
}
