import React, { useRef } from "react";
import { useCockpitStore } from "../store/useCockpitStore";

/** The name of a chat as a text field. Enter or a click elsewhere saves it, Escape keeps the old. */
export const RenameField: React.FC<{ chatId: string; title: string; onDone: () => void }> = ({
  chatId,
  title,
  onDone,
}) => {
  const renameChat = useCockpitStore((s) => s.renameChat);
  const cancelled = useRef(false);
  return (
    <input
      className="rename-field"
      aria-label="Name of this chat"
      defaultValue={title}
      maxLength={120}
      autoFocus
      onFocus={(e) => e.currentTarget.select()}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        // The row around it opens the chat, and Escape would also close the sidebar
        e.stopPropagation();
        if (e.nativeEvent.isComposing) return;
        if (e.key === "Escape") cancelled.current = true;
        if (e.key === "Escape" || e.key === "Enter") e.currentTarget.blur();
      }}
      onBlur={(e) => {
        if (!cancelled.current) void renameChat(chatId, e.currentTarget.value);
        onDone();
      }}
    />
  );
};
