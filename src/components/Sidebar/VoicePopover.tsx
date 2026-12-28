import React, { useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useGlassGlare } from "../../hooks/useGlassGlare";
import { modelName } from "../../lib/names";
import { useCockpitStore } from "../../store/useCockpitStore";
import { IconArrowUp, IconClose, IconMic } from "../Icons";

export const VoicePopover: React.FC = () => {
  const {
    voice,
    models,
    voicePopoverOpen,
    setVoicePopoverOpen,
    voiceTogglePushToTalk,
    voiceSendDirective,
    voiceStopSpeaking,
    voicePromoteQa,
    openChat,
  } = useCockpitStore(
    useShallow((s) => ({
      voice: s.voice,
      models: s.models,
      voicePopoverOpen: s.voicePopoverOpen,
      setVoicePopoverOpen: s.setVoicePopoverOpen,
      voiceTogglePushToTalk: s.voiceTogglePushToTalk,
      voiceSendDirective: s.voiceSendDirective,
      voiceStopSpeaking: s.voiceStopSpeaking,
      voicePromoteQa: s.voicePromoteQa,
      openChat: s.openChat,
    }))
  );

  const [draft, setDraft] = useState("");
  const glare = useGlassGlare();

  if (!voicePopoverOpen) return null;

  const isListening = voice.status === "listening";
  const isBusy = voice.status === "thinking" || voice.status === "transcribing";

  const submitDirective = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!draft.trim()) return;
    const text = draft;
    setDraft("");
    await voiceSendDirective(text);
  };

  return (
    <div
      className="voice-popover liquid-glass"
      onMouseMove={glare.onMouseMove}
      onMouseLeave={glare.onMouseLeave}
      role="dialog"
      aria-label="Voice"
    >
      <div className="vp-header">
        <div>
          <div className="vp-title">Voice</div>
          <div className="vp-sub">
            {isListening
              ? "Listening. Close this or press Esc to throw it away."
              : voice.status === "speaking"
                ? "Speaking..."
                : isBusy
                  ? "Working on it..."
                  : voice.stt_model_present
                    ? "Talk or type. It knows what runs and can start chats."
                    : "Type here. To talk, get the speech-to-text model in Settings."}
          </div>
        </div>
        <div style={{ display: "flex", gap: 4 }}>
          {(isListening || isBusy || voice.status === "speaking") && (
            <button
              type="button"
              className="kbd-chip"
              onClick={() => void voiceStopSpeaking()}
            >
              {isListening ? "Cancel" : "Stop"}
            </button>
          )}
          <button
            type="button"
            className="icon-mini-btn"
            onClick={() => setVoicePopoverOpen(false)}
            aria-label="Close"
          >
            <IconClose size={13} />
          </button>
        </div>
      </div>

      <form className="vp-input-row" onSubmit={submitDirective}>
        <button
          type="button"
          className={`vp-ptt-btn tactile-press ${isListening ? "listening" : ""}`}
          title={isListening ? "Send what you said (⌃Space)" : "Talk (⌃Space)"}
          disabled={isBusy}
          onClick={() => void voiceTogglePushToTalk()}
        >
          <IconMic size={13} />
          <span>{isListening ? "Send" : "Talk"}</span>
        </button>
        <input
          type="text"
          className="vp-text-input"
          aria-label="Ask or tell it something"
          placeholder="Ask or tell it something"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
        />
        <button
          type="submit"
          className="vp-send-btn"
          disabled={!draft.trim() || isBusy}
          aria-label="Send"
        >
          <IconArrowUp size={13} />
        </button>
      </form>

      <div className="vp-chips">
        <button
          type="button"
          className="kbd-chip"
          onClick={() => void voiceSendDirective("What's running right now?")}
        >
          What&apos;s running?
        </button>
        <button
          type="button"
          className="kbd-chip"
          onClick={() =>
            void voiceSendDirective(
              "Start a new coding chat to write unit tests"
            )
          }
        >
          Start a coding chat
        </button>
        <button
          type="button"
          className="kbd-chip"
          onClick={() =>
            void voiceSendDirective(
              "Explain SQLite WAL checkpointing in two sentences"
            )
          }
        >
          Ask something short
        </button>
      </div>

      <div className="vp-feed scroll-hidden">
        {voice.interactions.length === 0 ? (
          <div className="chat-empty-hint">
            <span>Answers and news about agents&apos; jobs appear here.</span>
          </div>
        ) : (
          voice.interactions.map((item) => (
            <div key={item.id} className={`vp-item kind-${item.kind}`}>
              <div className="vp-item-meta">
                {item.mock && (
                  <span className="mock-chip" title="Invented by the mock engine, not a model's answer">
                    Mock reply
                  </span>
                )}
                <span className="vp-kind-tag">
                  {item.kind === "announcement"
                    ? "Agents' jobs"
                    : item.kind === "status_brief"
                      ? "What runs"
                      : item.kind === "spawn_chat"
                        ? "New chat"
                        : "Answer"}
                </span>
                {item.model_id && (
                  <span style={{ fontSize: 11, color: "var(--ink-muted)" }}>
                    {modelName(models, item.model_id)}
                  </span>
                )}
              </div>

              {item.transcript && (
                <div className="vp-transcript">&ldquo;{item.transcript}&rdquo;</div>
              )}

              <div className="vp-reply">{item.reply}</div>

              <div className="vp-item-actions">
                {item.promotable && (
                  <button
                    type="button"
                    className="vp-promote-btn tactile-press"
                    onClick={() => void voicePromoteQa(item.id)}
                  >
                    Go on in a chat
                  </button>
                )}
                {item.spawned_chat_id && (
                  <button
                    type="button"
                    className="kbd-chip"
                    onClick={() => {
                      void openChat(item.spawned_chat_id!, {
                        inSplit: item.open_in_split,
                      });
                      setVoicePopoverOpen(false);
                    }}
                  >
                    Open the chat
                  </button>
                )}
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
};
