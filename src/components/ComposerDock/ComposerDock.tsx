import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { defaultContext } from "../../lib/memory";
import { modelName } from "../../lib/names";
import { reasoningChoices, reasoningLabel } from "../../lib/reasoning";
import { composerTarget, isAgents, isBusyStatus, goesOnAsJob, isSplitView, thinkingFor, useCockpitStore } from "../../store/useCockpitStore";
import {
  IconArrowUp,
  IconCheck,
  IconClose,
  IconGlobe,
  IconPlus,
  IconSliders,
  IconSplit,
  IconStop,
} from "../Icons";

/** The box moves between the window and the halves of a split view, and each time React builds it
 *  anew. These two keep the cursor where it was, and leave it alone if nobody asked for it. */
let caret: [number, number] | null = null;
let focusSeen = 0;

/** `inPage`: on the start page it stands in the text, and its menu opens downward */
export const ComposerDock: React.FC<{ inPage?: boolean }> = ({ inPage }) => {
  const {
    config,
    engineHealth,
    modelsPending,
    models,
    chats,
    targetId,
    folders,
    sending,
    selectedModelId,
    setSelectedModelId,
    composerToolsEnabled,
    toggleComposerTools,
    thinkingChoices,
    thinkingChats,
    setThinkingChoice,
    composerDraft,
    setComposerDraft,
    composerTargetFolder,
    setComposerTargetFolder,
    composerEdit,
    composerFiles,
    composerFocus,
    split,
    attachFiles,
    removeComposerFile,
    cancelEdit,
    sendPrompt,
    queueMessage,
    takeBack,
    cancelRun,
    showToast,
    setActiveTab,
    setModelsTab,
  } = useCockpitStore(
    useShallow((s) => ({
      config: s.config,
      engineHealth: s.engineHealth,
      models: s.models,
      chats: s.chats,
      targetId: composerTarget(s),
      folders: s.customFolders,
      sending: s.sending,
      setActiveTab: s.setActiveTab,
      setModelsTab: s.setModelsTab,
      modelsPending: s.modelsPending,
      selectedModelId: s.selectedModelId,
      setSelectedModelId: s.setSelectedModelId,
      composerToolsEnabled: s.composerToolsEnabled,
      toggleComposerTools: s.toggleComposerTools,
      thinkingChoices: s.thinkingChoices,
      thinkingChats: s.thinkingChats,
      setThinkingChoice: s.setThinkingChoice,
      composerDraft: s.composerDraft,
      setComposerDraft: s.setComposerDraft,
      composerTargetFolder: s.composerTargetFolder,
      setComposerTargetFolder: s.setComposerTargetFolder,
      composerEdit: s.composerEdit,
      composerFiles: s.composerFiles,
      composerFocus: s.composerFocus,
      split: s.activeTab === "stream" && isSplitView(s),
      attachFiles: s.attachFiles,
      removeComposerFile: s.removeComposerFile,
      cancelEdit: s.cancelEdit,
      sendPrompt: s.sendPrompt,
      queueMessage: s.queueMessage,
      takeBack: s.takeBack,
      cancelRun: s.cancelRun,
      showToast: s.showToast,
    }))
  );

  const [modelPickerOpen, setModelPickerOpen] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const pickerButtonRef = useRef<HTMLButtonElement | null>(null);
  const dockRef = useRef<HTMLFormElement | null>(null);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const activeModel = models.find((m) => m.id === selectedModelId);
  const noModelLabel =
    engineHealth === "offline"
      ? "LM Studio offline"
      : engineHealth === "waking_engine"
        ? "Starting LM Studio..."
        : modelsPending
          ? "Looking for models..."
          : "Select model";
  const inMemory = models.filter((m) => m.state === "loaded");
  const comingUp = models.find((m) => m.state === "loading");
  const target = targetId ? chats.find((c) => c.id === targetId) : undefined;
  const targetIsLive = Boolean(target && isBusyStatus(target.status));
  const agentStartedIt = target && isAgents(target);
  const typed = Boolean(composerDraft.trim());
  const folder = targetId ? null : composerTargetFolder;
  const folderName = folders.find((f) => f.id === folder)?.name ?? folder;
  const thinking = reasoningChoices(activeModel);
  const chosenThinking = thinkingFor(
    { models, chats, thinkingChoices, thinkingChats },
    selectedModelId,
    targetId
  );
  const asJob = !chosenThinking && goesOnAsJob({ chats, thinkingChats }, selectedModelId, targetId);
  const chatModel = target && target.model_id !== selectedModelId ? target.model_id : null;
  const files = [...(composerEdit?.files ?? []), ...composerFiles];
  const fileTokens = files.reduce((sum, f) => sum + f.tokens, 0);
  // The same rule as for agents: a quarter of the context stays free for the answer
  const roomFor =
    activeModel &&
    Math.floor(
      ((activeModel.state === "loaded" && activeModel.active_context_length) ||
        defaultContext(activeModel, config)) * 0.75
    );

  // Auto-grow textarea cleanly up to 140px
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(140, Math.max(24, el.scrollHeight))}px`;
  }, [composerDraft]);

  // The end of the chat and "Latest" stay above the box, however many lines it has
  useLayoutEffect(() => {
    const dock = dockRef.current;
    const around = anchorRef.current?.parentElement;
    if (!dock || !around || inPage) return;
    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() =>
        around.style.setProperty("--box-height", `${dock.offsetHeight}px`)
      );
    });
    observer.observe(dock);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      around.style.removeProperty("--box-height");
    };
  }, [inPage]);

  useLayoutEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    if (caret) {
      el.focus();
      el.setSelectionRange(...caret);
    }
    return () => {
      if (document.activeElement !== el) return;
      caret = [el.selectionStart, el.selectionEnd];
      // Only for a box that is built in the same step
      queueMicrotask(() => (caret = null));
    };
  }, []);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el || composerFocus === focusSeen) return;
    focusSeen = composerFocus;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, [composerFocus]);

  useEffect(() => {
    if (!modelPickerOpen) return;
    // Before anything else hears of it: Escape would also stop the answer
    const entries = () => [
      ...(anchorRef.current?.querySelectorAll<HTMLButtonElement>(".composer-model-picker button") ?? []),
    ];
    (entries().find((b) => b.classList.contains("selected")) ?? entries()[0])?.focus();
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setModelPickerOpen(false);
        pickerButtonRef.current?.focus();
        return;
      }
      if (e.key === "Tab") {
        setModelPickerOpen(false);
        pickerButtonRef.current?.focus();
        return;
      }
      const all = entries();
      const at = all.indexOf(document.activeElement as HTMLButtonElement);
      const to = { ArrowDown: at + 1, ArrowUp: at < 0 ? -1 : at - 1, Home: 0, End: -1 }[e.key];
      if (to === undefined) return;
      e.preventDefault();
      all.at(to % all.length)?.focus();
    };
    const onPointerDown = (e: PointerEvent) => {
      if (!anchorRef.current?.contains(e.target as Node)) setModelPickerOpen(false);
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("pointerdown", onPointerDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("pointerdown", onPointerDown);
    };
  }, [modelPickerOpen]);

  const submitPrompt = (inSplit: boolean) => {
    if (!typed || sending) return;
    if (!inSplit && targetIsLive) {
      queueMessage();
      return;
    }
    void sendPrompt(composerDraft, { inSplit });
  };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    submitPrompt(false);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    // Enter also confirms a character in Japanese or Chinese input
    if (e.nativeEvent.isComposing) return;
    if (e.key === "Escape" && composerEdit) {
      e.stopPropagation();
      cancelEdit();
      return;
    }
    if (e.key === "ArrowUp" && targetId && !composerDraft) {
      takeBack(targetId);
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submitPrompt(false);
    } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      submitPrompt(false);
    }
  };

  const handleLaunchInSplit = () => {
    if (!typed) {
      showToast("Type a message first. It goes to a new chat beside this one.");
      return;
    }
    submitPrompt(true);
  };

  return (
    <div ref={anchorRef} className={`composer-anchor ${inPage ? "in-page" : ""}`}>
      {modelPickerOpen && (
        <div className="composer-model-picker liquid-glass scroll-hidden" role="menu">
          <div className="section-label" style={{ padding: "2px 6px 6px" }}>
            Loaded models
          </div>
          {inMemory.length === 0 && (
            <div className="composer-model-hint">
              {engineHealth === "offline"
                ? "LM Studio isn't reachable."
                : engineHealth === "waking_engine"
                  ? "LM Studio is still starting."
                  : modelsPending
                    ? "Looking for your models..."
                    : !models.length
                      ? "No models installed. Download one in Models."
                      : comingUp
                        ? `${comingUp.display_name} is loading...`
                        : "None. Turn one on with its switch in the sidebar."}
            </div>
          )}
          {inMemory.map((m) => {
            const selected = m.id === selectedModelId;
            return (
              <button
                key={m.id}
                type="button"
                role="menuitem"
                className={`composer-model-option ${selected ? "selected" : ""}`}
                onClick={() => {
                  setSelectedModelId(m.id);
                  setModelPickerOpen(false);
                  textareaRef.current?.focus();
                }}
              >
                <div className="composer-model-opt-main">
                  <span className="composer-model-opt-name">{m.display_name}</span>
                  <span className="composer-model-opt-meta">
                    {m.size_gb.toFixed(1)} GB · {m.quantization}
                  </span>
                </div>
                {selected && <IconCheck size={13} />}
              </button>
            );
          })}
          {activeModel?.state === "unloaded" && (
            <div className="composer-model-hint">
              {activeModel.display_name} is chosen but not loaded. It loads when you send.
            </div>
          )}
          <button
            type="button"
            role="menuitem"
            className="composer-model-all"
            onClick={() => {
              setModelPickerOpen(false);
              setModelsTab("installed");
              setActiveTab("models");
            }}
          >
            All models
          </button>
        </div>
      )}

      <form
        ref={dockRef}
        className="composer-dock liquid-glass"
        onSubmit={handleSubmit}
      >
        {composerEdit && (
          <div className="composer-note">
            <span>Editing your last message. Its answer is replaced when the new one starts.</span>
            <button type="button" className="text-btn" title="Keep it as it is (Esc)" onClick={cancelEdit}>
              Cancel
            </button>
          </div>
        )}
        {files.length > 0 && (
          <div className="composer-files">
            {files.map((f) => (
              <span key={f.id} className="composer-file" title={f.path}>
                <span className="composer-file-name">{f.path.slice(f.path.lastIndexOf("/") + 1)}</span>
                <span className="composer-file-size">{f.tokens.toLocaleString()}</span>
                <button
                  type="button"
                  aria-label={`Remove ${f.path.slice(f.path.lastIndexOf("/") + 1)}`}
                  title="Remove"
                  onClick={() => removeComposerFile(f.id)}
                >
                  <IconClose size={10} />
                </button>
              </span>
            ))}
          </div>
        )}
        {/* Not in the box above, which scrolls */}
        {files.length > 0 && (
          <div className={`composer-files-sum ${roomFor && fileTokens > roomFor ? "over" : ""}`}>
            {files.length > 1 && `${files.length} files, `}
            {roomFor
              ? `about ${fileTokens.toLocaleString()} of ${roomFor.toLocaleString()} tokens`
              : `about ${fileTokens.toLocaleString()} tokens`}
            {roomFor && fileTokens > roomFor ? ", too long for this model" : ""}
          </div>
        )}
        <div className="composer-input-row">
          <textarea
            ref={textareaRef}
            rows={1}
            className="composer-input composer-textarea scroll-hidden"
            aria-label="Message"
            placeholder={
              targetIsLive
                ? "Write ahead. It is sent when this answer is done."
                : agentStartedIt
                  ? "Visible to the agent that started this chat"
                  : targetId
                    ? "Write to this chat"
                    : folder
                      ? `Ask anything in ${folderName}`
                      : "Ask anything"
            }
            value={composerDraft}
            onChange={(e) => setComposerDraft(e.target.value)}
            onKeyDown={handleKeyDown}
          />
        </div>

        <div className="composer-toolbar">
          <div className="composer-left-tools">
            <input
              ref={fileRef}
              type="file"
              multiple
              hidden
              onChange={(e) => {
                const chosen = [...(e.target.files ?? [])];
                // Otherwise the same file can't be chosen again after it was removed
                e.target.value = "";
                if (!chosen.length) return;
                void attachFiles(chosen).then(() => textareaRef.current?.focus());
              }}
            />
            <button
              type="button"
              className="composer-tool-btn icon-only"
              aria-label="Add files"
              title="Add text, PDF, Word or Excel files, or drop them on the window"
              onClick={() => fileRef.current?.click()}
            >
              <IconPlus size={16} />
            </button>

            {folder && (
              <button
                type="button"
                className="composer-tool-btn active"
                title="This new chat goes into this folder. Click for no folder."
                onClick={() => setComposerTargetFolder(null)}
              >
                <span>{folderName}</span>
                <IconClose size={10} />
              </button>
            )}

            {/* Only the mock engine runs tools */}
            {config?.provider_mode === "mock" && (
              <button
                type="button"
                className={`composer-tool-btn ${composerToolsEnabled ? "active" : ""}`}
                title="Toggle simulated tool calls"
                onClick={toggleComposerTools}
              >
                <IconGlobe size={14} />
                <span>{composerToolsEnabled ? "Tools On" : "Tools Off"}</span>
              </button>
            )}
          </div>

          <div className="composer-right-tools">
            {thinking.length > 0 && (
              <button
                type="button"
                className={`composer-tool-btn think ${chosenThinking ? "active" : ""}`}
                title={
                  asJob
                    ? "It thinks as much as the agent asked for in this chat. Click to change."
                    : "How much this model thinks before it answers. Click to change."
                }
                onClick={() => {
                  const steps = [null, ...thinking];
                  const next = steps[(steps.indexOf(chosenThinking) + 1) % steps.length];
                  setThinkingChoice(selectedModelId, next);
                }}
              >
                <span>Think: {asJob ? "as asked" : reasoningLabel(activeModel, chosenThinking)}</span>
              </button>
            )}

            <button
              ref={pickerButtonRef}
              type="button"
              className={`composer-tool-btn model ${modelPickerOpen ? "active" : ""} ${chatModel ? "differs" : ""}`}
              title={
                chatModel
                  ? `This chat was last answered by ${modelName(models, chatModel)}. Your next message goes to the model shown here.`
                  : "Choose the model that answers"
              }
              aria-haspopup="menu"
              aria-expanded={modelPickerOpen}
              onClick={() => setModelPickerOpen((v) => !v)}
            >
              <IconSliders size={14} />
              <span>{selectedModelId ? modelName(models, selectedModelId) : noModelLabel}</span>
            </button>

            {targetId && !composerEdit && (
              <button
                type="button"
                className="composer-tool-btn icon-only"
                aria-label="Send to a new chat beside this one"
                title="Send to a new chat beside this one"
                onClick={handleLaunchInSplit}
              >
                <IconSplit size={14} />
              </button>
            )}

            {targetIsLive && targetId && (
              <button
                type="button"
                className="composer-send-btn stop"
                aria-label="Stop this answer"
                title={`Stop this answer (Esc${split ? ", ⌘. stops both" : ""})`}
                onClick={() => void cancelRun(targetId)}
              >
                <IconStop size={13} />
              </button>
            )}
            {(!targetIsLive || typed) && (
              <button
                type="submit"
                className="composer-send-btn"
                disabled={!typed || sending}
                aria-label={targetIsLive ? "Send when this answer is done" : "Send"}
                title={targetIsLive ? "Send when this answer is done" : undefined}
              >
                <IconArrowUp size={15} />
              </button>
            )}
          </div>
        </div>
      </form>
    </div>
  );
};
