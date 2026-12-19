import { useEffect, useEffectEvent, useRef, useState } from "react";
import { api, type NodeRef } from "../api/client";
import { blocks as t } from "../strings/blocks";
import { answerFor, result, type Answer } from "./answers";
import { extractReferences, type Item } from "./evidence";
import type { Block, City } from "./geometry";
import { needsLinks, type Question } from "./questions";
import { useQuery, type Query } from "./useQuery";
import { useChangedFiles, useIndex } from "../state/selectors";
import { ParseProblems } from "../regions/status/ParseProblems";
import { problemsLabel } from "../regions/status/status";

export type Page = keyof typeof t.pages;
type PinnedNote = Item & { text: string };
const sessionNotes = new Map<string, PinnedNote[]>();
const empty = result("");
type InvestigationQuery = Query & { city: City; loading: string; origin?: string };
type MapTarget = { open: boolean; partial: boolean; select: (id: string) => void };

export function useInvestigation(
  root: string, city: City | undefined, current: Block | undefined, show: (p: Page) => void,
  map?: MapTarget,
) {
  const [question, setQuestion] = useState("");
  const [query, setQuery] = useState<InvestigationQuery>();
  const [local, setLocal] = useState<{ city?: City; answer: Answer }>();
  const [editing, setEditing] = useState(false);
  const stale = query && query.city !== city;
  const { answer: remote, settled, checking } = useQuery(stale ? undefined : query, query?.loading ?? t.checking, t.unavailable);
  // Keep completed evidence for Notes and Share while a new draft hides
  // the old answer. Graph changes invalidate both through the same query.
  const outdated = stale || (!query && local && local.city !== city);
  const response = outdated ? result(t.askUpdated) : remote ?? local?.answer ?? empty;
  const evidence = outdated || (query && !settled) ? empty : response;
  const answer = editing ? empty : response;
  // A graph refresh can replace evidence, but only the original, still open
  // submission can move the map. Reopening the panel never replays a jump.
  const pending = useRef(false);
  const open = map?.open;
  const move = useEffectEvent((id: string) => map?.select(id));
  useEffect(() => {
    if (!open || stale || query?.origin !== current?.id) pending.current = false;
    if (!pending.current || !settled) return;
    pending.current = false;
    if (answer.destination) move(answer.destination.id);
  }, [open, stale, query, current?.id, answer.destination, settled]);

  function cancelNavigation() {
    pending.current = false;
  }

  function ask(text: string) {
    cancelNavigation();
    if (!settled) setQuery(undefined);
    setEditing(true);
    setQuestion(text);
  }

  const [input, paste] = useState("");
  const [diff, review] = useState(false);
  const [notes, updateNotes] = useState(() => sessionNotes.get(root) ?? []);
  const [note, draft] = useState("");

  function reply(value: Answer) {
    pending.current = false;
    setQuery(undefined);
    setEditing(false);
    setLocal({ answer: value, city });
    show("Ask");
  }

  function submit(q: Question, page: Page = "Ask") {
    if (q.action === "stack" || q.action === "diff") {
      review(q.action === "diff");
      paste("");
      return show("Debug");
    }
    if (q.action === "note") {
      draft(evidence.title);
      return show("Notes");
    }
    if (!city) return reply(result(t.askHelp));
    const graph = needsLinks(q);
    const loading = graph ? t.askLinks : q.action === "history" ? t.askHistory :
      q.action === "explain" ? t.askOverview : t.askPaths;
    setEditing(false);
    setLocal(undefined);
    pending.current = page === "Ask";
    if (page !== "Ask") setQuestion("");
    setQuery({ city, graph, loading, origin: current?.id, run: () => answerFor(city, current, q, map?.partial) });
    show(page);
  }

  function locate() {
    if (!city) return;
    const items = extractReferences(city, input, diff, root);
    ask("");
    reply(result(t.located(items.length, diff), items));
  }

  function pin(file: NodeRef) {
    if (!note.trim()) return;
    const updated = [{ id: file.id, path: file.path || file.name, text: note.trim() }, ...notes];
    sessionNotes.set(root, updated);
    updateNotes(updated);
    draft("");
  }

  return {
    question, ask, submit, answer, input, paste, diff, review, locate, note, draft, notes, pin,
    evidence, checking: !editing && checking, cancelNavigation,
    missing: () => reply(result(t.missing)),
  };
}

