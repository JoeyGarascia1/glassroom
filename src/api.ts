import { invoke, Channel } from "@tauri-apps/api/core";
import type {
  ActiveRunSummary,
  AppConfig,
  AppEvent,
  BootstrapState,
  ChatDetail,
  ChatRecord,
  DroppedFile,
  LinkedWorkspaceInfo,
  MemoryBreakdown,
  Mark,
  MemorySnapshot,
  ModelInfo,
  ProviderMode,
  Reasoning,
  ShopModelItem,
  ShortcutErrors,
  StartTurnRequest,
  StartedTurn,
  TestSet,
  VoiceDirectorSnapshot,
  VoiceInteraction,
  WorkspaceDiffSummary,
  WaitsFor,
} from "./types";

const isTauriRuntime = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const api = {
  isTauri: isTauriRuntime,

  async getBootstrapState(): Promise<BootstrapState> {
    if (!isTauriRuntime()) {
      return fallbackBrowserBootstrap();
    }
    return invoke<BootstrapState>("get_bootstrap_state");
  },

  async listModels(): Promise<ModelInfo[]> {
    if (!isTauriRuntime()) return fallbackBrowserBootstrap().models;
    return invoke<ModelInfo[]>("list_models");
  },

  async loadModel(modelId: string, contextLength?: number): Promise<ModelInfo[]> {
    if (!isTauriRuntime()) return fallbackBrowserBootstrap().models;
    return invoke<ModelInfo[]>("load_model", {
      modelId,
      contextLength: contextLength ?? null,
    });
  },

  /** Loads the model the user is about to write to, if there is room for it */
  async warmModel(modelId: string): Promise<boolean> {
    if (!isTauriRuntime()) return false;
    return invoke<boolean>("warm_model", { modelId });
  },

  async unloadModel(modelId: string): Promise<ModelInfo[]> {
    if (!isTauriRuntime()) return fallbackBrowserBootstrap().models;
    return invoke<ModelInfo[]>("unload_model", { modelId });
  },

  async setProviderMode(mode: ProviderMode): Promise<BootstrapState> {
    if (!isTauriRuntime()) {
      const state = fallbackBrowserBootstrap();
      state.config.provider_mode = mode;
      return state;
    }
    return invoke<BootstrapState>("set_provider_mode", { mode });
  },

  async getMemorySnapshot(): Promise<MemorySnapshot> {
    if (!isTauriRuntime()) return fallbackBrowserBootstrap().memory;
    return invoke<MemorySnapshot>("get_memory_snapshot");
  },

  async getMemoryBreakdown(): Promise<MemoryBreakdown> {
    return invoke<MemoryBreakdown>("get_memory_breakdown");
  },

  async searchModelShop(source: string, query: string, newest: boolean): Promise<ShopModelItem[]> {
    return invoke<ShopModelItem[]>("search_model_shop", {
      source,
      query: query.trim() || null,
      newest,
    });
  },

  /** Returns once the download has started; progress arrives as `download_progress` events. */
  async downloadShopModel(item: ShopModelItem): Promise<void> {
    await invoke("download_shop_model", { item });
  },

  async downloadSttModel(): Promise<void> {
    await invoke("download_stt_model");
  },

  async downloadTtsModel(): Promise<void> {
    await invoke("download_tts_model");
  },

  /** Tries again to start or reach LM Studio; the result arrives as events. */
  async wakeEngine(): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("wake_engine");
  },

  /** `settings` is the text the user saw in `blocked`. */
  async trustWorkspace(repoPath: string, settings: string): Promise<void> {
    await invoke("trust_workspace", { repoPath, settings });
  },

  async openExternalUrl(url: string): Promise<void> {
    if (!isTauriRuntime()) {
      window.open(url, "_blank", "noopener,noreferrer");
      return;
    }
    await invoke("open_external_url", { url });
  },

  async markAnswer(messageId: string, mark: Mark | null): Promise<void> {
    await invoke("mark_answer", { messageId, mark });
  },

  async saveTest(messageId: string): Promise<void> {
    await invoke("save_test", { messageId });
  },

  async getTestSet(): Promise<TestSet> {
    if (!isTauriRuntime()) return { running: null, cases: [] };
    return invoke<TestSet>("get_test_set");
  },

  /** The files of a job with their text */
  async getTestFiles(
    caseId: string
  ): Promise<{ path: string; lines: [number, number] | null; text: string }[]> {
    return invoke("get_test_files", { caseId });
  },

  async setExpected(caseId: string, expected: string | null): Promise<void> {
    await invoke("set_expected", { caseId, expected });
  },

  async deleteTest(caseId: string): Promise<void> {
    await invoke("delete_test", { caseId });
  },

  async markTestRun(runId: string, mark: Mark | null): Promise<void> {
    await invoke("mark_test_run", { runId, mark });
  },

  async useTestForTraining(caseId: string, yes: boolean): Promise<void> {
    await invoke("use_test_for_training", { caseId, yes });
  },

  /** Every job for comparing models, or one test; the answers arrive as `test_set_updated` events.
   *  With `level` all of them think that much. */
  async runTests(modelId: string, caseId: string | null, level: Reasoning | null): Promise<void> {
    await invoke("run_tests", { modelId, caseId, level });
  },

  /** Adds the jobs in the text of an exported file: all of them, or none if one can't be read */
  async importTests(text: string): Promise<{ added: number; already_there: number }> {
    return invoke("import_tests", { text });
  },

  async stopTests(): Promise<void> {
    await invoke("stop_tests");
  },

  /** Writes the test set to Downloads and returns the file's name */
  async exportTests(): Promise<string> {
    return invoke<string>("export_tests");
  },

  /** The day of the newest backup, as YYYY-MM-DD */
  async lastBackup(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return invoke<string | null>("last_backup");
  },

  async openAppFolder(folder: "logs" | "backups"): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("open_app_folder", { folder });
  },

  async shortcutErrors(): Promise<ShortcutErrors> {
    if (!isTauriRuntime()) return { voice: null, summon: null };
    return invoke<ShortcutErrors>("shortcut_errors");
  },

  /** Whether any part of the window can be seen; hidden, it is sent fewer updates */
  async setOnScreen(visible: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("set_on_screen", { visible });
  },

  async setTextZoom(level: number): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("set_text_zoom", { level });
  },

  /** The macOS setting, which WebKit doesn't pass on to pages */
  async reducesTransparency(): Promise<boolean> {
    if (!isTauriRuntime()) return false;
    return invoke<boolean>("reduces_transparency");
  },

  /** Hands over a file the user chose. Its text waits in the backend, like that of a dropped one. */
  async addFile(name: string, content: Uint8Array): Promise<DroppedFile> {
    if (!isTauriRuntime()) {
      return { id: crypto.randomUUID(), path: name, tokens: Math.ceil(content.length / 4) };
    }
    return invoke<DroppedFile>("add_file", content, {
      headers: { "x-file-name": encodeURIComponent(name) },
    });
  },

  /** The uncommitted changes of a project as a file for the next message. */
  async attachChanges(repoPath: string): Promise<DroppedFile> {
    if (!isTauriRuntime()) {
      const name = repoPath.split("/").pop();
      return { id: crypto.randomUUID(), path: `Changes in ${name}.diff`, tokens: 1200 };
    }
    return invoke<DroppedFile>("attach_changes", { repoPath });
  },

  async forgetDropped(ids: string[]): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("forget_dropped", { ids });
  },

  /** Changes only the settings in `change`, so nobody else's are undone. */
  async updateConfig(now: AppConfig, change: Partial<AppConfig>): Promise<AppConfig> {
    if (!isTauriRuntime()) return { ...now, ...change };
    return invoke<AppConfig>("update_config", { change });
  },

  /** `dropped` are the IDs of files the user dropped on the window. */
  async sendChatMessage(req: StartTurnRequest, dropped: string[]): Promise<StartedTurn> {
    return invoke<StartedTurn>("send_chat_message", { req, dropped });
  },

  async cancelRun(chatId: string): Promise<boolean> {
    if (!isTauriRuntime()) return false;
    return invoke<boolean>("cancel_run", { chatId });
  },

  /** One page of chats, newest first. */
  async listChats(offset = 0): Promise<ChatRecord[]> {
    if (!isTauriRuntime()) return [];
    return invoke<ChatRecord[]>("list_chats", { offset });
  },

  /** How many chats each folder has; `null` stands for those without one. */
  async folderCounts(): Promise<[string | null, number][]> {
    if (!isTauriRuntime()) return [];
    return invoke<[string | null, number][]>("folder_counts");
  },

  /** One page of a folder's chats, newest first. `null`: those in none of the `known` folders. */
  async listFolderChats(
    folder: string | null,
    known: string[],
    offset: number
  ): Promise<ChatRecord[]> {
    if (!isTauriRuntime()) return [];
    return invoke<ChatRecord[]>("list_folder_chats", { folder, known, offset });
  },

  /** Searches titles, models, senders and message text across every chat. */
  async searchChats(query: string): Promise<ChatRecord[]> {
    if (!isTauriRuntime()) return [];
    return invoke<ChatRecord[]>("search_chats", { query });
  },

  async getChatDetail(chatId: string): Promise<ChatDetail | null> {
    if (!isTauriRuntime()) return null;
    return invoke<ChatDetail | null>("get_chat_detail", { chatId });
  },

  async deleteChat(chatId: string): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("delete_chat", { chatId });
  },

  async updateChatFolder(chatId: string, folderId: string | null): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("update_chat_folder", { chatId, folderId });
  },

  async renameChat(chatId: string, title: string): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("rename_chat", { chatId, title });
  },

  async getActiveRuns(): Promise<ActiveRunSummary[]> {
    if (!isTauriRuntime()) return [];
    return invoke<ActiveRunSummary[]>("get_active_runs");
  },

  async showModelInFinder(modelId: string): Promise<void> {
    await invoke("show_model_in_finder", { modelId });
  },

  async waitsFor(chatId: string): Promise<WaitsFor | null> {
    if (!isTauriRuntime()) return null;
    return invoke<WaitsFor | null>("waits_for", { chatId });
  },

  async setUiState(key: string, value: unknown): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("set_ui_state", { key, value });
  },

  async simulateScenario(
    scenario: "neon_delegation" | "claude_delegation" | "dual_split" | "tool_error"
  ): Promise<StartedTurn[]> {
    return invoke<StartedTurn[]>("simulate_scenario", { scenario });
  },

  async voiceStartListening(): Promise<VoiceDirectorSnapshot> {
    return invoke<VoiceDirectorSnapshot>("voice_start_listening");
  },

  async voiceStopListening(): Promise<VoiceInteraction> {
    return invoke<VoiceInteraction>("voice_stop_listening");
  },

  async voiceSendDirective(transcript: string): Promise<VoiceInteraction> {
    return invoke<VoiceInteraction>("voice_send_directive", { transcript });
  },

  async voiceSetMuted(muted: boolean): Promise<VoiceDirectorSnapshot> {
    return invoke<VoiceDirectorSnapshot>("voice_set_muted", { muted });
  },

  async voiceStopSpeaking(): Promise<VoiceDirectorSnapshot> {
    return invoke<VoiceDirectorSnapshot>("voice_stop_speaking");
  },

  async voicePromoteQa(interactionId: string): Promise<ChatRecord> {
    return invoke<ChatRecord>("voice_promote_qa", { interactionId });
  },

  async getWorkspaceDiff(repoPath: string): Promise<WorkspaceDiffSummary> {
    return invoke<WorkspaceDiffSummary>("get_workspace_diff", { repoPath });
  },

  async listVscodeWorkspaces(): Promise<LinkedWorkspaceInfo[]> {
    if (!isTauriRuntime()) return [];
    return invoke<LinkedWorkspaceInfo[]>("list_vscode_workspaces");
  },

  async openPathInVscode(path: string): Promise<void> {
    if (!isTauriRuntime()) return;
    await invoke("open_path_in_vscode", { path });
  },

  async setWindowTheme(theme: "light" | "dark"): Promise<void> {
    if (!isTauriRuntime()) return;
    try {
      await invoke("set_window_theme", { theme });
    } catch {}
  },

  async setGlassVariant(
    variant: "clear" | "dock" | "regular" | "control_center" | "identity"
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    try {
      await invoke("set_glass_variant", { variant });
    } catch {}
  },

  /** Returns the folder's real path, or fails with the reason it can't be shared. */
  async checkSharedFolder(path: string): Promise<string> {
    return invoke<string>("check_shared_folder", { path });
  },

  async setGlassClarityOptions(
    keepVibrantUnfocused: boolean,
    adaptiveScrim: boolean
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    try {
      await invoke("set_glass_clarity_options", {
        keepVibrantUnfocused,
        adaptiveScrim,
      });
    } catch {}
  },

  async subscribeEvents(handler: (events: AppEvent[]) => void): Promise<void> {
    if (!isTauriRuntime()) return;
    const channel = new Channel<AppEvent[]>();
    channel.onmessage = handler;
    await invoke("subscribe_events", { onEvents: channel });
  },
};

