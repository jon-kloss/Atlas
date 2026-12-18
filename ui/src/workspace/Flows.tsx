import { useEffect, useEffectEvent, useRef, useState } from "react";
import { api } from "../api/client";
import { ExportButton } from "../components/ExportButton";
import { pathTable } from "../tools/path";
import { blocks as t } from "../strings/blocks";
import type { Item } from "./evidence";
import { flowAnswer, pageSize } from "./flow";
import { matches, type City } from "./geometry";
import { useQuery, type Query } from "./useQuery";

const empty: Item[] = [];

// Keep the trace across panel changes for Resume and Share. Only a freshly
// submitted, still-visible trace may move the selection to its first stop.
export function useFlow(city: City | undefined, open: boolean, select: (id: string) => void) {
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [query, setQuery] = useState<Query>();
  const [invalid, setInvalid] = useState(false);
  const [step, jump] = useState(0);
  const [playing, play] = useState(false);
  const pending = useRef(false);
  const prior = useRef<Item[]>(empty);
  const { answer, settled } = useQuery(query, t.checkingPath, t.failedPath);
  const path = answer?.items ?? empty;
  const pick = useEffectEvent(select);

  useEffect(() => {
    if (!open) pending.current = false;
    if (!open || !settled) play(false);
    if (!settled) return;
    const old = prior.current;
    if (old.length !== path.length || old.some((item, i) => item.id !== path[i].id)) {
      play(false);
      jump(0);
    }
    prior.current = path;
    if (pending.current && path.length) pick(path[0].id);
    pending.current = false;
  }, [path, open, settled]);

  useEffect(() => {
    if (!playing || !open || !settled) return;
    if (step >= path.length - 1) return play(false);
    const timer = setTimeout(() => {
      jump(step + 1);
      pick(path[step + 1].id);
    }, 3000);
    return () => clearTimeout(timer);
  }, [playing, open, settled, step, path]);

  function reset() {
    pending.current = false;
    play(false);
    jump(0);
    setQuery(undefined);
    setInvalid(false);
  }

  function trace() {
    reset();
    const a = city?.blocks.find((b) => b.path === from);
    const b = city?.blocks.find((b) => b.path === to);
    if (!a || !b || a.id === b.id) return setInvalid(true);
    pending.current = true;
    setQuery({
      graph: true,
      run: async () => flowAnswer(await api.getPathsBetween(a.id, b.id, 1, false)),
    });
  }

  function visit(index: number) {
    play(false);
    jump(index);
    select(path[index].id);
  }

  return {
    path, from, to, step, playing, trace, visit,
    message: invalid ? t.needTwo : answer?.title,
    source(value: string) { setFrom(value); reset(); },
    target(value: string) { setTo(value); reset(); },
    toggle() {
      if (!playing && step === path.length - 1) visit(0);
      play(!playing);
    },
  };
}

interface FlowProps {
  flow: ReturnType<typeof useFlow>;
  city?: City;
  selected?: string;
}

export function Flows({ flow, city, selected }: FlowProps) {
  const { path, step, playing, visit } = flow;
  const offset = Math.floor(step / pageSize) * pageSize;
  function slot(id: string, value: string, set: (s: string) => void, label: string, useSelection: string) {
    return (
      <>
        <datalist id={id}>
          {city && matches(city.blocks, value).slice(0, 100).map((b) => <option key={b.id} value={b.path} />)}
        </datalist>
        <label>
          {label}
          <input list={id} value={value} onChange={(e) => set(e.target.value)} />
        </label>
        {selected && <button onClick={() => set(selected)}>{useSelection}</button>}
      </>
    );
  }
  return (
    <>
      <p>{t.trace}</p>
      {slot("block-from", flow.from, flow.source, t.from, t.start)}
      {slot("block-to", flow.to, flow.target, t.to, t.end)}
      <button className="bw-primary" onClick={flow.trace}>{t.tracePath}</button>
      <p role="status">{flow.message}</p>
      {path.length > 0 && <ExportButton table={() => pathTable(path)} />}
      {path.length > pageSize && (
        <div className="bw-steps">
          <button disabled={!offset} onClick={() => visit(offset - pageSize)}>{t.previous}</button>
          <button disabled={offset + pageSize >= path.length} onClick={() => visit(offset + pageSize)}>{t.next}</button>
        </div>
      )}
      {path.slice(offset, offset + pageSize).map((b, i) => (
        <button
          className="bw-row"
          key={offset + i}
          aria-pressed={step === offset + i}
          onClick={() => visit(offset + i)}
        >
          {offset + i + 1}　{b.path}
        </button>
      ))}
      {path.length > 0 && (
        <button className="bw-primary" onClick={flow.toggle}>
          {playing ? t.pause : step > 0 && step < path.length - 1 ? t.resume : t.play}
        </button>
      )}
    </>
  );
}
