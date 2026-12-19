import { useLayoutEffect, useRef, type KeyboardEvent } from "react";
import { blocks as t } from "../strings/blocks";
import { FileList, type Investigation } from "./Investigation";
import { parseQuestion, type Question, type Suggestion } from "./questions";

export const askShortcut = t.askShortcut(/Mac|iPhone|iPad/.test(navigator.platform));

function submitOnEnter(e: KeyboardEvent<HTMLTextAreaElement>) {
  if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing) return;
  e.preventDefault();
  e.currentTarget.form?.requestSubmit();
}

function Send({ question }: { question: string }) {
  return (
    <button disabled={!question.trim()} aria-label={t.submit}>
      <svg viewBox="0 0 20 20" width="18" height="18" fill="none" stroke="currentColor"
        strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M10 17V3m-6 6 6-6 6 6"/>
      </svg>
    </button>
  );
}

function focusField(field: HTMLTextAreaElement | null) {
  if (!field) return;
  field.focus();
  field.setSelectionRange(field.value.length, field.value.length);
}

// Measure the wrapped text with the old height and scrollbar removed so
// deletion shrinks the field too. CSS limits very long drafts to the viewport.
function fitDraft(field: HTMLTextAreaElement) {
  const scroll = field.scrollTop;
  field.style.overflowY = "hidden";
  field.style.height = "0px";
  field.style.height = field.scrollHeight + "px";
  field.style.overflowY = "";
  field.scrollTop = field.selectionStart === field.value.length ? field.scrollHeight : scroll;
}

function useDraftField(value: string) {
  const input = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    if (input.current) fitDraft(input.current);
  }, [value]);
  useLayoutEffect(() => {
    const field = input.current;
    if (!field) return;
    focusField(field);
    // Ignore our own height writes. Defer width-driven reflow until after
    // ResizeObserver delivery so a pane resize cannot cause an observer loop.
    let width = field.offsetWidth;
    let frame = 0;
    const observer = new ResizeObserver(() => {
      if (width === field.offsetWidth) return;
      width = field.offsetWidth;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => fitDraft(field));
    });
    observer.observe(field);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, []);
  return input;
}

export function HeaderAsk({ state, cancel, close }: {
  state: Investigation;
  cancel: () => void;
  close: () => void;
}) {
  const input = useDraftField(state.question);
  return (
    <form className="bw-header-ask"
      onSubmit={(e) => {
        e.preventDefault();
        if (!state.question.trim()) return;
        close();
        state.submit(parseQuestion(state.question));
      }}
      onKeyDown={(e) => {
        if (e.key !== "Escape" || e.nativeEvent.isComposing) return;
        e.preventDefault();
        e.stopPropagation();
        cancel();
      }}
      onMouseDown={(e) => {
        // WebKit can blur the input without focusing the button before click.
        if (e.target instanceof Element && e.target.closest("button")) e.preventDefault();
      }}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) close();
      }}>
      <b>{t.ask}</b>
      <textarea ref={input} rows={1} aria-label={t.ask} placeholder={t.askHint} onKeyDown={submitOnEnter}
        autoComplete="off" value={state.question} onChange={(e) => state.ask(e.target.value)} />
      <button type="button" aria-label={t.exitAsk} onClick={cancel}>{t.esc}</button>
      <Send question={state.question} />
    </form>
  );
}

const suggestions = Object.keys(t.suggestions) as Suggestion[];

interface Props {
  state: Investigation;
  context?: string;
  pick: (id: string) => void;
  back?: () => void;
  backLabel: string;
}

export function AskAtlas({ state, context, pick, back, backLabel }: Props) {
  const { question, ask, submit, answer, checking } = state;
  const input = useDraftField(question);
  const results = useRef<HTMLDivElement>(null);
  const more = useRef<HTMLDetailsElement>(null);
  const primary: Suggestion[] = context
    ? ["explain", "dependants", "imports"]
    : ["start", "largest", "authentication"];

  function focusQuestion() {
    focusField(input.current);
  }

  function run(q: Question) {
    if (more.current) more.current.open = false;
    if (results.current) results.current.scrollTop = 0;
    focusQuestion();
    submit(q);
  }

  function suggest(action: Suggestion) {
    return (
      <button key={action} onClick={() => {
        ask(t.suggestions[action]);
        run({ action });
      }}>
        {t.suggestions[action]}
      </button>
    );
  }

  const { choose } = answer;
  const split = (context?.lastIndexOf("/") ?? -1) + 1;
  function pickResult(id: string) {
    if (!choose) return pick(id);
    const file = answer.items.find((item) => item.id === id);
    if (file) run({ ...choose, target: file.path });
  }

  return (
    <div className="bw-ask">
      <div className="bw-ask-heading">{t.askScope}<kbd title={t.headerAsk}>{askShortcut}</kbd></div>
      <form onSubmit={(e) => {
        e.preventDefault();
        if (question.trim()) run(parseQuestion(question));
      }}>
        <textarea ref={input} rows={2} aria-label={t.ask} placeholder={t.askHint} value={question}
          onChange={(e) => ask(e.target.value)} autoComplete="off"
          onKeyDown={submitOnEnter} />
        <Send question={question} />
      </form>
      <div className="bw-ask-context">
        {context ? (
          <div title={context}>
            <span>{t.askSelection} · {context.slice(0, split)}</span><b>{context.slice(split)}</b>
          </div>
        ) : <span>{t.askNoSelection}</span>}
        {back && <button onClick={() => {
          focusQuestion();
          back();
        }}>{backLabel}</button>}
      </div>
      <div className="bw-ask-body" ref={results}>
        <div role="status" className={checking ? "bw-checking" : undefined}>
          {answer.activity && <span className="bw-activity">{answer.activity}</span>}
          {answer.title}
        </div>
        <FileList key={answer.title} items={answer.items} pick={pickResult} />
        {!answer.title && <p>{t.askSuggestions}</p>}
        {!answer.title && primary.map(suggest)}
        <details ref={more}>
          <summary>{answer.title ? t.askSuggestions : t.askMore}</summary>
          {suggestions.filter((s) => answer.title || !primary.includes(s)).map(suggest)}
        </details>
      </div>
    </div>
  );
}
