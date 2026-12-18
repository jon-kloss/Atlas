import { useLayoutEffect, useRef, type RefObject } from "react";
import { blocks as t } from "../strings/blocks";
import { FileList, type Investigation } from "./Investigation";
import { parseQuestion, type Question, type Suggestion } from "./questions";

const suggestions = Object.keys(t.suggestions) as Suggestion[];

interface Props {
  expanded: boolean;
  trigger: RefObject<HTMLButtonElement | null>;
  toggle: () => void;
  state: Investigation;
  context?: string;
  pick: (id: string) => void;
  back?: () => void;
  backLabel: string;
}

export function AskAtlas({ expanded, trigger, toggle, state, context, pick, back, backLabel }: Props) {
  const { question, ask, submit, answer, checking } = state;
  const input = useRef<HTMLInputElement>(null);
  const results = useRef<HTMLDivElement>(null);
  const more = useRef<HTMLDetailsElement>(null);
  const primary: Suggestion[] = context
    ? ["explain", "dependants", "imports"]
    : ["start", "largest", "authentication"];

  function focusQuestion() {
    const field = input.current;
    if (!field) return;
    field.focus();
    field.setSelectionRange(field.value.length, field.value.length);
  }

  useLayoutEffect(() => {
    if (expanded) focusQuestion();
  }, [expanded]);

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
  function pickResult(id: string) {
    if (!choose) return pick(id);
    const file = answer.items.find((item) => item.id === id);
    if (file) run({ ...choose, target: file.path });
  }

  return (
    <>
      <button className="bw-ask-trigger" ref={trigger} aria-expanded={expanded}
        aria-controls={expanded ? "bw-ask" : undefined} onClick={toggle}>
        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor"
          strokeWidth="1.7" strokeLinejoin="round" strokeLinecap="round" aria-hidden="true">
          <path d="M3 20v-15a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H7zM8 8h8M8 12h5" />
        </svg>
        {t.ask}
      </button>
      {expanded && (
        <section id="bw-ask" className="bw-ask" aria-label={t.ask}>
          <div className="bw-ask-heading">
            <span>{t.askScope}</span>
            <button aria-label={t.askClose} onClick={toggle}>×</button>
          </div>
          <form onSubmit={(e) => {
            e.preventDefault();
            if (question.trim()) run(parseQuestion(question));
          }}>
            <input ref={input} aria-label={t.ask} placeholder={t.askHint} value={question}
              onChange={(e) => ask(e.target.value)} autoComplete="off" />
            <button disabled={!question.trim()} aria-label={t.submit}>
              <svg viewBox="0 0 20 20" width="18" height="18" fill="none" stroke="currentColor"
                strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M10 17V3m-6 6 6-6 6 6"/>
              </svg>
            </button>
          </form>
          <div className="bw-ask-context">
            <span title={context}>{context ? t.askSelection + " · " + context : t.askNoSelection}</span>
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
        </section>
      )}
    </>
  );
}
