import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../api/client.ts";
import type { EditorOptions } from "../api/bindings.ts";
import { editorStrings as t } from "../strings.ts";
import { editorNotice } from "./openInEditor.ts";
import "./picker.css";

function message(error: unknown, fallback: string) {
  return (error as { error?: { message?: string } })?.error?.message ?? fallback;
}

export function EditorPicker() {
  const [options, setOptions] = useState<EditorOptions | null>(null);
  const [error, setError] = useState("");
  const [open, setOpen] = useState(false);
  const [revision, refresh] = useState(0);
  const [id, setId] = useState("");
  const [args, setArgs] = useState("");
  const [saving, setSaving] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const changed = () => refresh((n) => n + 1);
    window.addEventListener("atlas-editor-saved", changed);
    return () => window.removeEventListener("atlas-editor-saved", changed);
  }, []);

  useEffect(() => {
    let live = true;
    setError("");
    void (async () => {
      try {
        const result = await api.editorOptions();
        if (!live) return;
        setOptions(result);
        const first = result.choices.find((row) => row.detected);
        const selected = result.choices.find((row) => row.id === result.selected);
        setId((result.configured ? selected : first ?? selected)?.id ?? "browse");
        setArgs(result.arguments.join("\n") || "{path}:{line}:{column}");
      } catch (e) {
        if (live) setError(message(e, t.unavailable));
      }
    })();
    return () => { live = false; };
  }, [revision]);

  useEffect(() => {
    if (open) dialog.current?.showModal();
  }, [open]);

  const detected = options?.choices.filter((row) => row.detected) ?? [];
  const selected = options?.choices.find((row) => row.id === options.selected);
  const custom = id === "custom" || id === "browse";
  const save = async () => {
    setSaving(true);
    setError("");
    try {
      if (await api.setEditor(custom ? "custom" : id, custom ? args.split("\n") : [], id === "browse")) {
        window.dispatchEvent(new Event("atlas-editor-saved"));
        editorNotice.set(null);
        dialog.current?.close();
      }
    } catch (e) {
      setError(message(e, t.failedSave));
    } finally {
      setSaving(false);
    }
  };

  return (
    <>
      <button type="button" className="editor-choice" aria-haspopup="dialog" aria-label={t.settings}
        title={t.settings} onClick={() => {
          setOptions(null);
          setId("");
          refresh((n) => n + 1);
          setOpen(true);
        }}>
        {options?.configured && selected ? t.current(selected.name)
          : detected.length ? t.suggested(detected[0].name) : t.settings}
      </button>
      {open && (
        <dialog ref={dialog} className="editor-picker" data-panel aria-label={t.settings}
          onClose={() => setOpen(false)} onCancel={(e) => { if (saving) e.preventDefault(); }}>
          <h2>{t.settings}</h2>
          {options ? (
            <>
              {options.overridden && <p>{t.override}</p>}
              {!detected.length && <p>{t.none}</p>}
              <select aria-label={t.noticeLabel} value={id} onChange={(e) => setId(e.target.value)} disabled={saving}>
                {[true, false].map((found) => (
                  <optgroup key={String(found)} label={found ? t.detected : t.other}>
                    {options.choices.filter((row) => row.detected === found).map((row) => (
                      <option key={row.id} value={row.id}>{row.name}</option>
                    ))}
                  </optgroup>
                ))}
                <option value="browse">{t.custom}</option>
              </select>
              {custom && (
                <label>
                  {t.args}
                  <textarea rows={5} spellCheck={false} value={args} disabled={saving}
                    onChange={(e) => setArgs(e.target.value)} />
                  <small>{t.hint}</small>
                </label>
              )}
            </>
          ) : !error && <p role="status">{t.loading}</p>}
          {error && <p role="alert">{error}</p>}
          <div>
            <button type="button" disabled={saving} onClick={() => dialog.current?.close()}>{t.cancel}</button>
            <button type="button" disabled={!id || saving} onClick={() => void save()}>
              {id === "browse" ? t.choose : t.save}
            </button>
          </div>
        </dialog>
      )}
    </>
  );
}

// The blocks view has no native status region.
export function EditorWarning() {
  const warning = useSyncExternalStore(editorNotice.subscribe, editorNotice.get);
  if (!warning) return null;
  return (
    <div className="bw-error" role="alert">
      {warning}
      <EditorPicker />
      <button type="button" onClick={() => editorNotice.set(null)}>{t.dismiss}</button>
    </div>
  );
}
