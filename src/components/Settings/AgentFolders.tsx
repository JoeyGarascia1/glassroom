import React, { useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../../api";
import { clock } from "../../lib/time";
import { useCockpitStore } from "../../store/useCockpitStore";

/** The folders whose files agents may hand to a local model by path. Nothing is shared until the
 *  user adds it here. */
export const AgentFolders: React.FC = () => {
  const { folders, projects, refusal, updateConfig } = useCockpitStore(
    useShallow((s) => ({
      folders: s.config?.agent_folders ?? [],
      projects: s.vscodeWorkspaces,
      refusal: s.agentCalls.last_refusal,
      updateConfig: s.updateConfig,
    }))
  );
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);

  const add = async (path: string) => {
    if (!path.trim()) return;
    try {
      const real = await api.checkSharedFolder(path);
      setError(null);
      setDraft("");
      await updateConfig((now) => ({
        agent_folders: now.agent_folders.includes(real)
          ? now.agent_folders
          : [...now.agent_folders, real],
      }));
    } catch (err) {
      setError(String(err));
    }
  };
  const remove = (path: string) =>
    void updateConfig((now) => ({ agent_folders: now.agent_folders.filter((f) => f !== path) }));

  const covered = (path: string) => folders.some((f) => path === f || path.startsWith(`${f}/`));
  const wanted = refusal?.folder && !covered(refusal.folder) ? refusal.folder : null;
  const suggestions = projects.filter((p) => !covered(p.path)).slice(0, 8);

  return (
    <div className="stage-glass-card">
      <div className="stage-card-title">Files for Agents</div>
      <div className="setting-hint">
        Agents can hand files in these folders to a local model without reading them first, which
        saves their tokens. The agent only gets the model&apos;s answer. Files named like keys or
        passwords, such as .env, are never read, but a password inside an ordinary file is.
      </div>
      {folders.length === 0 && <div className="setting-hint">No folder is shared.</div>}
      {folders.map((path) => (
        <div key={path} className="setting-row">
          <span className="setting-text">
            <span className="setting-label shared-folder">{path}</span>
          </span>
          <button
            type="button"
            className="kbd-chip"
            aria-label={`Stop sharing ${path}`}
            onClick={() => remove(path)}
          >
            Remove
          </button>
        </div>
      ))}
      {refusal && wanted && (
        <div className="setting-row">
          <span className="setting-text">
            <span className="setting-label shared-folder">{wanted}</span>
            <span className="setting-hint">
              {refusal.who} was refused a file in it: {clock(refusal.at)}.
            </span>
          </span>
          <button
            type="button"
            className="kbd-chip"
            aria-label={`Share ${wanted}`}
            onClick={() => void add(wanted)}
          >
            Share
          </button>
        </div>
      )}
      <form
        className="shared-folder-add"
        onSubmit={(e) => {
          e.preventDefault();
          void add(draft);
        }}
      >
        <input
          className="setting-input"
          value={draft}
          placeholder="~/Desktop/project"
          aria-label="Folder to share with agents"
          onChange={(e) => {
            setDraft(e.target.value);
            setError(null);
          }}
        />
        <button type="submit" className="kbd-chip" disabled={!draft.trim()}>
          Share
        </button>
      </form>
      {error && (
        <span className="setting-hint error" role="alert">
          {error}
        </span>
      )}
      {suggestions.length > 0 && (
        <div className="setting-actions">
          {suggestions.map((p) => (
            <button
              key={p.path}
              type="button"
              className="kbd-chip"
              title={`Share ${p.path}`}
              onClick={() => void add(p.path)}
            >
              + {p.name}
            </button>
          ))}
        </div>
      )}
    </div>
  );
};
