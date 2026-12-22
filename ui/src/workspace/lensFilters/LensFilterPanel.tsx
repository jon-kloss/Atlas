import { useLayoutEffect, useRef, useState } from "react";
import { LensesPanel } from "../../regions/rail/LensesPanel";
import { inspectorStrings } from "../../strings";
import { filterStrings as t } from "../../strings/lensFilters";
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
    <input type="checkbox" aria-label={group ? t.excludeGroup : t.excludeRule}
      checked={checked} onChange={e => change(e.target.checked)} />
    {t.exclude}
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
  return <div className="lf-condition" role="group" aria-label={t.rule}>
    <div className="lf-row">
      <select aria-label={t.measure} value={rule.measure} title={measures[rule.measure].label}
        onChange={e => edit({ ...newRule(e.target.value as Measure), not: rule.not })}>
        {Object.entries(measures).map(([id, field]) => <option key={id} value={id}>{field.label}</option>)}
      </select>
      <Exclude checked={rule.not} change={not => edit({ ...rule, not })} />
      <Remove label={t.removeRule} remove={remove} />
    </div>
    <div className="lf-row">
      {choices ? (
        <select aria-label={t.value} value={rule.value} onChange={e => onValue(e.target.value)}>
          {choices.map(v => <option key={v}>{v}</option>)}
        </select>
      ) : <>
        <select aria-label={t.comparison} value={rule.op}
          onChange={e => edit({ ...rule, op: e.target.value as Comparison })}>
          {Object.entries(comparisons(rule.measure)).map(([id, label]) =>
            <option key={id} value={id}>{label}</option>)}
        </select>
        <input aria-label={t.value} aria-invalid={invalid} maxLength={MAX_TEXT}
          placeholder={rule.measure === "path" ? t.pathExample : t.number}
          inputMode={rule.measure === "path" ? "text" : "decimal"}
          value={rule.value} onChange={e => onValue(e.target.value)} />
      </>}
    </div>
    {invalid && <small>{rule.measure === "path" ? t.pathHint : t.numberHint}</small>}
    {evidence && <small className="lf-evidence" data-match={evidence.match}>
      {evidence.match === null ? t.missing : t.evidence(evidence.match, evidence.value)}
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
  return <div className="lf-group" ref={list} role="group" aria-label={t.group}>
    <div className="lf-row lf-match">
      <select aria-label={t.match} value={group.match}
        onChange={e => change({ ...group, match: e.target.value === "all" ? "all" : "any" })}>
        <option value="all">{t.all}</option>
        <option value="any">{t.any}</option>
      </select>
      <Exclude group checked={group.not} change={not => change({ ...group, not })} />
      {remove && <Remove label={t.removeGroup} remove={remove} />}
    </div>
    {rules.map((item, i) => "rules" in item
      ? <RuleGroup key={i} filters={filters} group={item} depth={depth + 1}
          change={next => update(i, next)} remove={() => update(i)} />
      : <Condition key={i} filters={filters} rule={item}
          edit={next => update(i, next)} remove={() => update(i)} />)}
    {!rules.length && <p>{depth ? t.nestedHint : t.hint}</p>}
    <div className="lf-add">
      <button disabled={filters.count >= MAX_CLAUSES} onClick={() => add(newRule())}>{t.addRule}</button>
      {depth < MAX_DEPTH && <button disabled={filters.count + 2 > MAX_CLAUSES}
        onClick={() => add({ match: "any", not: false, rules: [newRule()] })}>{t.addGroup}</button>}
    </div>
  </div>;
}

function Summary({ filters: f }: { filters: LensFilters }) {
  const { matched, unknown, total, mapped, selected, failed } = f;
  const caption = !f.active ? t.incomplete : !matched ? t.checking : t.count(matched.size, mapped);
  return <section className="lf-summary">
    <div className="lf-row">
      <strong role="status">{caption}</strong>
      <button onClick={f.clear}>{t.clear}</button>
    </div>
    {f.active && <p>{f.summary}</p>}
    {f.sources.includes("churn") && <p>{t.churn}</p>}
    {f.partial && <p>{t.partial}</p>}
    {total !== undefined && total > mapped &&
      <p>{t.scope(mapped, total)}</p>}
    {!!failed?.length && <p role="alert">
      {t.loadFailed(failed.map(lens => inspectorStrings.lensName[lens]))}
      <button onClick={f.retry}>{t.retry}</button>
    </p>}
    {!!unknown && <p>{t.unknown(unknown)}</p>}
    {selected && matched && <p className="lf-file">
      {t.selected(matched.has(selected.id), selected.path)}
    </p>}
  </section>;
}

