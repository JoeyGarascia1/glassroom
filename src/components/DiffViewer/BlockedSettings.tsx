import React, { useState } from "react";
import { useCockpitStore } from "../../store/useCockpitStore";

/** Shown instead of a diff when the folder's own git settings would run programs. Allowing them
 *  covers exactly the text shown here; if the settings change, this comes back. */
export const BlockedSettings: React.FC<{ repoPath: string; settings: string }> = ({
  repoPath,
  settings,
}) => {
  const trustWorkspace = useCockpitStore((s) => s.trustWorkspace);
  const [busy, setBusy] = useState(false);

  return (
    <div className="blocked-settings">
      <div className="blocked-settings-title">Changes not compared</div>
      <p>
        This folder&apos;s git settings can start programs on your Mac whenever its files are
        compared. Allow them only if you know what they do.
      </p>
      <pre className="tool-pre">{settings}</pre>
      <button
        type="button"
        className="pane-action-btn tactile-press"
        disabled={busy}
        onClick={() => {
          setBusy(true);
          void trustWorkspace(repoPath, settings).finally(() => setBusy(false));
        }}
      >
        Allow for this folder
      </button>
    </div>
  );
};