export type Investigation = ReturnType<typeof useInvestigation>;

export function FileList({ items, pick }: { items: Item[]; pick: (id: string) => void }) {
  const [limit, more] = useState(80);
  return (
    <>
      {items.slice(0, limit).map((b) => (
        <button
          className="bw-row"
          key={b.id + ":" + b.line + ":" + b.detail}
          title={b.path}
          onClick={() => {
            pick(b.id);
            if (b.line) void api.showCode(b.id, b.line);
          }}
        >
          <b>{b.detail || b.path.split("/").at(-1)}</b>
          <small>{t.location(b.path, b.line)}</small>
        </button>
      ))}
      {items.length > limit && <button onClick={() => more(limit + 80)}>{t.more(items.length - limit)}</button>}
    </>
  );
}

interface Props {
  page: "Learn" | "History" | "Notes" | "Share" | "Debug";
  state: Investigation;
  pick: (id: string) => void;
  path: Item[];
  file: NodeRef | null;
  inspect?: () => void;
}

function BlockProblems() {
  const { parseProblems } = useIndex();
  const { generation } = useChangedFiles();
  const [open, setOpen] = useState(false);
  const label = problemsLabel(parseProblems);
  if (!label) {
    // As in StatusRegion, a later error must not reopen a resolved list.
    if (open) setOpen(false);
    return null;
  }
  return (
    <>
      <button aria-expanded={open} onClick={() => setOpen(!open)}>{label}</button>
      {open && <ParseProblems count={parseProblems} generation={generation} onClose={() => setOpen(false)} />}
    </>
  );
}

export function InvestigationPanel({ page, state, pick, path, file, inspect }: Props) {
  const { notes, note, draft, pin, diff, review, input, paste, answer } = state;
  if (page === "Debug") return (
    <>
      <button aria-pressed={!diff} onClick={() => review(false)}>{t.stack}</button>
      <button aria-pressed={diff} onClick={() => review(true)}>{t.diff}</button>
      <p>{t.paste(diff)}</p>
      <textarea value={input} aria-label={t.evidence} onChange={(e) => paste(e.target.value)} />
      <button className="bw-primary" disabled={!input.trim()} onClick={state.locate}>{t.locate}</button>
      <BlockProblems />
    </>
  );
  if (page === "Notes") return (
    <>
      <p>{t.privateNote(file?.name)}</p>
      <textarea
        placeholder={t.leaveNote}
        aria-label={t.note}
        value={note}
        onChange={(e) => draft(e.target.value)}
      />
      <button disabled={!file || !note.trim()} onClick={() => file && pin(file)}>{t.pin}</button>
      {notes.map((n, i) => (
        <button key={i} className="bw-row" onClick={() => pick(n.id)}>
          {n.text}
          <small>{n.path}</small>
        </button>
      ))}
    </>
  );
  if (page === "Share") return <Share notes={notes} path={path} answer={state.evidence} />;
  return (
    <>
      <p>{t.local}</p>
      <p role="status">{answer.title}</p>
      <FileList items={answer.items} pick={pick} />
      {page === "History" && inspect && <button onClick={inspect}>{t.inspector}</button>}
    </>
  );
}

function Share({ notes, path, answer }: { notes: PinnedNote[]; path: Item[]; answer: Answer }) {
  const [status, report] = useState("");
  const hits = answer.items;
  async function exportBrief() {
    const rows = [
      ...notes.map((n) => [t.note, n.path, n.text]),
      ...path.map((n, i) => [t.dependency, n.path, String(i + 1)]),
      ...hits.map((h) => [t.result, t.location(h.path, h.line), h.detail || answer.title]),
    ];
    try {
      const saved = await api.exportList({ name: "atlas-investigation", columns: t.columns, rows }, "json");
      report(saved ? t.exported(saved.rows) : t.cancelled);
    } catch {
      report(t.exportFailed);
    }
  }
  return (
    <>
      <p>{t.share}</p>
      <p>{t.summary(path.length, hits.length, notes.length)}</p>
      <button className="bw-primary" onClick={exportBrief} disabled={!path.length && !hits.length && !notes.length}>
        {t.export}
      </button>
      <p role="status">{status}</p>
    </>
  );
}
