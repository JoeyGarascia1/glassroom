import React from "react";
import { useCockpitStore } from "../store/useCockpitStore";
import { IconClose } from "./Icons";

/** Messages in the corner: passing ones, and lasting ones that wait until the user saw them. */
export const Notices: React.FC = () => {
  const toastMessage = useCockpitStore((s) => s.toastMessage);
  const notices = useCockpitStore((s) => s.notices);
  const dismissNotice = useCockpitStore((s) => s.dismissNotice);
  const unloadFromNotice = useCockpitStore((s) => s.unloadFromNotice);

  return (
    <div className="toast-stack" role="status">
      {toastMessage && <div className="glass-toast liquid-glass">{toastMessage}</div>}
      {notices.map((n) => (
        <div key={n.id} className="glass-toast liquid-glass lasting">
          <span>{n.message}</span>
          {n.unload_model && (
            <button type="button" className="kbd-chip" onClick={() => void unloadFromNotice(n)}>
              Unload
            </button>
          )}
          <button
            type="button"
            className="icon-mini-btn"
            onClick={() => dismissNotice(n.id)}
            aria-label="Dismiss"
          >
            <IconClose size={12} />
          </button>
        </div>
      ))}
    </div>
  );
};
