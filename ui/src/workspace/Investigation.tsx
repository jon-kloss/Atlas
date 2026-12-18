import { useState } from "react";
import { api, type NodeRef } from "../api/client";
import { blocks as t } from "../strings/blocks";
import { answerFor, result, type Answer } from "./answers";
import { extractReferences, type Item } from "./evidence";
import type { Block, City } from "./geometry";
import { needsLinks, type Question, type Suggestion } from "./questions";
import { useQuery, type Query } from "./useQuery";
import { useChangedFiles, useIndex } from "../state/selectors";
import { ParseProblems } from "../regions/status/ParseProblems";
import { problemsLabel } from "../regions/status/status";

export type Page = keyof typeof t.pages;
type PinnedNote = Item & { text: string };
const sessionNotes = new Map<string, PinnedNote[]>();
const suggestions = Object.keys(t.suggestions) as Suggestion[];

export function useInvestigation(root: string, city: City | undefined, current: Block | undefined, show: (p: Page) => void) {
  const [question, ask] = useState("");
  const [query, setQuery] = useState<Query>();
  const [local, setLocal] = useState<Answer>(() => result(""));
  const { answer: remote } = useQuery(query, t.checking, t.unavailable);
  const answer = remote ?? local;
  const [input, paste] = useState("");
  const [diff, review] = useState(false);
  const [notes, updateNotes] = useState(() => sessionNotes.get(root) ?? []);
  const [note, draft] = useState("");

  function reply(value: Answer) {
    setQuery(undefined);
    setLocal(value);
    show("Ask");
  }

  function submit(q: Question, page: Page = "Ask") {
    if (q.action === "stack" || q.action === "diff") {
      review(q.action === "diff");
      paste("");
      return show("Debug");
    }
    if (q.action === "note") {
      draft(answer.title);
      return show("Notes");
    }
    if (!city) return reply(result(t.askHelp));
    const request = q.action === "search" ? q : { action: q.action };
    setQuery({ graph: needsLinks(request), run: () => answerFor(city, current, request) });
    show(page);
  }

  function locate() {
    if (!city) return;
    const items = extractReferences(city, input, diff, root);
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
    missing: () => reply(result(t.missing)),
  };
}

type Investigation = ReturnType<typeof useInvestigation>;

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
  page: "Ask" | "Learn" | "History" | "Notes" | "Share" | "Debug";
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
  if (page === "Share") return <Share notes={notes} path={path} answer={answer} />;
  return (
    <>
      <p>{t.local}</p>
      <p role="status">{answer.title}</p>
      <FileList items={answer.items} pick={pick} />
      {page === "Ask" && <h3>{t.explore}</h3>}
      {page === "Ask" && suggestions.map((action) => (
        <button
          key={action}
          onClick={() => {
            state.ask(t.suggestions[action]);
            state.submit({ action });
          }}
        >
          {t.suggestions[action]}
        </button>
      ))}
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