function SavedFilters({ filters: f }: { filters: LensFilters }) {
  const [confirm, ask] = useState(false);
  const toggle = useRef<HTMLButtonElement>(null);
  const changing = useRef(false);
  function request(next: boolean) {
    changing.current = true;
    ask(next);
  }
  useLayoutEffect(() => {
    // Prefer the non-destructive action on opening a confirmation.
    if (changing.current) toggle.current?.focus();
    changing.current = false;
  }, [confirm]);
  if (!f.saved) {
    return <div className="lf-save">
      <p role="alert">{t.readFailed}</p>
      {confirm ? <>
        <p>{t.resetQuestion}</p>
        <button onClick={f.resetSaved}>{t.removeAll}</button>
        <button ref={toggle} onClick={() => request(false)}>{t.cancel}</button>
      </> : <button ref={toggle} onClick={() => request(true)}>{t.reset}</button>}
      {f.message && <p role="status">{f.message}</p>}
    </div>;
  }
  const editingSaved = !!f.original && f.original === f.name.trim();
  return <div className="lf-save">
    <label htmlFor="lf-name">{t.name}</label>
    <div className="lf-row">
      <input id="lf-name" value={f.name} placeholder={t.nameExample} maxLength={MAX_NAME}
        onChange={e => f.rename(e.target.value)} />
      <button className="lf-save-action" onClick={f.save} disabled={!f.active || !f.name.trim()}>
        {editingSaved ? t.update : f.original ? t.saveNew : t.save}
      </button>
    </div>
    {f.message ? <p role="status">{f.message}</p> : <p>{t.local}</p>}
    {f.original && (confirm ? <>
      <p>{t.deleteQuestion(f.original)}</p>
      <button onClick={f.remove}>{t.delete}</button>
      <button ref={toggle} onClick={() => request(false)}>{t.cancel}</button>
    </> : <button ref={toggle} onClick={() => request(true)}>{t.deleteSaved}</button>)}
  </div>;
}

export function LensFilterPanel({ filters: f }: { filters: LensFilters }) {
  const [show, open] = useState(f.editing);
  const panel = useRef<HTMLDivElement>(null);
  const restore = useRef<string | null>(null);
  function focusAfter(selector: string, action: () => void) {
    return () => {
      restore.current = selector;
      action();
    };
  }
  useLayoutEffect(() => {
    if (!restore.current) return;
    const find = (s: string) => panel.current?.querySelector<HTMLElement>(s);
    (find(restore.current) ?? find(".lf-match select"))?.focus();
    restore.current = null;
  });
  const controls = {
    ...f,
    clear: focusAfter(".lf-add button", f.clear),
    save: focusAfter(".lf-save-action", f.save),
    remove: focusAfter("#lf-name", f.remove),
    resetSaved: focusAfter(".lf-match select", f.resetSaved),
    retry: focusAfter(".lf-match select", f.retry),
  };
  return <>
    <div className="lf-switch">
      <button aria-pressed={!show} onClick={() => open(false)}>{t.view}</button>
      <button aria-pressed={show} onClick={() => open(true)}>{t.filters}</button>
    </div>
    {!show ? <LensesPanel /> : <div ref={panel} className="lf-panel" id="tool-panel-lenses">
      {!!f.saved?.length && <select aria-label={t.saved} value={f.original} onChange={e => f.pick(e.target.value)}>
        <option value="">{t.saved}</option>
        {f.saved.map(item =>
          <option key={item.name} value={item.name} title={describe(item.group, f.windowLabel)}>{item.name}</option>)}
      </select>}
      {f.editing && <Summary filters={controls} />}
      <RuleGroup group={f.group} change={f.edit} filters={f} />
      {f.count >= MAX_CLAUSES && <p>{t.full}</p>}
      {(f.editing || f.original || !f.saved) && <SavedFilters key={f.original} filters={controls} />}
    </div>}
  </>;
}
