import { useLayoutEffect, useRef, useState } from "react";
import { LensesPanel } from "../../regions/rail/LensesPanel";
import { inspectorStrings } from "../../strings";
import { MAX_NAME } from "./saved";
import {
  comparisons, describe, evaluate, measures, newRule, reading, validValue,
  MAX_CLAUSES, MAX_DEPTH, MAX_TEXT,
  type Clause, type Comparison, type Group, type Measure, type Rule,
} from "./rules";
import type { LensFilters } from "./useLensFilters";
import "./filters.css";

function Exclude({ group, checked, change }: {
  group?: boolean; checked: boolean; change: (not: boolean) => void;
}) {
  return <label className="lf-exclude">
    <input type="checkbox" aria-label={group ? "Exclude group" : "Exclude rule"}
      checked={checked} onChange={e => change(e.target.checked)} />
    Exclude
  </label>;
}

function Remove({ label, remove }: { label: string; remove: () => void }) {
  return <button className="lf-remove" aria-label={label} title={label} onClick={remove}>
    <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
      <path d="M4 4l8 8m0-8-8 8" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  </button>;
}

function Condition({ rule, edit, remove, filters }: {
  rule: Rule; edit: (r: Rule) => void; remove: () => void; filters: LensFilters;
}) {
  const { choices } = measures[rule.measure];
  const invalid = !validValue(rule);
  const onValue = (value: string) => edit({ ...rule, value });
  const file = filters.selected;
  const facts = filters.facts;
  const evidence = file && facts && !invalid ? {
    value: reading(rule, file, facts), match: evaluate(rule, file, facts),
  } : undefined;
  return <div className="lf-condition" role="group" aria-label="Rule">
    <div className="lf-row">
      <select aria-label="Measure" value={rule.measure} title={measures[rule.measure].label}
        onChange={e => edit({ ...newRule(e.target.value as Measure), not: rule.not })}>
        {Object.entries(measures).map(([id, field]) => <option key={id} value={id}>{field.label}</option>)}
      </select>
      <Exclude checked={rule.not} change={not => edit({ ...rule, not })} />
      <Remove label="Remove rule" remove={remove} />
    </div>
    <div className="lf-row">
      {choices ? (
        <select aria-label="Value" value={rule.value} onChange={e => onValue(e.target.value)}>
          {choices.map(v => <option key={v}>{v}</option>)}
        </select>
      ) : <>
        <select aria-label="Comparison" value={rule.op}
          onChange={e => edit({ ...rule, op: e.target.value as Comparison })}>
          {Object.entries(comparisons(rule.measure)).map(([id, label]) =>
            <option key={id} value={id}>{label}</option>)}
        </select>
        <input aria-label="Value" aria-invalid={invalid} maxLength={MAX_TEXT}
          placeholder={rule.measure === "path" ? "e.g. tests/" : "Number"}
          inputMode={rule.measure === "path" ? "text" : "decimal"}
          value={rule.value} onChange={e => onValue(e.target.value)} />
      </>}
    </div>
    {invalid && <small>{rule.measure === "path" ? "Enter a case-sensitive path or fragment." : "Enter a number."}</small>}
    {evidence && <small className="lf-evidence" data-match={evidence.match}>
      {evidence.match === null ? "No data for this file" :
        (evidence.match ? "Pass" : "Fail") + " · " + evidence.value}
    </small>}
  </div>;
}

function RuleGroup({ filters, group, depth = 0, change, remove }: {
  filters: LensFilters;
  group: Group;
  depth?: number;
  change: (g: Group) => void;
  remove?: () => void;
}) {
  const { rules } = group;
  const list = useRef<HTMLDivElement>(null);
  const focus = useRef<number | null>(null);
  useLayoutEffect(() => {
    if (focus.current === null) return;
    const target = list.current?.children[focus.current]?.querySelector("select")
      ?? list.current?.querySelector<HTMLButtonElement>(":scope > .lf-add button");
    target?.focus();
    focus.current = null;
  }, [rules]);
  function add(item: Clause) {
    focus.current = rules.length + 1;
    change({ ...group, rules: [...rules, item] });
  }
  function update(index: number, next?: Clause) {
    const copy = rules.slice();
    if (next) copy[index] = next;
    else {
      copy.splice(index, 1);
      focus.current = index + 1;
    }
    change({ ...group, rules: copy });
  }
  return <div className="lf-group" ref={list} role="group" aria-label="Rule group">
    <div className="lf-row lf-match">
      <select aria-label="Match rules" value={group.match}
        onChange={e => change({ ...group, match: e.target.value === "all" ? "all" : "any" })}>
        <option value="all">Match all (AND)</option>
        <option value="any">Match any (OR)</option>
      </select>
      <Exclude group checked={group.not} change={not => change({ ...group, not })} />
      {remove && <Remove label="Remove group" remove={remove} />}
    </div>
    {rules.map((item, i) => "rules" in item
      ? <RuleGroup key={i} filters={filters} group={item} depth={depth + 1}
          change={next => update(i, next)} remove={() => update(i)} />
      : <Condition key={i} filters={filters} rule={item}
          edit={next => update(i, next)} remove={() => update(i)} />)}
    {!rules.length && <p>{depth ? "Add a rule or remove this group." :
      "Choose a measure from any lens. Exclude reverses a rule or a whole group (NOT)."}</p>}
    <div className="lf-add">
      <button disabled={filters.count >= MAX_CLAUSES} onClick={() => add(newRule())}>Add rule</button>
      {depth < MAX_DEPTH && <button disabled={filters.count + 2 > MAX_CLAUSES}
        onClick={() => add({ match: "any", not: false, rules: [newRule()] })}>Add group</button>}
    </div>
  </div>;
}

