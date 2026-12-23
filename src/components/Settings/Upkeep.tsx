import React, { useEffect, useState } from "react";
import { api } from "../../api";
import { useCockpitStore } from "../../store/useCockpitStore";

/** Where to look when something went wrong: backups of the chats, and the log. */
export const Upkeep: React.FC = () => {
  const showToast = useCockpitStore((s) => s.showToast);
  const [lastBackup, setLastBackup] = useState<string | null>(null);
  useEffect(() => {
    api.lastBackup().then(setLastBackup, () => {});
  }, []);

  const open = (folder: "logs" | "backups") =>
    void api.openAppFolder(folder).catch((err) => showToast(String(err)));
  // The day arrives as YYYY-MM-DD, which on its own would be read as midnight in London
  const day = lastBackup && new Date(`${lastBackup}T12:00`).toLocaleDateString();

  return (
    <div className="stage-glass-card">
      <div className="stage-card-title">Backups and Log</div>
      <div className="setting-row">
        <span className="setting-text">
          <span className="setting-label">
            {day ? `Chats last backed up on ${day}` : "No backup of your chats yet"}
          </span>
          <span className="setting-hint">
            Made once a day and before every upgrade. The last seven days are kept.
          </span>
        </span>
        <button type="button" className="kbd-chip" onClick={() => open("backups")}>
          Show backups
        </button>
      </div>
      <div className="setting-row">
        <span className="setting-text">
          <span className="setting-label">Log</span>
          <span className="setting-hint">
            Errors and what the app did in the last two weeks, without your prompts or answers.
          </span>
        </span>
        <button type="button" className="kbd-chip" onClick={() => open("logs")}>
          Show log
        </button>
      </div>
    </div>
  );
};