function fallbackBrowserBootstrap(): BootstrapState {
  return {
    config: {
      provider_mode: "mock",
      close_action: "hide",
      auto_split_on_concurrent: true,
      voice_announce_orchestrator: false,
      active_profile: "dev_m1_8gb",
      lm_studio_base_url: "http://127.0.0.1:1234",
      mcp_port: 8420,
      main_model: { now: null, before: null },
      bulk_model: { now: null, before: null },
      agent_folders: [],
      always_on_top: false,
      voice_shortcut: "Control+Alt+Space",
      summon_shortcut: "Control+Alt+G",
      menu_bar_icon: true,
      auto_live: false,
      detected_host_gb: null,
      profiles: {
        dev_m1_8gb: {
          max_concurrent_models: 1,
          max_concurrent_streams: 2,
          default_context_length: 8192,
          metal_budget_gb: 5.5,
          voice_stt_model: "ggml-base.en-q5_1.bin",
          auto_unload_on_switch: true,
        },
        prod_m5max_128gb: {
          max_concurrent_models: 2,
          max_concurrent_streams: 3,
          default_context_length: 65536,
          metal_budget_gb: 96.0,
          voice_stt_model: "ggml-large-v3-turbo-q8_0.bin",
          auto_unload_on_switch: false,
        },
      },
    },
    models: [],
    models_pending: false,
    chats: [],
    active_runs: [],
    memory: {
      used_gb: 77.2,
      budget_gb: 128.0,
      total_system_gb: 128.0,
      model_weights_gb: 63.0,
      free_for_models_gb: 33.0,
      app_memory_gb: 2.1,
      wired_memory_gb: 2.0,
      compressed_gb: 1.9,
      cached_files_gb: 1.4,
      pct: 60,
      host_used_gb: 5.8,
      host_total_gb: 8.0,
      swap_used_gb: 0.4,
      loaded_model_count: 1,
      is_mock_budget: true,
      pressure_level: "nominal",
      pressure_pct: 52.0,
      pressure_history: Array.from({ length: 36 }, (_, i) => 48 + Math.sin(i * 0.4) * 4),
    },
    engine_health: "mock_mode",
    engine_detail: "Mock Mode · Zero-LLM Engine Active",
    activity_24h: [],
    lms_env: {
      lms_path: null,
      connector_path: null,
      managed_daemon_started: false,
      managed_server_started: false,
    },
    mcp_endpoint: "http://127.0.0.1:8420/mcp",
    mcp_error: null,
    agent_calls: { last_call: null, last_refusal: null },
    voice: {
      status: "standby",
      muted: false,
      stt_model_present: false,
      tts_model_present: false,
      active_runs_watched: 0,
      last_announcement: null,
      interactions: [],
    },
    ui_state: {},
  };
}
