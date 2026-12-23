import React, { useEffect, useState } from "react";
import type { DownloadState } from "../../types";

export const Toggle: React.FC<{
  label: string;
  hint?: string;
  on: boolean;
  onChange: (on: boolean) => void;
}> = ({ label, hint, on, onChange }) => (
  <div className="setting-row">
    <div className="setting-text">
      <span className="setting-label">{label}</span>
      {hint && <span className="setting-hint">{hint}</span>}
    </div>
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      className={`pill-toggle ${on ? "on" : ""}`}
      onClick={() => onChange(!on)}
    />
  </div>
);

/** A file to download once: a button, then progress, then "Installed". */
export const DownloadField: React.FC<{
  label: string;
  hint: string;
  installed: boolean;
  state: DownloadState | undefined;
  onDownload: () => void;
}> = ({ label, hint, installed, state, onDownload }) => {
  const busy = state?.status === "downloading" || state?.status === "paused";
  const pct =
    state && state.total_bytes > 0
      ? Math.round((state.downloaded_bytes / state.total_bytes) * 100)
      : null;
  return (
    <div className="setting-row">
      <span className="setting-text">
        <span className="setting-label">{label}</span>
        <span className="setting-hint">{hint}</span>
      </span>
      {installed ? (
        <span className="setting-hint">Installed</span>
      ) : (
        <button type="button" className="kbd-chip" disabled={busy} onClick={onDownload}>
          {busy ? (pct === null ? "Downloading..." : `Downloading ${pct}%`) : "Download"}
        </button>
      )}
    </div>
  );
};

/** Saves on Enter or when leaving the field; an invalid or refused number goes back. */
export const NumberField: React.FC<{
  label: string;
  hint?: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  unit?: string;
  /** Resolves to false when saving failed */
  onCommit: (value: number) => Promise<boolean>;
}> = ({ label, hint, value, min, max, step = 1, unit, onCommit }) => {
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);

  const commit = async () => {
    const n = Number(draft);
    if (draft.trim() === "" || !Number.isFinite(n)) {
      setDraft(String(value));
      return;
    }
    const next = Math.min(max, Math.max(min, step >= 1 ? Math.round(n) : n));
    setDraft(String(next));
    if (next !== value && !(await onCommit(next))) setDraft(String(value));
  };

  return (
    <label className="setting-row">
      <span className="setting-text">
        <span className="setting-label">{label}</span>
        {hint && <span className="setting-hint">{hint}</span>}
      </span>
      <span className="setting-number">
        <input
          type="number"
          className="setting-input"
          min={min}
          max={max}
          step={step}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => void commit()}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
          }}
        />
        {unit && <span className="setting-hint">{unit}</span>}
      </span>
    </label>
  );
};

/** A system-wide shortcut, saved when the field is left. */
export const ShortcutField: React.FC<{
  label: string;
  hint: string;
  placeholder: string;
  error: string | null | undefined;
  value: string;
  onSave: (value: string) => Promise<boolean>;
}> = ({ label, hint, placeholder, error, value, onSave }) => {
  const [draft, setDraft] = useState(value);
  const save = async () => {
    const wanted = draft.trim();
    if (wanted !== value && !(await onSave(wanted))) setDraft(value);
  };
  return (
    <label className="setting-row stacked">
      <span className="setting-text">
        <span className="setting-label">{label}</span>
        <span className={`setting-hint ${error ? "error" : ""}`}>{error ?? hint}</span>
      </span>
      <input
        className="setting-input"
        value={draft}
        placeholder={placeholder}
        spellCheck={false}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => void save()}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
        }}
      />
    </label>
  );
};
