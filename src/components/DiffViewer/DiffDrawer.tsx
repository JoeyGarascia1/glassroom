import React, { useEffect, useState } from "react";
import { useGlassGlare } from "../../hooks/useGlassGlare";
import { usePanelFocus } from "../../hooks/usePanelFocus";
import { useCockpitStore } from "../../store/useCockpitStore";
import { IconClose, IconRefresh } from "../Icons";
import { BlockedSettings } from "./BlockedSettings";

export const DiffDrawer: React.FC = () => {
  const diff = useCockpitStore((s) => s.activeDiffReview);
  const openDiffReview = useCockpitStore((s) => s.openDiffReview);
  const openWorkspaceDiff = useCockpitStore((s) => s.openWorkspaceDiff);
  const openInVscode = useCockpitStore((s) => s.openInVscode);

  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const glare = useGlassGlare();
  const panel = usePanelFocus(diff !== null);

  useEffect(() => {
    if (diff?.files.length) {
      setSelectedPath(diff.files[0].path);
    } else {
      setSelectedPath(null);
    }
  }, [diff?.repo_path, diff?.files.length]);

  if (!diff) return null;

  const activeFile =
    diff.files.find((f) => f.path === selectedPath) ?? diff.files[0] ?? null;

  return (
    <>
      <div
        className="inspector-backdrop"
        onClick={() => openDiffReview(null)}
        aria-hidden="true"
      />
      <aside
        ref={panel}
        tabIndex={-1}
        className="diff-drawer liquid-glass"
        onMouseMove={glare.onMouseMove}
        onMouseLeave={glare.onMouseLeave}
        aria-label="Workspace Diff Review"
      >
        <header className="diff-drawer-header">
          <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 0 }}>
            <div>
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                <h2 style={{ fontSize: 15, fontWeight: 600 }}>
                  {diff.repo_name}
                </h2>
                <span className="kbd-chip">{diff.branch}</span>
                {diff.is_simulated && <span className="kbd-chip">Mock Diff</span>}
              </div>
              <div
                style={{
                  fontSize: 11,
                  color: "var(--ink-muted)",
                  fontFamily: "var(--font-mono)",
                  marginTop: 2,
                }}
              >
                {diff.files_changed} {diff.files_changed === 1 ? "file" : "files"} changed ·{" "}
                <span className="diff-stat-add">+{diff.total_additions}</span>{" "}
                <span className="diff-stat-del">-{diff.total_deletions}</span> · {diff.repo_path}
              </div>
            </div>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
            {!diff.is_simulated && (
              <>
                <button
                  type="button"
                  className="pane-action-btn tactile-press"
                  title="Refresh live git diff"
                  onClick={() => void openWorkspaceDiff(diff.repo_path)}
                >
                  <IconRefresh size={12} />
                  <span>Refresh</span>
                </button>
                <button
                  type="button"
                  className="pane-action-btn tactile-press"
                  onClick={() => void openInVscode(diff.repo_path)}
                >
                  Open in VS Code
                </button>
              </>
            )}
            <button
              type="button"
              className="icon-mini-btn"
              onClick={() => openDiffReview(null)}
              aria-label="Close diff review"
            >
              <IconClose size={15} />
            </button>
          </div>
        </header>

        {diff.blocked ? (
          <BlockedSettings key={diff.repo_path} repoPath={diff.repo_path} settings={diff.blocked} />
        ) : diff.failed ? (
          <div className="diff-empty-state">
            Git couldn't compare <code>{diff.repo_path}</code>, or needed too long. Try again in a moment.
          </div>
        ) : diff.files.length === 0 ? (
          <div className="diff-empty-state">
            Working tree is clean — no uncommitted file changes detected in{" "}
            <code>{diff.repo_path}</code>.
          </div>
        ) : (
          <div className="diff-drawer-body">
            {/* Left File List */}
            <div className="diff-file-list scroll-hidden">
              {diff.files.map((f) => (
                <button
                  key={f.path}
                  type="button"
                  className={`diff-file-row ${activeFile?.path === f.path ? "active" : ""}`}
                  onClick={() => setSelectedPath(f.path)}
                >
                  <span className={`diff-status-badge st-${f.status.toLowerCase()}`}>
                    {f.status}
                  </span>
                  <span className="diff-file-path" title={f.path}>
                    {f.path.slice(f.path.lastIndexOf("/") + 1)}
                    {f.path.includes("/") && (
                      <span className="diff-file-folder">
                        {/* Cut at its start, because folders begin alike */}
                        <bdi dir="ltr">{f.path.slice(0, f.path.lastIndexOf("/"))}</bdi>
                      </span>
                    )}
                  </span>
                  <span className="diff-file-counts">
                    <span className="diff-stat-add">+{f.additions}</span>
                    <span className="diff-stat-del">-{f.deletions}</span>
                  </span>
                </button>
              ))}
              {!!diff.more_new_files && (
                <div className="diff-file-more">
                  and {diff.more_new_files} more new {diff.more_new_files === 1 ? "file" : "files"}
                </div>
              )}
            </div>

            {/* Right Unified Code Diff */}
            <div className="diff-code-pane scroll-hidden">
              {activeFile && (
                <>
                  <div className="diff-code-filebar">
                    <span style={{ fontFamily: "var(--font-mono)", fontSize: 12, fontWeight: 600 }}>
                      {activeFile.path}
                    </span>
                    <span style={{ fontFamily: "var(--font-mono)", fontSize: 11 }}>
                      <span className="diff-stat-add">+{activeFile.additions}</span>{" "}
                      <span className="diff-stat-del">-{activeFile.deletions}</span>
                    </span>
                  </div>

                  <div className="diff-lines">
                    {activeFile.lines.map((ln, idx) => (
                      <div key={idx} className={`diff-line kind-${ln.kind}`}>
                        <span className="diff-ln">{ln.old_line ?? ""}</span>
                        <span className="diff-ln">{ln.new_line ?? ""}</span>
                        <span className="diff-prefix">
                          {ln.kind === "add" ? "+" : ln.kind === "del" ? "-" : ln.kind === "hunk" ? "@@" : " "}
                        </span>
                        <span className="diff-text">{ln.text}</span>
                      </div>
                    ))}
                  </div>
                </>
              )}
            </div>
          </div>
        )}
      </aside>
    </>
  );
};