function Summary({ filters: f }: { filters: LensFilters }) {
  const { matched, unknown, total, mapped, selected, failed } = f;
  const caption = !f.active ? "Complete every rule to filter the map." :
    !matched ? "Checking files…" :
    matched.size === 0 ? "No matching files" :
      matched.size.toLocaleString() + " of " + mapped.toLocaleString() + " mapped files";
  return <section className="lf-summary">
    <div className="lf-row">
      <strong role="status">{caption}</strong>
      <button onClick={f.clear}>Clear filter</button>
    </div>
    {f.active && <p>{f.summary}</p>}
    {f.sources.includes("churn") && <p>Churn follows the current map time window.</p>}
    {f.partial && <p>Only available Git history is included.</p>}
    {total !== undefined && total > mapped &&
      <p>Only {mapped.toLocaleString()} of {total.toLocaleString()} repository files are mapped.</p>}
    {!!failed?.length && <p role="alert">
      Could not load {failed.map(lens => inspectorStrings.lensName[lens]).join(", ")}.
      <button onClick={f.retry}>Retry</button>
    </p>}
    {!!unknown && <p>Insufficient data for {unknown.toLocaleString()} {unknown === 1 ? "file" : "files"}.
      Missing values stay unknown even when excluded.</p>}
    {selected && matched && <p className="lf-file">
      {matched.has(selected.id) ? "Matches" : "Outside filter"} · {selected.path}
    </p>}
  </section>;
}

function SavedFilters({ filters: f }: { filters: LensFilters }) {
  const [confirm, ask] = useState(false);
  if (!f.saved) {
    return <div className="lf-save">
      <p role="alert">Local filters could not be read. You can still filter the map.</p>
      {confirm ? <>
        <p>Remove all saved filters for this repository?</p>
        <button onClick={f.resetSaved}>Remove all</button>
        <button onClick={() => ask(false)}>Cancel</button>
      </> : <button onClick={() => ask(true)}>Reset saved filters</button>}
      {f.message && <p role="status">{f.message}</p>}
    </div>;
  }
  const editingSaved = !!f.original && f.original === f.name.trim();
  return <div className="lf-save">
    <label htmlFor="lf-name">Filter name</label>
    <div className="lf-row">
      <input id="lf-name" value={f.name} placeholder="e.g. Busy services" maxLength={MAX_NAME}
        onChange={e => f.rename(e.target.value)} />
      <button className="lf-save-action" onClick={f.save} disabled={!f.active || !f.name.trim()}>
        {editingSaved ? "Update filter" : f.original ? "Save as new" : "Save filter"}
      </button>
    </div>
    {f.message ? <p role="status">{f.message}</p> : <p>Saved on this device for this repository.</p>}
    {f.original && (confirm ? <>
      <p>Delete “{f.original}” from saved filters?</p>
      <button onClick={f.remove}>Delete</button>
      <button onClick={() => ask(false)}>Cancel</button>
    </> : <button onClick={() => ask(true)}>Delete saved filter</button>)}
  </div>;
}

export function LensFilterPanel({ filters: f }: { filters: LensFilters }) {
  const [show, open] = useState(f.editing);
  return <>
    <div className="lf-switch">
      <button aria-pressed={!show} onClick={() => open(false)}>View lens</button>
      <button aria-pressed={show} onClick={() => open(true)}>Filters</button>
    </div>
    {!show ? <LensesPanel /> : <div className="lf-panel" id="tool-panel-lenses">
      {!!f.saved?.length && <select aria-label="Saved filters" value={f.original} onChange={e => f.pick(e.target.value)}>
        <option value="">Saved filters</option>
        {f.saved.map(item =>
          <option key={item.name} value={item.name} title={describe(item.group, f.windowLabel)}>{item.name}</option>)}
      </select>}
      {f.editing && <Summary filters={f} />}
      <RuleGroup group={f.group} change={f.edit} filters={f} />
      {f.count >= MAX_CLAUSES && <p>Remove a rule or group to add another.</p>}
      {(f.editing || f.original || !f.saved) && <SavedFilters key={f.original} filters={f} />}
    </div>}
  </>;
}
