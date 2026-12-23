import React from "react";
import { useCockpitStore } from "../../store/useCockpitStore";

/** Stands under the half of a split view that the message box is not at, and brings it there. */
export const WriteHere: React.FC<{ chatId: string }> = ({ chatId }) => {
  const title = useCockpitStore((s) => s.chats.find((c) => c.id === chatId)?.title ?? "this chat");
  const unsent = useCockpitStore((s) => {
    const box = s.parkedBoxes[chatId];
    if (box?.draft.trim()) return box.draft.trim();
    return box?.files.length ? `${box.files.length} attached` : null;
  });
  const writeTo = useCockpitStore((s) => s.writeTo);
  return (
    <div className="composer-anchor">
      <button
        type="button"
        className="write-here liquid-glass"
        title={`Write to "${title}"`}
        onClick={() => writeTo(chatId)}
      >
        {unsent ? (
          <>
            <b>Not sent:</b> {unsent}
          </>
        ) : (
          "Write to this chat"
        )}
      </button>
    </div>
  );
};
