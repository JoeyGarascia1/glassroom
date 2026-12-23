import React from "react";
import { useShallow } from "zustand/react/shallow";
import { shortModelName } from "../../lib/names";
import {
  isLiveStatus,
  statusLabel,
  useCockpitStore,
  type LiveChatTelemetry,
} from "../../store/useCockpitStore";
import type { ChatRecord } from "../../types";
import { onActivate } from "../../lib/keys";
import { Clock } from "../Clock";
import { IconStop } from "../Icons";

/** From here on the next questions may not fit any more */
const NEARLY_FULL = 0.85;

/** "writing · 29 tokens a second", and how far along it is where that is known */
function progress(chat: ChatRecord, live?: LiveChatTelemetry): { text: string; pct?: number } {
  const reading = live?.phase === "prefill";
  if (chat.status === "loading" || reading) {
    const pct = (reading ? live.evalPct : live?.loadPct) || undefined;
    const doing = reading ? "reading" : "getting ready";
    return { text: pct ? `${doing} ${Math.round(pct)}%` : doing, pct };
  }
  if (chat.status === "tool_running") return { text: "using a tool" };
  const doing = chat.status === "streaming" ? "writing" : statusLabel(chat.status);
  const speed = live?.tokPerSec;
  return { text: speed ? `${doing} · ${Math.round(speed)} tokens a second` : doing };
}

/** What runs now. It follows every word of an answer, so it is apart from the rest of the sidebar. */
export const InferenceStrip: React.FC = React.memo(() => {
  const { chats, models, liveTelemetry, openChat, cancelRun } = useCockpitStore(
    useShallow((s) => ({
      chats: s.chats,
      models: s.models,
      liveTelemetry: s.liveTelemetry,
      openChat: s.openChat,
      cancelRun: s.cancelRun,
    }))
  );

  const running = chats.filter((c) => isLiveStatus(c.status));
  const chat = running[0];
  if (!chat) {
    return (
      <div className="inference-strip idle">
        <span className="inference-dot" />
        Nothing running
      </div>
    );
  }

  const model = models.find((m) => m.id === chat.model_id);
  const live = liveTelemetry[chat.id];
  const { text, pct } = progress(chat, live);
  const room = model?.active_context_length;
  const nearlyFull =
    room && live && (live.promptTokens ?? 0) + (live.outputTokens ?? 0) > room * NEARLY_FULL;
  const open = () => void openChat(chat.id, { keepSplit: true });

  return (
    <div
      className="inference-strip live"
      role="button"
      tabIndex={0}
      title={`Open "${chat.title}"`}
      onClick={open}
      onKeyDown={onActivate(open)}
    >
      <div className="inference-strip-top">
        <span className="inference-dot live" />
        <span className="inference-model-name">
          {model?.display_name ?? shortModelName(chat.model_id)}
          {running.length > 1 && ` and ${running.length - 1} more`}
        </span>
        <button
          type="button"
          className="inference-stop-btn tactile-press"
          title={`Stop "${chat.title}"`}
          aria-label={`Stop "${chat.title}"`}
          onClick={(e) => {
            e.stopPropagation();
            void cancelRun(chat.id);
          }}
        >
          <IconStop size={10} />
        </button>
      </div>
      <div className="inference-doing">
        {text}
        {live?.phase === "prefill" && live.startedAt && (
          <Clock since={live.startedAt} expectedMs={live.expectedMs} />
        )}
      </div>
      {nearlyFull && <div className="inference-doing warn">This chat is nearly full</div>}
      {pct !== undefined && (
        <div className="inference-track" aria-hidden="true">
          <div className="inference-fill" style={{ width: `${pct}%` }} />
        </div>
      )}
    </div>
  );
});
