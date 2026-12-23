import React, { useMemo, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { isBusyStatus, statusLabel, useCockpitStore } from "../../store/useCockpitStore";
import { shortModelName } from "../../lib/names";
import { IconFolders, IconPlus, IconRefresh, IconSplit } from "../Icons";
import { BlockedSettings } from "../DiffViewer/BlockedSettings";
import { formatSenderBadge } from "../Sidebar/Sidebar";
import { onActivate } from "../../lib/keys";
import type { ChatRecord } from "../../types";

/** Not a name a folder can have */
const NO_FOLDER = "";

type ExplorerSelection =
  | { kind: "folder"; id: string }
  | { kind: "workspace"; path: string };

export const FoldersView: React.FC = () => {
  const {
    chats,
    models,
    customFolders,
    vscodeWorkspaces,
    openChat,
    startNewChat,
    pinToSplit,
    moveChatToFolder,
    addCustomFolder,
    addCustomWorkspacePath,
    refreshWorkspaces,
    openWorkspaceDiff,
    openInVscode,
    setComposerDraft,
  } = useCockpitStore(
    useShallow((s) => ({
      chats: s.chats,
      models: s.models,
      customFolders: s.customFolders,
      vscodeWorkspaces: s.vscodeWorkspaces,
      openChat: s.openChat,
      startNewChat: s.startNewChat,
      pinToSplit: s.pinToSplit,
      moveChatToFolder: s.moveChatToFolder,
      addCustomFolder: s.addCustomFolder,
      addCustomWorkspacePath: s.addCustomWorkspacePath,
      refreshWorkspaces: s.refreshWorkspaces,
      openWorkspaceDiff: s.openWorkspaceDiff,
      openInVscode: s.openInVscode,
      setComposerDraft: s.setComposerDraft,
    }))
  );

  const [selection, setSelection] = useState<ExplorerSelection>({
    kind: "folder",
    id: "all",
  });
  const [newFolderName, setNewFolderName] = useState("");
  const [newRepoPath, setNewRepoPath] = useState("");
  const [addingFolder, setAddingFolder] = useState(false);
  const [addingRepo, setAddingRepo] = useState(false);

  const folderOf = useMemo(() => {
    const known = new Set(customFolders.map((f) => f.id));
    return (c: ChatRecord) => (c.folder_id && known.has(c.folder_id) ? c.folder_id : NO_FOLDER);
  }, [customFolders]);

  const folderCounts = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const c of chats) counts[folderOf(c)] = (counts[folderOf(c)] ?? 0) + 1;
    return counts;
  }, [chats, folderOf]);

  const visibleChats = useMemo(() => {
    if (selection.kind !== "folder") return [];
    if (selection.id === "all") return chats;
    return chats.filter((c) => folderOf(c) === selection.id);
  }, [chats, folderOf, selection]);

  const folderRows = [
    { id: "all", name: "All chats", count: chats.length },
    ...customFolders.map((f) => ({ ...f, count: folderCounts[f.id] ?? 0 })),
    { id: NO_FOLDER, name: "No folder", count: folderCounts[NO_FOLDER] ?? 0 },
  ];

  const selectedWorkspace =
    selection.kind === "workspace"
      ? vscodeWorkspaces.find((w) => w.path === selection.path) ?? null
      : null;

  const selectedFolderName =
    selection.kind === "folder"
      ? (folderRows.find((f) => f.id === selection.id)?.name ?? selection.id)
      : "";

  return (
    <div className="folders-explorer">
      <aside className="fe-sidebar scroll-hidden">
        <div className="fe-section">
          <div className="section-header">
            <span className="section-label">Chat folders</span>
            <button
              type="button"
              className="icon-mini-btn"
              title="New folder"
              onClick={() => setAddingFolder((v) => !v)}
            >
              <IconPlus size={12} />
            </button>
          </div>

          {addingFolder && (
            <form
              className="fe-inline-form"
              onSubmit={(e) => {
                e.preventDefault();
                if (newFolderName.trim()) {
                  addCustomFolder(newFolderName);
                  setNewFolderName("");
                  setAddingFolder(false);
                }
              }}
            >
              <input
                type="text"
                className="fe-inline-input"
                placeholder="Folder name..."
                value={newFolderName}
                onChange={(e) => setNewFolderName(e.target.value)}
                autoFocus
              />
              <button type="submit" className="kbd-chip">
                Add
              </button>
            </form>
          )}

          <div className="fe-list">
            {folderRows.map((f) => (
              <button
                key={f.id}
                type="button"
                className={`fe-row ${selection.kind === "folder" && selection.id === f.id ? "active" : ""}`}
                onClick={() => setSelection({ kind: "folder", id: f.id })}
              >
                <IconFolders size={14} />
                <span className="fe-row-name">{f.name}</span>
                <span className="fe-row-count">{f.count}</span>
              </button>
            ))}
          </div>
        </div>

        <div className="fe-section">
          <div className="section-header">
            <span className="section-label">VS Code projects</span>
            <div style={{ display: "flex", gap: 2 }}>
              <button
                type="button"
                className="icon-mini-btn"
                title="Refresh git status"
                onClick={() => void refreshWorkspaces()}
              >
                <IconRefresh size={12} />
              </button>
              <button
                type="button"
                className="icon-mini-btn"
                title="Link local project folder"
                onClick={() => setAddingRepo((v) => !v)}
              >
                <IconPlus size={12} />
              </button>
            </div>
          </div>

          {addingRepo && (
            <form
              className="fe-inline-form"
              onSubmit={async (e) => {
                e.preventDefault();
                if (newRepoPath.trim()) {
                  await addCustomWorkspacePath(newRepoPath);
                  setNewRepoPath("");
                  setAddingRepo(false);
                }
              }}
            >
              <input
                type="text"
                className="fe-inline-input"
                placeholder="/Users/.../my-app"
                value={newRepoPath}
                onChange={(e) => setNewRepoPath(e.target.value)}
                autoFocus
              />
              <button type="submit" className="kbd-chip">
                Link
              </button>
            </form>
          )}

          <div className="fe-list">
            {vscodeWorkspaces.length === 0 ? (
              <div className="chat-empty-hint">
                <span>None found. Add a project folder with +.</span>
              </div>
            ) : (
              vscodeWorkspaces.map((ws) => (
                <button
                  key={ws.path}
                  type="button"
                  className={`fe-row workspace ${selection.kind === "workspace" && selection.path === ws.path ? "active" : ""}`}
                  onClick={() => setSelection({ kind: "workspace", path: ws.path })}
                >
                  <div style={{ flex: 1, minWidth: 0, textAlign: "left" }}>
                    <div className="fe-row-name">{ws.name}</div>
                    <div className="fe-row-sub">
                      {ws.is_git ? ws.branch : "folder"}
                      {ws.blocked && " · not compared"}
                      {ws.files_changed > 0 && (
                        <>
                          {" · "}
                          <span className="diff-stat-add">+{ws.total_additions}</span>{" "}
                          <span className="diff-stat-del">-{ws.total_deletions}</span>
                        </>
                      )}
                    </div>
                  </div>
                  {ws.files_changed > 0 && (
                    <span className="kbd-chip">{ws.files_changed}</span>
                  )}
                </button>
              ))
            )}
          </div>
        </div>
      </aside>

      <section className="fe-content scroll-hidden">
        {selection.kind === "folder" ? (
          <>
            <header className="fe-content-header">
              <div>
                <h1 className="fe-content-title">{selectedFolderName}</h1>
                <div className="fe-content-sub">
                  {visibleChats.length} {visibleChats.length === 1 ? "chat" : "chats"}
                </div>
              </div>
              <button
                type="button"
                className="primary-cta-btn"
                style={{ width: "auto", padding: "0 14px", height: 32 }}
                onClick={() =>
                  startNewChat(selection.id === "all" || !selection.id ? null : selection.id)
                }
              >
                <IconPlus size={14} />
                <span>New chat</span>
              </button>
            </header>

            {visibleChats.length === 0 ? (
              <div className="fe-empty-card">
                {selection.id === "all"
                  ? "No chats yet."
                  : selection.id
                    ? `No chats in ${selectedFolderName} yet. Start one here, or move one with the menu in its row.`
                    : "Every chat is in a folder."}
              </div>
            ) : (
              <div className="fe-thread-table">
                {visibleChats.map((c) => {
                  const telling = isBusyStatus(c.status) || !["idle", "completed"].includes(c.status);
                  const sender = formatSenderBadge(c.origin, c.sender_label);
                  return (
                    <div
                      key={c.id}
                      className="fe-thread-item"
                      role="button"
                      tabIndex={0}
                      onClick={() => void openChat(c.id)}
                      onKeyDown={onActivate(() => void openChat(c.id))}
                    >
                      <div className="fe-thread-main">
                        <div className="fe-thread-title">{c.title}</div>
                        <div className="fe-thread-meta">
                          <span className={`caller-tag ${sender.cls}`}>{sender.label}</span>
                          <span>·</span>
                          <span>
                            {models.find((m) => m.id === c.model_id)?.display_name ??
                              shortModelName(c.model_id)}
                          </span>
                          {telling && (
                            <span
                              className={`chat-row-state ${c.status === "failed" ? "failed" : isBusyStatus(c.status) ? "live" : ""}`}
                            >
                              · {statusLabel(c.status)}
                            </span>
                          )}
                        </div>
                      </div>

                      <div
                        className="fe-thread-controls"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <select
                          className="fe-folder-select"
                          value={folderOf(c)}
                          aria-label={`Folder of "${c.title}"`}
                          onChange={(e) =>
                            void moveChatToFolder(c.id, e.target.value || null)
                          }
                        >
                          <option value={NO_FOLDER}>No folder</option>
                          {customFolders.map((f) => (
                            <option key={f.id} value={f.id}>
                              {f.name}
                            </option>
                          ))}
                        </select>

                        <button
                          type="button"
                          className="pane-action-btn tactile-press"
                          title="Show beside the open chat"
                          onClick={() => void pinToSplit(c.id)}
                        >
                          <IconSplit size={12} />
                          <span>Beside</span>
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </>
        ) : selectedWorkspace ? (
          <>
            <header className="fe-content-header">
              <div>
                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <h1 className="fe-content-title">{selectedWorkspace.name}</h1>
                  <span className="kbd-chip">{selectedWorkspace.branch}</span>
                </div>
                <div
                  className="fe-content-sub"
                  style={{ fontFamily: "var(--font-mono)" }}
                >
                  {selectedWorkspace.path}
                </div>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button
                  type="button"
                  className="pane-action-btn tactile-press"
                  onClick={() => void openInVscode(selectedWorkspace.path)}
                >
                  Open in VS Code
                </button>
                <button
                  type="button"
                  className="primary-cta-btn"
                  style={{ width: "auto", padding: "0 14px", height: 32 }}
                  onClick={() => {
                    startNewChat("coding");
                    setComposerDraft(
                      `Inspect changes in ${selectedWorkspace.name} (${selectedWorkspace.path}): `
                    );
                  }}
                >
                  Chat about it
                </button>
              </div>
            </header>

            {selectedWorkspace.blocked ? (
              <BlockedSettings
                key={selectedWorkspace.path}
                repoPath={selectedWorkspace.path}
                settings={selectedWorkspace.blocked}
              />
            ) : (
              <div className="fe-ws-diff-banner">
                <div>
                  <div style={{ fontSize: 14, fontWeight: 600 }}>
                    {selectedWorkspace.files_changed > 0
                      ? `${selectedWorkspace.files_changed} ${selectedWorkspace.files_changed === 1 ? "file" : "files"} changed`
                      : selectedWorkspace.is_git
                        ? "Working tree clean"
                        : "Not a Git repository"}
                  </div>
                  <div style={{ fontSize: 12, color: "var(--ink-secondary)", marginTop: 3 }}>
                    {selectedWorkspace.files_changed > 0 ? (
                      <>
                        <span className="diff-stat-add">
                          +{selectedWorkspace.total_additions}
                        </span>{" "}
                        <span className="diff-stat-del">
                          -{selectedWorkspace.total_deletions}
                        </span>{" "}
                        not committed yet
                      </>
                    ) : (
                      "Changes to its files show up here, whoever made them."
                    )}
                  </div>
                </div>

                <button
                  type="button"
                  className="primary-cta-btn"
                  style={{ width: "auto", padding: "0 16px", height: 34 }}
                  onClick={() => void openWorkspaceDiff(selectedWorkspace.path)}
                >
                  Review changes
                </button>
              </div>
            )}
          </>
        ) : null}
      </section>
    </div>
  );
};
