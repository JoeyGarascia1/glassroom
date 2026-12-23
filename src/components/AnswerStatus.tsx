import React, { useEffect, useRef, useState } from "react";
import { boxChat, isBusyStatus, useCockpitStore } from "../store/useCockpitStore";

/** Says for screen readers what the open chat does. The answer itself would be read word by word. */
export const AnswerStatus: React.FC = () => {
  const id = useCockpitStore(boxChat);
  const status = useCockpitStore((s) => s.chats.find((c) => c.id === id)?.status ?? "");
  const [said, setSaid] = useState("");
  const before = useRef({ id, busy: false });

  useEffect(() => {
    const was = before.current;
    const busy = isBusyStatus(status);
    before.current = { id, busy };
    if (busy) setSaid("Answering");
    else if (was.id !== id) setSaid("");
    else if (was.busy) {
      setSaid(status === "completed" ? "Answer ready" : status === "failed" ? "Failed" : "Stopped");
    }
  }, [id, status]);

  return (
    <div className="visually-hidden" role="status">
      {said}
    </div>
  );
};
