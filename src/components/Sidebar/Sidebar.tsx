import React, { useEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { defaultContext, neededGb } from "../../lib/memory";
import {
  isAgents,
  isBusyStatus,
  isLiveStatus,
  mergeChats,
  newChatWaits,
  pinnedModels,
  statusLabel,
  useCockpitStore,
} from "../../store/useCockpitStore";
import type { ChatRecord, ModelFamily, NavTab } from "../../types";
import {
  IconBridge,
  IconClose,
  IconFolders,
  IconModels,
  IconMoon,
  IconPin,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconSettings,
  IconSidebar,
  IconSplit,
  IconStream,
  IconSun,
  IconPencil,
  IconTrash,
  IconVolume,
  IconVolumeOff,
} from "../Icons";
import { onActivate } from "../../lib/keys";
import { modelName } from "../../lib/names";
import { RenameField } from "../RenameField";
import { InferenceStrip } from "./InferenceStrip";
import { MemoryPopover } from "./MemoryPopover";
import { VoicePopover } from "./VoicePopover";

function familyMonogram(family: ModelFamily): string {
  switch (family) {
    case "mistral":
      return "M";
    case "qwen":
      return "Q";
    case "gemma":
      return "G";
    case "llama":
      return "L";
    case "deepseek":
      return "D";
    default:
      return "AI";
  }
}

export function formatSenderBadge(
  origin: string,
  senderLabel?: string | null
): { label: string; cls: string } {
  const clean = senderLabel?.trim();
  switch (origin) {
    case "neon":
      return { label: clean || "Neon", cls: "neon" };
    case "claude":
      return { label: clean || "Claude", cls: "claude" };
    case "voice":
      return { label: clean || "Voice Director", cls: "voice" };
    case "agent":
      return { label: clean || "Agent", cls: "agent" };
    default:
      return { label: clean || "Me", cls: "me" };
  }
}

/** Must match the compact breakpoint in liquid-glass.css */
const COMPACT_QUERY = "(max-width: 899px)";

/** In front of a chat: a ring while it runs or waits, a dot when there is news, or nothing */
const ChatMark: React.FC<{ chat: ChatRecord; unseen: boolean }> = ({ chat, unseen }) => {
  if (isBusyStatus(chat.status)) return <RadialRing live={isLiveStatus(chat.status)} />;
  const news = chat.status === "failed" ? "failed" : unseen ? "new" : "";
  return <span className={`chat-mark ${news}`} aria-hidden="true" />;
};

const RadialRing: React.FC<{ live: boolean }> = ({ live }) => (
  <svg
    className={`radial-ring ${live ? "spinning" : ""}`}
    width="15"
    height="15"
    viewBox="0 0 18 18"
    aria-hidden="true"
  >
    <circle cx="9" cy="9" r="6.5" stroke="var(--border-strong)" strokeWidth="2" fill="none" />
    <circle
      cx="9"
      cy="9"
      r="6.5"
      stroke={live ? "var(--accent-sage)" : "var(--ink-muted)"}
      strokeWidth="2"
      fill="none"
      strokeDasharray={live ? "24 18" : "41 0"}
      strokeLinecap="round"
    />
  </svg>
);

export const Sidebar: React.FC = () => {
  const {
    config,
    models,
    chats,
    memory,
    engineHealth,
    modelsPending,
    engineDetail,
    activeTab,
    setActiveTab,
    searchQuery,
    setSearchQuery,
    primaryChatId,
    secondaryChatId,
    pinnedChatIds,
    inspectedModelId,
    openInspector,
    toggleModelLoaded,
    refreshModels,
    openChat,
    togglePinChat,
    pinnedModelIds,
    togglePinModel,
    pinToSplit,
    closeSplit,
    deleteChat,
    startNewChat,
    voice,
    voiceMuted,
    toggleVoiceMuted,
    voicePopoverOpen,
    setVoicePopoverOpen,
    memoryPopoverOpen,
    setMemoryPopoverOpen,
    voiceTogglePushToTalk,
    voiceStopSpeaking,
    toggleDevSimulator,
    theme,
    toggleTheme,
    searchResults,
    hasOlderChats,
    loadOlderChats,
    sidebarOpen,
    setSidebarOpen,
    mcpError,
    unseenFailures,
    unseenAnswers,
    parkedBoxes,
  } = useCockpitStore(
    useShallow((s) => ({
      config: s.config,
      models: s.models,
      chats: s.chats,
      memory: s.memory,
      engineHealth: s.engineHealth,
      modelsPending: s.modelsPending,
      engineDetail: s.engineDetail,
      activeTab: s.activeTab,
      setActiveTab: s.setActiveTab,
      searchQuery: s.searchQuery,
      setSearchQuery: s.setSearchQuery,
      primaryChatId: s.primaryChatId,
      secondaryChatId: s.secondaryChatId,
      pinnedChatIds: s.pinnedChatIds,
      pinnedModelIds: s.pinnedModelIds,
      togglePinModel: s.togglePinModel,
      inspectedModelId: s.inspectedModelId,
      openInspector: s.openInspector,
      toggleModelLoaded: s.toggleModelLoaded,
      refreshModels: s.refreshModels,
      openChat: s.openChat,
      togglePinChat: s.togglePinChat,
      pinToSplit: s.pinToSplit,
      closeSplit: s.closeSplit,
      deleteChat: s.deleteChat,
      startNewChat: s.startNewChat,
      voice: s.voice,
      voiceMuted: s.voiceMuted,
      toggleVoiceMuted: s.toggleVoiceMuted,
      voicePopoverOpen: s.voicePopoverOpen,
      setVoicePopoverOpen: s.setVoicePopoverOpen,
      memoryPopoverOpen: s.memoryPopoverOpen,
      setMemoryPopoverOpen: s.setMemoryPopoverOpen,
      voiceTogglePushToTalk: s.voiceTogglePushToTalk,
      voiceStopSpeaking: s.voiceStopSpeaking,
      theme: s.theme,
      toggleTheme: s.toggleTheme,
      toggleDevSimulator: s.toggleDevSimulator,
      searchResults: s.searchResults,
      hasOlderChats: s.hasOlderChats,
      loadOlderChats: s.loadOlderChats,
      sidebarOpen: s.sidebarOpen,
      setSidebarOpen: s.setSidebarOpen,
      mcpError: s.mcpError,
      unseenFailures: s.unseenFailures,
      unseenAnswers: s.unseenAnswers,
      parkedBoxes: s.parkedBoxes,
    }))
  );

  /** Deleting can't be undone, so the trash button asks once more in place */
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        // On a narrow window the search box is inside the drawer, which has to open first
        if (window.matchMedia(COMPACT_QUERY).matches) {
          useCockpitStore.getState().setSidebarOpen(true);
        }
        window.requestAnimationFrame(() => {
          searchRef.current?.focus();
          searchRef.current?.select();
        });
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const q = searchQuery.trim().toLowerCase();
  const modelPins = useMemo(
    () => pinnedModels({ models, pinnedModelIds, config }),
    [models, pinnedModelIds, config]
  );

  // All of them are in Models. Here are the pinned ones, any other that takes up memory, or those
  // that match a search
  const shownModels = useMemo(() => {
    if (!q) {
      const pinned = modelPins.flatMap((id) => models.find((m) => m.id === id) ?? []);
      return [...pinned, ...models.filter((m) => m.state !== "unloaded" && !pinned.includes(m))];
    }
    return models.filter(
      (m) =>
        m.display_name.toLowerCase().includes(q) ||
        m.id.toLowerCase().includes(q) ||
        m.quantization.toLowerCase().includes(q)
    );
  }, [models, modelPins, q]);

  const { dualPair, orderedChats, liveRunCount, waitingCount } = useMemo(() => {
    // The server search also covers message text and chats that aren't loaded here
    const hits = new Set((q ? searchResults : null)?.map((c) => c.id));
    const pool = q && searchResults ? mergeChats(chats, searchResults) : chats;
    const matchesQuery = (c: ChatRecord) =>
      !q ||
      hits.has(c.id) ||
      c.title.toLowerCase().includes(q) ||
      c.model_id.toLowerCase().includes(q) ||
      c.origin.toLowerCase().includes(q) ||
      (c.sender_label?.toLowerCase().includes(q) ?? false);

    const liveCount = chats.filter((c) => isLiveStatus(c.status)).length;
    const isSplit = Boolean(
      primaryChatId && secondaryChatId && primaryChatId !== secondaryChatId
    );
    const leftChat = isSplit
      ? chats.find((c) => c.id === primaryChatId) ?? null
      : null;
    const rightChat = isSplit
      ? chats.find((c) => c.id === secondaryChatId) ?? null
      : null;
    const pair: [ChatRecord, ChatRecord] | null =
      leftChat && rightChat && (matchesQuery(leftChat) || matchesQuery(rightChat))
        ? [leftChat, rightChat]
        : null;

    const pairIds = new Set(pair ? [pair[0].id, pair[1].id] : []);
    const pinnedSet = new Set(pinnedChatIds);
    const pinned: ChatRecord[] = [];
    const regular: ChatRecord[] = [];

    for (const c of pool) {
      if (pairIds.has(c.id)) continue;
      if (!matchesQuery(c)) continue;
      if (pinnedSet.has(c.id)) {
        pinned.push(c);
      } else {
        regular.push(c);
      }
    }

    // Respect explicit pin order at the top, followed by all remaining chats
    pinned.sort(
      (a, b) => pinnedChatIds.indexOf(a.id) - pinnedChatIds.indexOf(b.id)
    );

    // The user's own chats first, like the engine's search, which stops after a page of hits
    if (q) regular.sort((a, b) => Number(isAgents(a)) - Number(isAgents(b)));

    return {
      dualPair: pair,
      orderedChats: [...pinned, ...regular],
      liveRunCount: liveCount,
      waitingCount: chats.filter((c) => c.status === "queued").length,
    };
  }, [chats, searchResults, primaryChatId, secondaryChatId, pinnedChatIds, q]);

  const railTop: { id: NavTab; label: string; title: string; icon: React.ReactNode }[] = [
    { id: "stream", label: "Chats", title: "Your chats", icon: <IconStream size={16} /> },
    {
      id: "folders",
      label: "Folders",
      title: "Chat folders and VS Code projects",
      icon: <IconFolders size={16} />,
    },
    { id: "models", label: "Models", title: "Models on this Mac", icon: <IconModels size={16} /> },
    { id: "mcp", label: "Agents", title: "Connect an agent", icon: <IconBridge size={16} /> },
  ];

  const pressureLevel = memory?.pressure_level ?? "nominal";
  const pressureTone =
    pressureLevel === "critical"
      ? "crit"
      : pressureLevel === "warn"
        ? "warn"
        : "ok";
  const pressurePct = memory?.pressure_pct ?? 24;
  const pressurePoints = useMemo(() => {
    const hist = memory?.pressure_history ?? [];
    if (hist.length >= 2) return hist;
    return Array.from({ length: 24 }, () => pressurePct);
  }, [memory?.pressure_history, pressurePct]);

  const pressureGraph = useMemo(() => {
    const W = 240;
    const H = 36;
    const coords = pressurePoints.map((v, idx) => {
      const x = (idx / Math.max(1, pressurePoints.length - 1)) * W;
      const clamped = Math.max(5, Math.min(100, v));
      const y = H - 1 - (clamped / 100) * (H - 5);
      return { x, y };
    });
    const lineD = coords
      .map((p, i) => `${i === 0 ? "M" : "L"}${p.x.toFixed(1)},${p.y.toFixed(1)}`)
      .join(" ");
    const areaD = `${lineD} L${W},${H} L0,${H} Z`;
    const lastY = coords[coords.length - 1]?.y ?? H - 6;
    return { W, H, lineD, areaD, lastY };
  }, [pressurePoints]);

  const failedCount = unseenFailures.length;
  // With the sidebar closed, its button is the only place that can show these
  const drawerNews = [
    liveRunCount > 0 && `${liveRunCount} running`,
    waitingCount > 0 && `${waitingCount} waiting`,
    failedCount > 0 && `${failedCount} failed`,
    unseenAnswers.length > 0 && `${unseenAnswers.length} new`,
    engineHealth === "offline" && "LM Studio is offline",
  ].filter((n): n is string => Boolean(n));

  const newChatText = newChatWaits({ parkedBoxes });
  const voiceBusy = voice.status === "thinking" || voice.status === "transcribing";

  const renderChatRow = (c: ChatRecord, opts?: { inDualGroup?: boolean }) => {
    const live = isLiveStatus(c.status);
    const busy = isBusyStatus(c.status);
    const failed = c.status === "failed";
    const unseen = unseenAnswers.includes(c.id);
    const isSelected = c.id === primaryChatId || c.id === secondaryChatId;
    const isPinned = pinnedChatIds.includes(c.id);
    const badge = formatSenderBadge(c.origin, c.sender_label);
    const parked = parkedBoxes[c.id];
    const unsent = Boolean(parked && (parked.draft.trim() || parked.files.length));

    return (
      <div
        key={c.id}
        role="button"
        tabIndex={0}
        aria-current={isSelected ? "true" : undefined}
        className={`chat-row ${isSelected ? "active" : ""} ${opts?.inDualGroup ? "in-dual" : ""}`}
        onClick={() => void openChat(c.id, { keepSplit: opts?.inDualGroup })}
        onKeyDown={onActivate(() => void openChat(c.id, { keepSplit: opts?.inDualGroup }))}
      >
        <ChatMark chat={c} unseen={unseen} />
        <div className="chat-row-info">
          {renamingId === c.id ? (
            <RenameField chatId={c.id} title={c.title} onDone={() => setRenamingId(null)} />
          ) : (
            <div className="chat-row-title" title={c.title}>
              {c.title}
            </div>
          )}
          <div className="chat-row-sub">
            <span className={`caller-tag ${badge.cls}`}>{badge.label}</span>
            {/* There is room for one of the two, and the model is in the chat itself */}
            {busy || failed || unseen || unsent ? (
              <>
                <span>·</span>
                <span
                  className={`chat-row-state ${live ? "live" : failed ? "failed" : unseen ? "new" : ""}`}
                >
                  {busy || failed ? statusLabel(c.status) : unseen ? "new" : "draft"}
                </span>
              </>
            ) : (
              <>
                <span>›</span>
                <span className="chat-row-model">
                  {modelName(models, c.model_id)}
                </span>
              </>
            )}
          </div>
        </div>
        {confirmDeleteId === c.id ? (
          <div
            // Without a key React turns the row's buttons into these, and focus stays put
            key="confirm"
            className="chat-row-confirm"
            role="group"
            aria-label={`Delete "${c.title}"?`}
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.stopPropagation();
                setConfirmDeleteId(null);
                e.currentTarget.closest<HTMLElement>(".chat-row")?.focus();
              }
            }}
          >
            <button
              type="button"
              className="danger"
              title="Deletes the chat and all its messages. This can't be undone."
              onClick={(e) => {
                const row = e.currentTarget.closest(".chat-row");
                const next = [row?.nextElementSibling, row?.previousElementSibling].find((r) =>
                  r?.classList.contains("chat-row")
                );
                setConfirmDeleteId(null);
                void deleteChat(c.id);
                (next as HTMLElement | undefined)?.focus();
              }}
            >
              {busy ? "Stop and delete" : "Delete"}
            </button>
            <button
              type="button"
              autoFocus
              onClick={(e) => {
                setConfirmDeleteId(null);
                e.currentTarget.closest<HTMLElement>(".chat-row")?.focus();
              }}
            >
              Keep
            </button>
          </div>
        ) : (
          renamingId !== c.id && (
            <div className="chat-row-actions">
              <button
                type="button"
                className="chat-row-split-btn"
                title="Rename chat"
                aria-label={`Rename "${c.title}"`}
                onClick={(e) => {
                  e.stopPropagation();
                  setRenamingId(c.id);
                }}
              >
                <IconPencil size={12} />
              </button>
              {!opts?.inDualGroup && (
                <>
                  <button
                    type="button"
                    className={`chat-row-pin-btn ${isPinned ? "pinned" : ""}`}
                    title={isPinned ? "Unpin chat" : "Pin chat to top"}
                    onClick={(e) => {
                      e.stopPropagation();
                      togglePinChat(c.id);
                    }}
                  >
                    <IconPin size={12} filled={isPinned} />
                  </button>
                  <button
                    type="button"
                    className="chat-row-split-btn"
                    title="Show beside the open chat"
                    onClick={(e) => {
                      e.stopPropagation();
                      void pinToSplit(c.id);
                    }}
                  >
                    <IconSplit size={12} />
                  </button>
                  <button
                    type="button"
                    className="chat-row-delete-btn"
                    title="Delete chat"
                    onClick={(e) => {
                      e.stopPropagation();
                      setConfirmDeleteId(c.id);
                    }}
                  >
                    <IconTrash size={11} />
                  </button>
                </>
              )}
            </div>
          )
        )}
      </div>
    );
  };

  // Memory figures arrive every five seconds, and none of these rows shows them
  const chatRows = useMemo(
    () => orderedChats.map((c) => renderChatRow(c)),
    [
      orderedChats,
      models,
      primaryChatId,
      secondaryChatId,
      pinnedChatIds,
      parkedBoxes,
      unseenAnswers,
      renamingId,
      confirmDeleteId,
    ]
  );

  return (
    <>
      <nav className="icon-rail" aria-label="Pages" data-tauri-drag-region>
        <div className="rail-group">
          <button
            type="button"
            title={["Chats, models and memory", ...drawerNews].join(" · ")}
            aria-label={["List of chats and models", ...drawerNews].join(", ")}
            aria-expanded={sidebarOpen}
            className={`rail-btn rail-drawer-btn tactile-press ${sidebarOpen ? "active" : ""}`}
            onClick={() => setSidebarOpen(!sidebarOpen)}
          >
            <IconSidebar size={16} />
            <span className="rail-label">List</span>
            {failedCount > 0 || engineHealth === "offline" ? (
              <span className="rail-alert-dot" />
            ) : (
              unseenAnswers.length > 0 && <span className="rail-alert-dot new" />
            )}
            {(liveRunCount > 0 || waitingCount > 0) && (
              <span className={`rail-live-count ${liveRunCount > 0 ? "" : "waiting"}`}>
                {liveRunCount || waitingCount}
              </span>
            )}
          </button>
          {railTop.map((item) => (
            <button
              key={item.id}
              type="button"
              title={item.title}
              aria-current={activeTab === item.id ? "page" : undefined}
              className={`rail-btn tactile-press ${activeTab === item.id ? "active" : ""}`}
              onClick={() => setActiveTab(item.id)}
            >
              {item.icon}
              <span className="rail-label">{item.label}</span>
              {item.id === "mcp" && mcpError && (
                <span className="rail-alert-dot" title={mcpError} />
              )}
            </button>
          ))}
        </div>

        <div className="rail-group">
          {config?.provider_mode === "mock" && (
            <button
              type="button"
              className="mock-chip"
              title="Every reply is invented by the mock engine. Click to change it in Settings."
              onClick={() => setActiveTab("settings")}
            >
              Mock
            </button>
          )}
          <button
            type="button"
            className="rail-btn icon-only tactile-press"
            title={theme === "dark" ? "Switch to light" : "Switch to dark"}
            aria-label={theme === "dark" ? "Switch to light" : "Switch to dark"}
            onClick={toggleTheme}
          >
            <span className={`theme-icon-wrap sun ${theme === "dark" ? "hidden" : ""}`}>
              <IconSun size={15} />
            </span>
            <span className={`theme-icon-wrap moon ${theme === "light" ? "hidden" : ""}`}>
              <IconMoon size={15} />
            </span>
          </button>
          <button
            type="button"
            title="Settings"
            aria-current={activeTab === "settings" ? "page" : undefined}
            className={`rail-btn tactile-press ${activeTab === "settings" ? "active" : ""}`}
            onClick={() => setActiveTab("settings")}
          >
            <IconSettings size={16} />
            <span className="rail-label">Settings</span>
          </button>
        </div>
      </nav>

      <aside
        className="mission-sidebar"
        aria-label="Mission control sidebar"
      >
        {/* Top-Left Voice Director Dock */}
        <div
          className="voice-dock-card"
          role="button"
          tabIndex={0}
          onClick={() => setVoicePopoverOpen(!voicePopoverOpen)}
          onKeyDown={onActivate(() => setVoicePopoverOpen(!voicePopoverOpen))}
        >
          <div className={`voice-orb status-${voice.status} ${voiceMuted ? "muted" : ""}`}>
            <div className="voice-wave" aria-hidden="true">
              <span />
              <span />
              <span />
              <span />
            </div>
          </div>

          <div className="voice-dock-meta">
            <div className="voice-dock-title">
              <span>Voice</span>
            </div>
            <div className="voice-dock-status">
              {voice.status === "listening"
                ? "Listening..."
                : voice.status === "speaking"
                  ? "Speaking..."
                  : voiceBusy
                    ? "Working on it..."
                    : voiceMuted
                      ? "Muted"
                      : "Talk or type"}
            </div>
          </div>

          <div className="voice-dock-actions">
            {(voice.status === "listening" || voice.status === "speaking" || voiceBusy) && (
              <button
                type="button"
                className="kbd-chip"
                title={voice.status === "listening" ? "Throw away what you said (Esc)" : undefined}
                onClick={(e) => {
                  e.stopPropagation();
                  void voiceStopSpeaking();
                }}
              >
                {voice.status === "listening" ? "Cancel" : "Stop"}
              </button>
            )}
            {voice.status !== "speaking" && !voiceBusy && (
              <button
                type="button"
                className="kbd-chip"
                title={`Talk: ⌃Space here${
                  config?.voice_shortcut ? `, ${config.voice_shortcut} from any app` : ""
                }`}
                onClick={(e) => {
                  e.stopPropagation();
                  void voiceTogglePushToTalk();
                }}
              >
                {voice.status === "listening" ? "Send" : "⌃Space"}
              </button>
            )}
            <button
              type="button"
              className={`icon-mini-btn ${voiceMuted ? "muted" : ""}`}
              title={voiceMuted ? "Unmute announcements" : "Mute announcements"}
              aria-label={voiceMuted ? "Unmute announcements" : "Mute announcements"}
              onClick={(e) => {
                e.stopPropagation();
                toggleVoiceMuted();
              }}
            >
              {voiceMuted ? <IconVolumeOff size={13} /> : <IconVolume size={13} />}
            </button>
          </div>
        </div>

        {/* Quick Search (⌘K) */}
        <div className="sidebar-search-wrap">
          <span className="sidebar-search-icon">
            <IconSearch size={13} />
          </span>
          <input
            ref={searchRef}
            type="text"
            className="sidebar-search-input"
            placeholder="Search all chats and models..."
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Escape" || !searchQuery || e.nativeEvent.isComposing) return;
              // Nothing else that Escape would close or stop
              e.preventDefault();
              setSearchQuery("");
            }}
          />
          <span className="kbd-chip sidebar-search-kbd">{searchQuery ? "esc" : "⌘K"}</span>
        </div>

        {/* Scrollable Middle Region */}
        <div className="sidebar-scroll-body scroll-hidden">
          <section aria-label="Models">
            <div className="section-header">
              <span className="section-label">Models</span>
              <button
                type="button"
                className="icon-mini-btn"
                title="Refresh local models"
                onClick={() => refreshModels()}
              >
                <IconRefresh size={12} />
              </button>
            </div>

            <div className="model-pool-list">
              {models.length === 0 && (
                <div className="chat-empty-hint">
                  <span>
                    {engineHealth === "waking_engine"
                      ? "Starting LM Studio..."
                      : engineHealth === "offline"
                        ? "LM Studio isn't reachable"
                        : modelsPending
                          ? "Looking for your models..."
                          : "No models installed"}
                  </span>
                </div>
              )}
              {shownModels.map((model) => {
                const isLoaded = model.state === "loaded";
                const isBusy =
                  model.state === "loading" || model.state === "unloading";
                const isInspected = inspectedModelId === model.id;
                const isPinned = modelPins.includes(model.id);
                const needs = neededGb(model, defaultContext(model, config));
                const exceedsFree =
                  !isLoaded && memory !== null && needs > memory.free_for_models_gb;

                return (
                  <div
                    key={model.id}
                    role="button"
                    tabIndex={0}
                    className={`model-row ${isLoaded ? "loaded" : ""} ${isInspected ? "inspected" : ""}`}
                    onClick={() => openInspector(model.id)}
                    onKeyDown={onActivate(() => openInspector(model.id))}
                  >
                    <div className={`model-family-badge ${model.family}`}>
                      {familyMonogram(model.family)}
                    </div>

                    <div className="model-row-info">
                      <div className="model-row-name">{model.display_name}</div>
                      <div className="model-row-sub">
                        <span>{model.size_gb.toFixed(1)} GB</span>
                        <span>·</span>
                        <span>
                          {model.state === "loading"
                            ? model.load_progress_pct > 0
                              ? `Loading ${Math.round(model.load_progress_pct)}%`
                              : "Loading..."
                            : model.state === "unloading"
                              ? "Unloading..."
                              : exceedsFree
                                ? "Needs memory"
                                : model.quantization}
                        </span>
                      </div>
                    </div>

                    <button
                      type="button"
                      className="model-row-pin-btn"
                      aria-pressed={isPinned}
                      aria-label={`Keep ${model.display_name} in this list`}
                      title={isPinned ? "Remove from this list" : "Keep in this list"}
                      onClick={(e) => {
                        e.stopPropagation();
                        togglePinModel(model.id);
                      }}
                    >
                      <IconPin size={12} filled={isPinned} />
                    </button>
                    <button
                      type="button"
                      role="switch"
                      aria-checked={isLoaded}
                      aria-label={`Keep ${model.display_name} loaded`}
                      title={
                        exceedsFree
                          ? `Needs about ${needs} GB, and ${memory?.free_for_models_gb.toFixed(1)} GB is free`
                          : isLoaded
                            ? "Unload it and free its memory"
                            : "Load it into memory"
                      }
                      className={`pill-toggle ${isLoaded ? "on" : ""} ${isBusy ? "busy" : ""} ${exceedsFree ? "blocked" : ""}`}
                      disabled={isBusy}
                      onClick={(e) => {
                        e.stopPropagation();
                        void toggleModelLoaded(model.id);
                      }}
                    />

                    {model.state === "loading" && (
                      <div className="model-load-progress-bar">
                        <div
                          className={`model-load-progress-fill ${model.load_progress_pct > 0 ? "" : "unknown"}`}
                          style={{ width: `${model.load_progress_pct || 30}%` }}
                        />
                      </div>
                    )}
                  </div>
                );
              })}
              {models.length > shownModels.length && (
                <button
                  type="button"
                  className="load-older-btn"
                  onClick={() => setActiveTab("models")}
                >
                  {q
                    ? "All models"
                    : shownModels.length
                      ? `${models.length - shownModels.length} more`
                      : `None pinned, ${models.length} installed`}
                </button>
              )}
            </div>
          </section>

          {/* SINGLE UNIFIED CHATS LIST (PINNABLE AT TOP, NO ACTIVE/HISTORY SPLIT) */}
          <section aria-label="Chats">
            <div className="section-header">
              <span className="section-label">
                Chats{liveRunCount > 0 && ` · ${liveRunCount} running`}
                {waitingCount > 0 && ` · ${waitingCount} waiting`}
              </span>
              <button
                type="button"
                className={newChatText ? "new-chat-draft" : "icon-mini-btn"}
                title={newChatText ? "Go on with the text for a new chat" : "Start new local chat"}
                aria-label="New chat"
                onClick={() => startNewChat(null)}
              >
                <IconPlus size={12} />
                {newChatText && <span>draft</span>}
              </button>
            </div>

            {dualPair && (
              <div className="dual-split-group">
                <div className="dual-group-header">
                  <span className="dual-group-badge">
                    <IconSplit size={10} />
                    <span>Side by side</span>
                  </span>
                  <button
                    type="button"
                    className="dual-unsplit-btn"
                    title="Show only one"
                    onClick={() => closeSplit()}
                  >
                    <IconClose size={11} />
                  </button>
                </div>
                <div className="dual-group-items">
                  {renderChatRow(dualPair[0], { inDualGroup: true })}
                  {renderChatRow(dualPair[1], { inDualGroup: true })}
                </div>
              </div>
            )}

            {orderedChats.length > 0 ? (
              <div className="chat-list">
                {chatRows}
              </div>
            ) : !dualPair ? (
              <div className="chat-empty-hint">
                <span>{q ? "No chats match" : "No chats yet"}</span>
              </div>
            ) : null}

            {hasOlderChats && !q && (
              <button
                type="button"
                className="load-older-btn"
                onClick={() => void loadOlderChats()}
              >
                Load older chats
              </button>
            )}
          </section>
        </div>

        {/* Isolated Live Inference Strip + Apple Activity Monitor Memory Pressure Graph */}
        <footer className="telemetry-footer">
          <InferenceStrip />

          <div
            className={`memory-meter-block clickable ${memoryPopoverOpen ? "open" : ""}`}
            role="button"
            tabIndex={0}
            onClick={() => setMemoryPopoverOpen(!memoryPopoverOpen)}
            onKeyDown={onActivate(() => setMemoryPopoverOpen(!memoryPopoverOpen))}
            title="What uses the memory, and which models are loaded"
          >
            <div className="memory-meter-row">
              <span className="memory-meter-label">
                Memory
                <span className={`pressure-state-label tone-${pressureTone}`}>
                  {pressureTone === "crit"
                    ? "Nearly full"
                    : pressureTone === "warn"
                      ? "Getting full"
                      : "Fine"}
                </span>
              </span>
              <span className="memory-meter-value">
                {memory
                  ? `${memory.used_gb.toFixed(1)} / ${memory.total_system_gb.toFixed(0)} GB`
                  : "—"}
              </span>
            </div>

            <div className={`memory-pressure-well tone-${pressureTone}`}>
              <svg
                className="memory-pressure-svg"
                viewBox={`0 0 ${pressureGraph.W} ${pressureGraph.H}`}
                preserveAspectRatio="none"
                aria-label="Memory pressure over the last minutes"
              >
                <defs>
                  <linearGradient id="memPressureGrad" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0%" stopColor="var(--pressure-grad-top)" />
                    <stop offset="100%" stopColor="var(--pressure-grad-bot)" />
                  </linearGradient>
                </defs>
                <line x1="0" y1="12" x2="240" y2="12" className="mp-grid-line" strokeDasharray="2 3" />
                <line x1="0" y1="24" x2="240" y2="24" className="mp-grid-line" strokeDasharray="2 3" />
                <line x1="60" y1="0" x2="60" y2="36" className="mp-grid-line" />
                <line x1="120" y1="0" x2="120" y2="36" className="mp-grid-line" />
                <line x1="180" y1="0" x2="180" y2="36" className="mp-grid-line" />
                <line x1="0" y1="35.5" x2="240" y2="35.5" className="mp-baseline" />

                <path d={pressureGraph.areaD} fill="url(#memPressureGrad)" />
                <path
                  d={pressureGraph.lineD}
                  fill="none"
                  className="mp-stroke"
                  vectorEffect="non-scaling-stroke"
                />
                <circle
                  cx={pressureGraph.W - 2}
                  cy={pressureGraph.lastY}
                  r="2.3"
                  className="mp-head-dot"
                />
              </svg>
            </div>

            <div className="memory-sub-row">
              <span>
                {memory
                  ? `${memory.free_for_models_gb.toFixed(1)} GB free for local models`
                  : ""}
              </span>
              <span>
                {memory
                  ? memory.is_mock_budget
                    ? `Host ${memory.host_total_gb.toFixed(0)} GB`
                    : `Swap ${memory.swap_used_gb.toFixed(1)} GB`
                  : ""}
              </span>
            </div>
          </div>

          <div className="engine-footer-line">
            <span className="health-pill" title={engineDetail}>
              <span className={`health-dot ${engineHealth}`} />
              <span>
                {engineHealth === "mock_mode"
                  ? "Mock mode"
                  : engineHealth === "healthy"
                    ? "LM Studio ready"
                    : engineHealth === "waking_engine"
                      ? "Starting LM Studio..."
                      : "LM Studio is offline"}
              </span>
            </span>

            {config?.provider_mode === "mock" ? (
              <button
                type="button"
                className="kbd-chip"
                title="Open Dev Simulator (Cmd+Shift+D)"
                onClick={toggleDevSimulator}
              >
                ⌘⇧D Sim
              </button>
            ) : (
              <span className="vram-val">
                {memory ? `${memory.loaded_model_count} loaded` : ""}
              </span>
            )}
          </div>
        </footer>
      </aside>

      <VoicePopover />
      <MemoryPopover />
    </>
  );
};
