import React, { useEffect, useRef } from "react";
import { ComposerDock } from "./components/ComposerDock/ComposerDock";
import { DevSimulator } from "./components/DevSimulator/DevSimulator";
import { DiffDrawer } from "./components/DiffViewer/DiffDrawer";
import { ModelInspector } from "./components/ModelInspector/ModelInspector";
import { AnswerStatus } from "./components/AnswerStatus";
import { KeysPanel } from "./components/KeysPanel";
import { Notices } from "./components/Notices";
import { Sidebar } from "./components/Sidebar/Sidebar";
import { Stage } from "./components/Stage/Stage";
import { api } from "./api";
import {
  composerTarget,
  isBusyStatus,
  isSplitView,
  markModelTurnedOff,
  useCockpitStore,
} from "./store/useCockpitStore";

export const App: React.FC = () => {
  const bootstrap = useCockpitStore((s) => s.bootstrap);
  const backdrop = useCockpitStore((s) => s.backdrop);
  // Only a chat has a message box. On the start page and in a split view the stage puts it in its
  // place
  const showComposer = useCockpitStore(
    (s) => s.activeTab === "stream" && Boolean(s.primaryChatId) && !isSplitView(s)
  );
  const sidebarOpen = useCockpitStore((s) => s.sidebarOpen);
  const setSidebarOpen = useCockpitStore((s) => s.setSidebarOpen);
  const openInspector = useCockpitStore((s) => s.openInspector);
  const openDiffReview = useCockpitStore((s) => s.openDiffReview);
  const setVoicePopoverOpen = useCockpitStore((s) => s.setVoicePopoverOpen);
  const setMemoryPopoverOpen = useCockpitStore((s) => s.setMemoryPopoverOpen);
  const setDevSimulatorOpen = useCockpitStore((s) => s.setDevSimulatorOpen);
  const setKeysOpen = useCockpitStore((s) => s.setKeysOpen);
  const toggleDevSimulator = useCockpitStore((s) => s.toggleDevSimulator);
  const voiceTogglePushToTalk = useCockpitStore((s) => s.voiceTogglePushToTalk);
  const cancelRun = useCockpitStore((s) => s.cancelRun);
  const cursorLightRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    void bootstrap();
  }, [bootstrap]);

  // Only moved, never drawn again
  useEffect(() => {
    let rafId = 0;
    let latestX = 0;
    let latestY = 0;
    let active = false;

    const flush = () => {
      rafId = 0;
      const el = cursorLightRef.current;
      if (!el) return;
      el.style.transform = `translate3d(${latestX}px, ${latestY}px, 0)`;
      el.style.opacity = active ? "1" : "0";
    };

    const onMove = (e: PointerEvent) => {
      if (
        document.documentElement.hasAttribute("data-away") ||
        window.matchMedia("(prefers-reduced-motion: reduce)").matches
      ) {
        return;
      }
      latestX = e.clientX;
      latestY = e.clientY;
      active = true;
      if (!rafId) rafId = window.requestAnimationFrame(flush);
    };

    const onLeave = () => {
      active = false;
      if (!rafId) rafId = window.requestAnimationFrame(flush);
    };

    window.addEventListener("pointermove", onMove, { passive: true });
    document.documentElement.addEventListener("pointerleave", onLeave);
    window.addEventListener("blur", onLeave);
    return () => {
      if (rafId) window.cancelAnimationFrame(rafId);
      window.removeEventListener("pointermove", onMove);
      document.documentElement.removeEventListener("pointerleave", onLeave);
      window.removeEventListener("blur", onLeave);
    };
  }, []);

  // On empty space macOS's own menu offers "Reload", which would throw away all unsent text
  useEffect(() => {
    if (import.meta.env.DEV) return;
    const onMenu = (e: MouseEvent) => {
      const on = e.target as Element;
      const selected = window.getSelection();
      const onText = selected && !selected.isCollapsed && selected.containsNode(on, true);
      if (!onText && !on.closest("a, input, textarea")) e.preventDefault();
    };
    window.addEventListener("contextmenu", onMenu);
    return () => window.removeEventListener("contextmenu", onMenu);
  }, []);

  // What the window itself reports: seen or not, in front, and requests from the menu bar icon and
  // the show/hide shortcut
  useEffect(() => {
    const store = useCockpitStore.getState;
    const onVisible = () => void api.setOnScreen(!document.hidden).catch(() => {});
    // Beside other windows the backdrop stands still: moving it costs power all day
    const away = (isAway: boolean) => document.documentElement.toggleAttribute("data-away", isAway);
    const onBlur = () => away(true);
    const onFocus = () => {
      away(false);
      store().windowFocused();
      void api
        .reducesTransparency()
        .then((reduced) => {
          document.documentElement.toggleAttribute("data-reduce-transparency", reduced);
        })
        .catch(() => {});
    };
    const onSummon = () => {
      // Someone reading a diff wants to go on reading it
      if (!store().activeDiffReview) store().focusComposer();
    };
    const onOpenChat = (e: Event) => void store().openChat((e as CustomEvent<string>).detail);
    const onModelUnloaded = (e: Event) => markModelTurnedOff((e as CustomEvent<string>).detail);
    onVisible();
    onFocus();
    away(!document.hasFocus());
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    window.addEventListener("glassroom:summon", onSummon);
    window.addEventListener("glassroom:open-chat", onOpenChat);
    window.addEventListener("glassroom:model-unloaded", onModelUnloaded);
    return () => {
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("glassroom:summon", onSummon);
      window.removeEventListener("glassroom:open-chat", onOpenChat);
      window.removeEventListener("glassroom:model-unloaded", onModelUnloaded);
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const command = e.metaKey && !e.ctrlKey && !e.altKey;
      const store = useCockpitStore.getState();
      if (command && ["+", "=", "-", "0"].includes(e.key)) {
        e.preventDefault();
        store.changeZoom(e.key === "0" ? 0 : e.key === "-" ? -1 : 1);
      }
      if (command && !e.shiftKey && (e.key === "l" || e.key === "n")) {
        e.preventDefault();
        if (e.key === "n") store.startNewChat(null);
        store.focusComposer();
      }
      if (command && e.key === "/") {
        e.preventDefault();
        setKeysOpen(!store.keysOpen);
      }
      if (e.ctrlKey && !e.metaKey && !e.altKey && e.key === "Tab") {
        e.preventDefault();
        store.stepChat(e.shiftKey ? -1 : 1);
        // Only here: after a click the list would jump under the mouse pointer
        requestAnimationFrame(() =>
          document.querySelector(".chat-row.active")?.scrollIntoView({ block: "nearest" })
        );
      }
      // Escape also ends a character in Japanese or Chinese input
      if (e.key === "Escape" && !e.isComposing && !e.defaultPrevented) {
        const somethingOpen =
          store.keysOpen ||
          store.sidebarOpen ||
          store.inspectedModelId ||
          store.activeDiffReview ||
          store.voicePopoverOpen ||
          store.memoryPopoverOpen ||
          store.devSimulatorOpen;
        const field = (e.target as Element).closest?.("input, textarea, select");
        const target = composerTarget(store);
        if (somethingOpen) {
          setKeysOpen(false);
          setSidebarOpen(false);
          openInspector(null);
          openDiffReview(null);
          if (store.voicePopoverOpen) setVoicePopoverOpen(false);
          setMemoryPopoverOpen(false);
          setDevSimulatorOpen(false);
        } else if (store.voice.status === "listening") {
          void store.voiceStopSpeaking();
        } else if (
          target &&
          (!field || field.closest(".composer-dock")) &&
          isBusyStatus(store.chats.find((c) => c.id === target)?.status ?? "")
        ) {
          void cancelRun(target);
        }
      }
      if ((e.metaKey || e.ctrlKey) && e.key === ".") {
        const st = useCockpitStore.getState();
        const isLive = (id: string | null) => {
          if (!id) return false;
          const status = st.chats.find((c) => c.id === id)?.status ?? "";
          return isBusyStatus(status);
        };
        const liveTargets = [st.primaryChatId, st.secondaryChatId].filter(
          (id, idx, arr): id is string => Boolean(id) && arr.indexOf(id) === idx && isLive(id)
        );
        if (liveTargets.length > 0) {
          e.preventDefault();
          for (const id of liveTargets) {
            void cancelRun(id);
          }
        }
      }
      if (command && e.key === ",") {
        e.preventDefault();
        store.setActiveTab("settings");
      }
      if (command && e.key === "\\") {
        e.preventDefault();
        setSidebarOpen(!store.sidebarOpen);
      }
      if ((e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === "d") {
        e.preventDefault();
        toggleDevSimulator();
      }
      if (e.ctrlKey && !e.metaKey && e.code === "Space") {
        e.preventDefault();
        void voiceTogglePushToTalk();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    setSidebarOpen,
    openInspector,
    openDiffReview,
    setVoicePopoverOpen,
    setMemoryPopoverOpen,
    setDevSimulatorOpen,
    setKeysOpen,
    toggleDevSimulator,
    voiceTogglePushToTalk,
    cancelRun,
  ]);

  return (
    <div className={`cockpit-shell ${sidebarOpen ? "sidebar-open" : ""}`}>
      <div className="window-drag-strip" data-tauri-drag-region />

      {backdrop !== "clear" && (
        <div className={`stage-backdrop preset-${backdrop}`} aria-hidden="true">
          <div className="blob blob-1" />
          <div className="blob blob-2" />
          <div className="blob blob-3" />
        </div>
      )}
      <div className="window-veil" aria-hidden="true" />
      <div ref={cursorLightRef} className="cursor-light" aria-hidden="true" />

      <Sidebar />
      {sidebarOpen && (
        <div
          className="sidebar-scrim"
          onClick={() => setSidebarOpen(false)}
          aria-hidden="true"
        />
      )}

      <main className="main-stage">
        <Stage />
        {showComposer && <ComposerDock />}
      </main>

      <ModelInspector />
      <DiffDrawer />
      <DevSimulator />
      <KeysPanel />

      <Notices />
      <AnswerStatus />
    </div>
  );
};

export default App;
