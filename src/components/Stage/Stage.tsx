import React, { useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { SAFE_CLARITY, boxChat, isSplitView, useCockpitStore } from "../../store/useCockpitStore";
import type { BackdropPreset, CloseAction, ProviderMode } from "../../types";
import { ComposerDock } from "../ComposerDock/ComposerDock";
import { WriteHere } from "../ComposerDock/WriteHere";
import { FoldersView } from "../FoldersView/FoldersView";
import { McpView } from "../Settings/McpView";
import { Upkeep } from "../Settings/Upkeep";
import { WorkflowSettings } from "../Settings/WorkflowSettings";
import { ModelsView } from "../ModelsView/ModelsView";
import { StartPage } from "./StartPage";
import { StreamPane } from "./StreamPane";

/** `prod_m5max_128gb` is called "128 GB Mac" */
const presetName = (key: string) => {
  const gb = /_(\d+)gb$/.exec(key)?.[1];
  return gb ? `${gb} GB Mac` : key;
};

export const Stage: React.FC = () => {
  const {
    activeTab,
    primaryChatId,
    secondaryChatId,
    splitRatio,
    setSplitRatio,
    memory,
    config,
    lmsEnv,
    backdrop,
    setBackdrop,
    setProviderMode,
    updateConfig,
  } = useCockpitStore(
    useShallow((s) => ({
      activeTab: s.activeTab,
      primaryChatId: s.primaryChatId,
      secondaryChatId: s.secondaryChatId,
      splitRatio: s.splitRatio,
      setSplitRatio: s.setSplitRatio,
      memory: s.memory,
      config: s.config,
      lmsEnv: s.lmsEnv,
      backdrop: s.backdrop,
      setBackdrop: s.setBackdrop,
      setProviderMode: s.setProviderMode,
      updateConfig: s.updateConfig,
    }))
  );

  const writingTo = useCockpitStore(boxChat);
  const splitContainerRef = useRef<HTMLDivElement | null>(null);
  const [draggingSplit, setDraggingSplit] = useState(false);
  const glass = useCockpitStore((s) => s.glass);
  const setGlass = useCockpitStore((s) => s.setGlass);
  const clarity = useCockpitStore((s) => s.clarity);
  const setClarity = useCockpitStore((s) => s.setClarity);

  const startSplitDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    const container = splitContainerRef.current;
    if (!container) return;
    const handleEl = e.currentTarget;
    handleEl.setPointerCapture(e.pointerId);
    setDraggingSplit(true);

    const rect = container.getBoundingClientRect();
    // On a narrow window the panes are stacked, so the divider moves up and down
    const stacked = window.getComputedStyle(container).flexDirection === "column";
    let latestRatio = splitRatio;
    let rafId: number | null = null;

    const onMove = (moveEvt: PointerEvent) => {
      const rel = stacked
        ? (moveEvt.clientY - rect.top) / Math.max(1, rect.height)
        : (moveEvt.clientX - rect.left) / Math.max(1, rect.width);
      latestRatio = Math.max(0.14, Math.min(0.86, rel));
      if (rafId === null) {
        rafId = requestAnimationFrame(() => {
          rafId = null;
          // Update CSS custom property once per ProMotion frame (0 React re-renders!)
          container.style.setProperty("--split-pct", `${(latestRatio * 100).toFixed(2)}%`);
        });
      }
    };

    const onUp = (upEvt: PointerEvent) => {
      if (rafId !== null) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
      if (handleEl.hasPointerCapture(upEvt.pointerId)) {
        handleEl.releasePointerCapture(upEvt.pointerId);
      }
      setDraggingSplit(false);
      setSplitRatio(latestRatio, true);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  if (activeTab === "folders") {
    return <FoldersView />;
  }

  if (activeTab === "models") {
    return <ModelsView />;
  }

  if (activeTab === "settings") {
    return (
      <div className="stage-content scroll-hidden">
        <div className="cockpit-hero" style={{ marginTop: 18 }}>
          <div>
            <h1 className="hero-title" style={{ fontSize: 24 }}>
              Settings
            </h1>
          </div>

          <div className="stage-cards-grid">
            <WorkflowSettings />

            <div className="stage-glass-card">
              <div className="stage-card-title">Answers From</div>
              <div className="stage-card-desc">
                Made-up answers are for trying the app without a model. LM Studio runs your own.
              </div>
              <div style={{ display: "flex", gap: 8, marginTop: 8 }}>
                {(["mock", "live"] as ProviderMode[]).map((mode) => (
                  <button
                    key={mode}
                    type="button"
                    className="kbd-chip"
                    style={{
                      padding: "5px 12px",
                      fontWeight: 600,
                      borderColor:
                        config?.provider_mode === mode ? "var(--accent-sage)" : undefined,
                      color:
                        config?.provider_mode === mode ? "var(--accent-sage)" : undefined,
                    }}
                    onClick={() => setProviderMode(mode)}
                  >
                    {mode === "mock" ? "Made-up answers" : "LM Studio"}
                  </button>
                ))}
              </div>
            </div>

            <div className="stage-glass-card">
              <div className="stage-card-title">When You Close the Window</div>
              <div className="stage-card-desc">
                Agents can only reach your models while GLASSROOM runs.
              </div>
              <div style={{ display: "flex", gap: 8, marginTop: 8 }}>
                {(["hide", "quit"] as CloseAction[]).map((action) => (
                  <button
                    key={action}
                    type="button"
                    className="kbd-chip"
                    style={{
                      padding: "5px 12px",
                      fontWeight: 600,
                      borderColor:
                        config?.close_action === action ? "var(--accent-sage)" : undefined,
                      color:
                        config?.close_action === action ? "var(--accent-sage)" : undefined,
                    }}
                    onClick={() => updateConfig({ close_action: action })}
                  >
                    {action === "hide" ? "Keep running" : "Quit"}
                  </button>
                ))}
              </div>
            </div>

            <div className="stage-glass-card">
              <div className="stage-card-title">Show Two Running Chats Side by Side</div>
              <div className="stage-card-desc">
                When a second one starts while you read the first, if the window is wide enough for both.
              </div>
              <div style={{ display: "flex", gap: 8, marginTop: 8 }}>
                <button
                  type="button"
                  role="switch"
                  aria-checked={Boolean(config?.auto_split_on_concurrent)}
                  aria-label="Show two running chats side by side"
                  className={`pill-toggle ${config?.auto_split_on_concurrent ? "on" : ""}`}
                  onClick={() =>
                    updateConfig({
                      auto_split_on_concurrent: !config?.auto_split_on_concurrent,
                    })
                  }
                />
                <span style={{ fontSize: 12, color: "var(--ink-secondary)" }}>
                  {config?.auto_split_on_concurrent ? "By itself" : "Only when you choose it"}
                </span>
              </div>
            </div>

            <div className="stage-glass-card">
              <div className="stage-card-title">Native macOS Liquid Glass Clarity</div>
              <div className="stage-card-desc">
                How much of your wallpaper shows through the window. Below, Apple&apos;s own glass material for the whole window.
              </div>
              <label className="setting-row stacked">
                <span className="setting-text">
                  <span className="setting-label">Clarity: {clarity}%</span>
                  <span className={`setting-hint ${clarity > SAFE_CLARITY ? "warn" : ""}`}>
                    {clarity > SAFE_CLARITY
                      ? `Above ${SAFE_CLARITY}% text can be hard to read on some wallpapers.`
                      : "Text stays readable on any wallpaper."}
                  </span>
                </span>
                <input
                  type="range"
                  className="ctx-slider"
                  aria-label="Clarity"
                  min={0}
                  max={100}
                  step={5}
                  value={clarity}
                  onChange={(e) => setClarity(Number(e.target.value))}
                />
              </label>
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 8 }}>
                {(
                  [
                    ["clear", "Clear (Default)"],
                    ["dock", "Dock Crystal"],
                    ["control_center", "Control Center"],
                    ["regular", "Regular Frosted"],
                  ] as const
                ).map(([id, label]) => (
                  <button
                    key={id}
                    type="button"
                    className="kbd-chip"
                    style={{
                      padding: "5px 10px",
                      fontWeight: 600,
                      borderColor: glass.variant === id ? "var(--accent-sage)" : undefined,
                      color: glass.variant === id ? "var(--accent-sage)" : undefined,
                    }}
                    aria-pressed={glass.variant === id}
                    onClick={() => setGlass({ variant: id })}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <div style={{ display: "flex", gap: 14, flexWrap: "wrap", marginTop: 10 }}>
                <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 11.5, cursor: "pointer" }}>
                  <input
                    type="checkbox"
                    checked={glass.keepVibrant}
                    onChange={(e) => setGlass({ keepVibrant: e.target.checked })}
                  />
                  <span>Keep clear when unfocused</span>
                </label>
                <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 11.5, cursor: "pointer" }}>
                  <input
                    type="checkbox"
                    checked={glass.scrim}
                    onChange={(e) => setGlass({ scrim: e.target.checked })}
                  />
                  <span>Adaptive contrast scrim</span>
                </label>
              </div>
            </div>

            <div className="stage-glass-card">
              <div className="stage-card-title">Presets for Your Mac</div>
              <div className="stage-card-desc">
                Sets all values under “This Mac” at once. GLASSROOM chose one when it first started.
              </div>
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 8 }}>
                {Object.entries(config?.profiles ?? {}).map(([profileKey, prof]) => {
                  const active = config?.active_profile === profileKey;
                  return (
                    <button
                      key={profileKey}
                      type="button"
                      className="kbd-chip"
                      style={{
                        padding: "5px 10px",
                        fontWeight: 600,
                        borderColor: active ? "var(--accent-sage)" : undefined,
                        color: active ? "var(--accent-sage)" : undefined,
                      }}
                      onClick={() => void updateConfig({ active_profile: profileKey })}
                    >
                      {presetName(profileKey)} ({prof.metal_budget_gb} GB for models)
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="stage-glass-card">
              <div className="stage-card-title">Glass Backdrop Mode</div>
              <div className="stage-card-desc">
                Pure Clear Glass lets macOS desktop translucency shine through with zero color tint.
              </div>
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 8 }}>
                {(
                  [
                    ["clear", "Pure Clear"],
                    ["mesh", "Soft Mesh"],
                    ["ocean", "Ocean"],
                    ["daylight", "Daylight"],
                  ] as [BackdropPreset, string][]
                ).map(([id, label]) => (
                  <button
                    key={id}
                    type="button"
                    className="kbd-chip"
                    style={{
                      padding: "5px 10px",
                      borderColor: backdrop === id ? "var(--accent-sage)" : undefined,
                      color: backdrop === id ? "var(--accent-sage)" : undefined,
                    }}
                    onClick={() => setBackdrop(id)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            <div className="stage-glass-card">
              <div className="stage-card-title">LM Studio on This Mac</div>
              <div
                className="stage-card-desc"
                style={{ fontFamily: "var(--font-mono)", fontSize: 11 }}
              >
                {lmsEnv?.lms_path ?? "Not found"}
              </div>
              <div style={{ display: "flex", gap: 6, marginTop: 6 }}>
                <span className="kbd-chip">
                  Preset: {presetName(config?.active_profile ?? "")}
                </span>
                <span className="kbd-chip">
                  Memory: {memory ? `${memory.host_total_gb.toFixed(0)} GB` : "—"}
                </span>
              </div>
            </div>

            <Upkeep />
          </div>
        </div>
      </div>
    );
  }

  if (activeTab === "mcp") {
    return <McpView />;
  }

  // CHATS CANVAS: DRAGGABLE DUAL SPLIT-VIEW WHEN TWO CHATS ARE PAIRED
  if (primaryChatId && secondaryChatId && isSplitView({ primaryChatId, secondaryChatId })) {
    const boxFor = (chatId: string) =>
      writingTo === chatId ? <ComposerDock /> : <WriteHere chatId={chatId} />;
    return (
      <div
        ref={splitContainerRef}
        className={`split-stage-container ${draggingSplit ? "dragging" : ""}`}
        style={{ "--split-pct": `${(splitRatio * 100).toFixed(2)}%` } as React.CSSProperties}
      >
        <div
          className="split-pane-slot"
          data-chat={primaryChatId}
          style={{ flex: "0 0 calc(var(--split-pct, 50%) - 7px)" }}
        >
          <StreamPane chatId={primaryChatId} isSplit paneRole="left" />
          {boxFor(primaryChatId)}
        </div>

        <div
          className={`split-drag-handle ${draggingSplit ? "active" : ""}`}
          role="separator"
          tabIndex={0}
          aria-orientation="vertical"
          aria-valuemin={14}
          aria-valuemax={86}
          aria-valuenow={Math.round(splitRatio * 100)}
          aria-label="Resize split panes (drag or use arrow keys, double-click or press 0 for 50/50)"
          title="Drag to focus one view · Double-click for 50/50"
          onPointerDown={startSplitDrag}
          onDoubleClick={() => setSplitRatio(0.5, true)}
          onKeyDown={(e) => {
            if (e.key === "ArrowLeft" || e.key === "ArrowUp") {
              e.preventDefault();
              setSplitRatio(Math.max(0.14, splitRatio - 0.04), true);
            } else if (e.key === "ArrowRight" || e.key === "ArrowDown") {
              e.preventDefault();
              setSplitRatio(Math.min(0.86, splitRatio + 0.04), true);
            } else if (e.key === "0" || e.key === "Enter") {
              e.preventDefault();
              setSplitRatio(0.5, true);
            }
          }}
        >
          <span className="split-drag-pill" />
        </div>

        <div
          className="split-pane-slot"
          data-chat={secondaryChatId}
          style={{ flex: "0 0 calc(100% - var(--split-pct, 50%) - 7px)" }}
        >
          <StreamPane chatId={secondaryChatId} isSplit paneRole="right" />
          {boxFor(secondaryChatId)}
        </div>
      </div>
    );
  }

  // CHATS CANVAS: SINGLE PANE
  if (primaryChatId) {
    return (
      <div className="single-stage-container">
        <StreamPane chatId={primaryChatId} isSplit={false} />
      </div>
    );
  }

  return <StartPage />;
};
