import React, { useEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../../api";
import {
  CHAT_PAGE,
  isBusyStatus,
  mergeChats,
  statusLabel,
  useCockpitStore,
} from "../../store/useCockpitStore";
import { modelName } from "../../lib/names";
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
    chatAboutChanges,
    hasOlderChats,
    loadOlderChats,
    showToast,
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
      chatAboutChanges: s.chatAboutChanges,
      hasOlderChats: s.hasOlderChats,
      loadOlderChats: s.loadOlderChats,
      showToast: s.showToast,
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

  // The window only holds the latest chats, so the engine counts them and lists each folder
  const [counted, setCounted] = useState<[string | null, number][]>([]);
  const [fetched, setFetched] = useState<{ folder: string; chats: ChatRecord[] }>({
    folder: "all",
    chats: [],
  });
  const folder = selection.kind === "folder" ? selection.id : null;
  const known = useMemo(() => customFolders.map((f) => f.id), [customFolders]);
  // Changes when a chat comes, goes or moves, not with every word of an answer
  const places = useMemo(() => chats.map((c) => `${c.id}:${c.folder_id}`).join(), [chats]);
  const latest = useRef(0);

  /** `more` also gets the next page. Without it as much as is shown now, so nobody loses the place */
  const refresh = async (more = false) => {
    if (more && folder === "all") return loadOlderChats();
    const asked = ++latest.current;
    const wanted = (fetched.folder === folder ? fetched.chats.length : 0) + (more ? 1 : 0);
    try {
      const counts = await api.folderCounts();
      const found: ChatRecord[] = [];
      let hasNext = folder !== null && folder !== "all";
      while (hasNext) {
        const page = await api.listFolderChats(folder || null, known, found.length);
        found.push(...page);
        hasNext = page.length === CHAT_PAGE && found.length < wanted;
      }
      if (asked !== latest.current) return;
      setCounted(counts);
      setFetched({ folder: folder ?? "all", chats: found });
    } catch (err) {
      showToast(String(err));
    }
  };
  useEffect(() => {
    void refresh();
  }, [places, folder, known]);

  const folderCounts = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const [id, count] of counted) {
      const at = id && known.includes(id) ? id : NO_FOLDER;
      counts[at] = (counts[at] ?? 0) + count;
    }
    return counts;
  }, [counted, known]);

  const visibleChats = useMemo(() => {
    if (folder === null) return [];
    if (folder === "all") return chats;
    // What the window holds is newer than what was fetched, also where a chat has moved to
    const held = new Set(chats.map((c) => c.id));
    const older = fetched.folder === folder ? fetched.chats.filter((c) => !held.has(c.id)) : [];
    return mergeChats(
      chats.filter((c) => folderOf(c) === folder),
      older
    );
  }, [chats, folderOf, folder, fetched]);

  const total = Math.max(
    counted.reduce((sum, [, count]) => sum + count, 0),
    chats.length
  );
  const folderRows = [
    { id: "all", name: "All chats", count: total },
    ...customFolders.map((f) => ({ ...f, count: folderCounts[f.id] ?? 0 })),
    { id: NO_FOLDER, name: "No folder", count: folderCounts[NO_FOLDER] ?? 0 },
  ];

  const selectedWorkspace =
    selection.kind === "workspace"
      ? vscodeWorkspaces.find((w) => w.path === selection.path) ?? null
      : null;

  const selectedFolder = folderRows.find((f) => f.id === folder);
  const selectedFolderName = selectedFolder?.name ?? folder ?? "";
  const folderSize = Math.max(selectedFolder?.count ?? 0, visibleChats.length);
  const hasMore = folder === "all" ? hasOlderChats : folderSize > visibleChats.length;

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
                      {ws.failed && " · not compared"}
                      {ws.total_additions + ws.total_deletions > 0 && (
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
                  {folderSize.toLocaleString()} {folderSize === 1 ? "chat" : "chats"}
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

            {visibleChats.length === 0 && !hasMore ? (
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
                            {modelName(models, c.model_id)}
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
                            void moveChatToFolder(c.id, e.target.value || null).then(() => refresh())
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
                {hasMore && (
                  <button type="button" className="load-older-btn" onClick={() => void refresh(true)}>
                    Load older chats
                  </button>
                )}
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
                {selectedWorkspace.files_changed > 0 && !selectedWorkspace.blocked && (
                  <button
                    type="button"
                    className="primary-cta-btn"
                    style={{ width: "auto", padding: "0 14px", height: 32 }}
                    title="Starts a chat with these changes attached"
                    onClick={() =>
                      void chatAboutChanges(selectedWorkspace.path, selectedWorkspace.name)
                    }
                  >
                    Chat about it
                  </button>
                )}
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
                      : selectedWorkspace.failed
                        ? "Git couldn't compare this folder"
                        : selectedWorkspace.is_git
                        ? "Working tree clean"
                        : "Not a Git repository"}
                  </div>
                  <div style={{ fontSize: 12, color: "var(--ink-secondary)", marginTop: 3 }}>
                    {selectedWorkspace.files_changed > 0 ? (
                      <>
                        {selectedWorkspace.total_additions + selectedWorkspace.total_deletions > 0 && (
                          <>
                            <span className="diff-stat-add">
                              +{selectedWorkspace.total_additions}
                            </span>{" "}
                            <span className="diff-stat-del">
                              -{selectedWorkspace.total_deletions}
                            </span>{" "}
                          </>
                        )}
                        not committed yet
                      </>
                    ) : selectedWorkspace.failed ? (
                      "It took too long or had a problem. Review changes tries again."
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
