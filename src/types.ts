export type ProviderMode = "mock" | "live";
export type CloseAction = "hide" | "quit";
export type ThemeMode = "dark" | "light";
export type BackdropPreset = "clear" | "mesh" | "ocean" | "daylight";
export type NavTab = "stream" | "folders" | "models" | "mcp" | "settings";
export type ModelsTab = "installed" | "shop" | "tests";

export type ModelFamily = "mistral" | "qwen" | "gemma" | "llama" | "deepseek" | "other";
export type ModelState = "unloaded" | "loading" | "loaded" | "unloading";
export type EngineHealth = "mock_mode" | "healthy" | "waking_engine" | "offline";
export type ChatOrigin = "me" | "voice" | "neon" | "claude" | "agent";
export type ChatStatus =
  | "idle"
  | "queued"
  | "loading"
  | "thinking"
  | "tool_running"
  | "streaming"
  | "completed"
  | "failed"
  | "cancelled";

export interface HardwareProfile {
  max_concurrent_models: number;
  max_concurrent_streams: number;
  default_context_length: number;
  metal_budget_gb: number;
  voice_stt_model: string;
  auto_unload_on_switch: boolean;
}

export interface RoleModel {
  model: string;
  /** How much agents' jobs think when they don't say so; null is the model's own default */
  reasoning: Reasoning | null;
  /** Optional per-role context length override in tokens; null/undefined uses profile default */
  context_length?: number | null;
}

/** What agents' jobs run on, and what they ran on before the last change */
export interface ModelRole {
  now: RoleModel | null;
  before: RoleModel | null;
}

export interface AppConfig {
  provider_mode: ProviderMode;
  close_action: CloseAction;
  auto_split_on_concurrent: boolean;
  voice_announce_orchestrator: boolean;
  active_profile: string;
  lm_studio_base_url: string;
  mcp_port: number;
  main_model: ModelRole;
  bulk_model: ModelRole;
  /** Folders whose files agents may hand to a local model by path */
  agent_folders: string[];
  always_on_top: boolean;
  voice_shortcut: string;
  /** Shows or hides the window from any app */
  summon_shortcut: string;
  menu_bar_icon: boolean;
  /** Go live as soon as LM Studio is installed; cleared once the user picks a mode */
  auto_live: boolean;
  detected_host_gb: number | null;
  profiles: Record<string, HardwareProfile>;
}

export interface ModelInfo {
  id: string;
  display_name: string;
  family: ModelFamily;
  architecture: string;
  quantization: string;
  format: string;
  size_gb: number;
  loaded_vram_gb: number;
  max_context_length: number;
  active_context_length: number;
  /** What LM Studio loaded, if that is more than GLASSROOM uses; otherwise 0 */
  reported_context_length: number;
  state: ModelState;
  load_progress_pct: number;
  avg_tok_per_sec: number;
  avg_ttft_ms: number;
  total_runs: number;
  ttft_history_ms: number[];
  tok_history: number[];
  supports_tools: boolean;
  supports_reasoning: boolean;
  /** What LM Studio lets you choose for this model, such as "off" and "on", or levels */
  reasoning_options: string[];
  /** The one it uses when nobody chooses */
  reasoning_default?: string | null;
  /** The model has such a setting, but LM Studio doesn't offer it */
  thinking_hidden?: boolean;
  /** Tells versions under the same name apart, if known */
  weights?: string | null;
  /** One per copy LM Studio holds in memory */
  instance_ids: string[];
  /** Context (KV cache) memory per token, for one chat */
  kv_bytes_per_token: number;
  /** Context memory of one chat that doesn't depend on the length */
  kv_fixed_bytes: number;
  /** Chats that can each fill a context of their own at once */
  parallel_jobs: number;
  /** What reading a prompt takes for a moment, per token of context. Once per model */
  read_bytes_per_token: number;
  /** Freed memory the engine piles up while chats run, per token, times chats x (chats + 1) */
  pile_bytes_per_token: number;
  /** Runs one chat at a time, because the engine would run out of memory with two */
  one_job: boolean;
  /** False when the figures are only estimated from the model's size */
  layout_known: boolean;
  /** Buffers and a safety margin. Once per model */
  work_bytes: number;
  /** Share of the weights read per token: 1 for dense models, less for mixture-of-experts */
  active_param_ratio: number;
}

export interface Notice {
  message: string;
  /** Stays until the user closes it */
  lasting: boolean;
  /** A loaded model the user can unload right from the notice */
  unload_model: string | null;
}

export type DownloadStatus = "downloading" | "paused" | "completed" | "failed";

export interface DownloadState {
  id: string;
  label: string;
  status: DownloadStatus;
  downloaded_bytes: number;
  total_bytes: number;
  error: string | null;
}

export interface MemorySnapshot {
  used_gb: number;
  budget_gb: number;
  total_system_gb: number;
  model_weights_gb: number;
  free_for_models_gb: number;
  app_memory_gb: number;
  wired_memory_gb: number;
  compressed_gb: number;
  cached_files_gb: number;
  pct: number;
  host_used_gb: number;
  host_total_gb: number;
  swap_used_gb: number;
  loaded_model_count: number;
  is_mock_budget: boolean;
  pressure_level: "nominal" | "warn" | "critical" | string;
  pressure_pct: number;
  pressure_history: number[];
  gpu_wired_limit_gb?: number;
  gpu_wired_limit_custom?: boolean;
}

export interface MemoryConsumer {
  name: string;
  memory_gb: number;
  pct_of_total: number;
  process_count: number;
  kind: "model" | "app" | string;
  model_id: string | null;
}

export interface MemoryBreakdown {
  snapshot: MemorySnapshot;
  loaded_models: MemoryConsumer[];
  top_apps: MemoryConsumer[];
}

export interface ShopModelItem {
  id: string;
  display_name: string;
  author: string;
  source: "lmstudio-community" | "mlx-community" | "huggingface" | string;
  family: ModelFamily;
  quantization: string;
  format: string;
  estimated_size_gb: number;
  /** Hugging Face says how large the files are. Otherwise the size is guessed from the name. */
  size_is_exact?: boolean;
  max_context_length: number;
  downloads: number;
  likes: number;
  url: string;
  summary: string;
  /** Memory for the model and its chats, with the settings as they are */
  needed_gb: number;
  /** Which smaller setting would let it fit, if it doesn't at all */
  fits_with?: string | null;
  installed: boolean;
  /** Which of several GGUF files is meant */
  gguf_file?: string | null;
}

export interface HourlyActivityPoint {
  hour_label: string;
  runs: number;
  orchestrator_runs: number;
}

export interface LmsEnvironmentInfo {
  lms_path: string | null;
  /** The program apps start with `--mcp-stdio` when they can't open an address */
  connector_path: string | null;
  managed_daemon_started: boolean;
  managed_server_started: boolean;
}

export interface ChatRecord {
  id: string;
  title: string;
  origin: ChatOrigin | string;
  sender_label: string | null;
  folder_id: string | null;
  model_id: string;
  lm_response_id: string | null;
  status: ChatStatus | string;
  created_at: string;
  updated_at: string;
}

export interface MessageBlockRecord {
  id: string;
  message_id: string;
  seq_index: number;
  block_type: "thought" | "tool_call" | "tool_result" | "text" | string;
  content: string;
  metadata_json: string;
}

export interface MessageRecord {
  id: string;
  chat_id: string;
  role: "user" | "assistant" | "system" | "orchestrator" | string;
  created_at: string;
  tok_per_sec: number | null;
  ttft_ms: number | null;
  prompt_tokens: number | null;
  output_tokens: number | null;
  /** The model that wrote this answer; unknown for old ones */
  model_id: string | null;
  outcome: "completed" | "failed" | "cancelled" | null;
  /** What the user thinks of the answer */
  mark: Mark | null;
  blocks: MessageBlockRecord[];
}

export type Mark = "right" | "wrong";

/** A job the user saved to test models with */
export interface TestCase {
  id: string;
  created_at: string;
  origin: ChatOrigin | string;
  task: string;
  /** Notes that came with the task */
  context: string | null;
  file_labels: string[];
  model_id: string | null;
  /** How much thinking the task asked for, if it did */
  reasoning: string | null;
  answer: string;
  /** The right answer, once the user confirmed or wrote it */
  expected: string | null;
  /** An example for training, so no longer one to compare models with */
  for_training: boolean;
  /** One per model, newest first */
  runs: TestRun[];
}

export interface TestRun {
  id: string;
  case_id: string;
  created_at: string;
  model_id: string;
  reasoning: string | null;
  answer: string;
  error: string | null;
  total_ms: number;
  mark: Mark | null;
  /** The version of the model that answered, if known */
  weights?: string | null;
}

export interface TestSet {
  running: {
    model_id: string;
    /** The one it is at, counted from 1 */
    at: number;
    total: number;
    /** Why that one hasn't started */
    waits_for: "memory" | "slot" | null;
  } | null;
  cases: TestCase[];
}

export interface ChatDetail {
  chat: ChatRecord;
  messages: MessageRecord[];
}

export interface DiffLine {
  kind: "hunk" | "context" | "add" | "del" | string;
  old_line: number | null;
  new_line: number | null;
  text: string;
}

export interface FileDiffEntry {
  path: string;
  status: "M" | "A" | "D" | "??" | string;
  additions: number;
  deletions: number;
  lines: DiffLine[];
}

export interface WorkspaceDiffSummary {
  repo_path: string;
  repo_name: string;
  branch: string;
  files_changed: number;
  total_additions: number;
  total_deletions: number;
  files: FileDiffEntry[];
  /** New files beyond those in `files` */
  more_new_files?: number;
  /** Git took too long or failed, so nobody knows whether anything changed */
  failed?: boolean;
  is_simulated: boolean;
  /** The git settings that kept this folder from being compared, because they run programs */
  blocked: string | null;
}

export interface LinkedWorkspaceInfo {
  path: string;
  name: string;
  is_git: boolean;
  branch: string;
  files_changed: number;
  total_additions: number;
  total_deletions: number;
  /** Git took too long or failed, so nobody knows whether anything changed */
  failed?: boolean;
  blocked: string | null;
}

export interface RunStats {
  tok_per_sec: number;
  ttft_ms: number;
  prompt_tokens: number;
  output_tokens: number;
  total_ms: number;
  response_id: string | null;
  /** The context was full before the answer was finished */
  truncated: boolean;
}

export type StreamBlock =
  | { kind: "load_progress"; data: { pct: number; model_id: string } }
  | { kind: "prompt_eval"; data: { pct: number; expected_ms?: number } }
  | { kind: "thought_delta"; data: string }
  | { kind: "reasoning_was_answer" }
  | { kind: "tool_call_start"; data: { id: string; name: string; args_json: string } }
  | {
      kind: "tool_call_result";
      data: { id: string; output: string; duration_ms: number; exit_code: number };
    }
  | { kind: "text_delta"; data: string }
  | { kind: "file_diff"; data: WorkspaceDiffSummary }
  | { kind: "run_stats"; data: RunStats }
  | { kind: "error"; data: string };

/** How much a model should think first. For a model with a plain switch, "high" means on. */
export type Reasoning = "off" | "low" | "medium" | "high";

export interface StartTurnRequest {
  chat_id: string | null;
  title: string | null;
  origin: string;
  sender_label: string | null;
  model_id: string;
  prompt: string;
  context: string | null;
  folder_id: string | null;
  tools_enabled: boolean;
  simulate_error: boolean;
  /** null: the model's own default */
  reasoning: Reasoning | null;
  /** The user's own last message, which this one takes the place of */
  replaces: string | null;
  /** Block IDs of its files that stay attached */
  keep_files: string[];
}

/** A file waiting in the composer. The backend holds its text. */
export interface DroppedFile {
  id: string;
  path: string;
  tokens: number;
  /** What the model can't see of it */
  note?: string;
}

export interface ShortcutErrors {
  voice: string | null;
  summon: string | null;
}

export interface StartedTurn {
  job_id: string;
  chat: ChatRecord;
  user_message_id: string;
  assistant_message_id: string;
}

/** What a waiting run waits for: the user's own answer, memory, a model that takes one job at a time,
 *  or a free slot */
export type WaitsFor = "person" | "memory" | "model" | "slot";

export interface ActiveRunSummary {
  job_id: string;
  chat_id: string;
  title: string;
  origin: string;
  model_id: string;
  phase: string;
  current_tool: string | null;
  elapsed_ms: number;
  output_tokens: number;
}

export type VoiceStatus =
  | "standby"
  | "listening"
  | "transcribing"
  | "thinking"
  | "speaking"
  | "muted";

export interface VoiceInteraction {
  id: string;
  kind: "announcement" | "status_brief" | "spawn_chat" | "quick_qa" | string;
  transcript: string | null;
  reply: string;
  model_id: string | null;
  spawned_chat_id: string | null;
  open_in_split: boolean;
  promotable: boolean;
  mock: boolean;
  created_at: string;
}

export interface VoiceDirectorSnapshot {
  status: VoiceStatus;
  muted: boolean;
  stt_model_present: boolean;
  tts_model_present: boolean;
  active_runs_watched: number;
  last_announcement: string | null;
  interactions: VoiceInteraction[];
}

/** The last call an agent made and the last one that was refused, since GLASSROOM was opened */
export interface AgentCalls {
  last_call: { who: string; at: string } | null;
  last_refusal: {
    who: string;
    at: string;
    why: string;
    /** Sharing this folder would let the same call through */
    folder: string | null;
  } | null;
}

export interface BootstrapState {
  config: AppConfig;
  models: ModelInfo[];
  /** LM Studio was slow, so `models` is empty although there may be some */
  models_pending: boolean;
  chats: ChatRecord[];
  active_runs: ActiveRunSummary[];
  memory: MemorySnapshot;
  engine_health: EngineHealth;
  engine_detail: string;
  activity_24h: HourlyActivityPoint[];
  lms_env: LmsEnvironmentInfo;
  mcp_endpoint: string | null;
  mcp_error: string | null;
  agent_calls: AgentCalls;
  voice: VoiceDirectorSnapshot;
  ui_state: Record<string, unknown>;
}

export type AppEvent =
  | { type: "models_updated"; payload: ModelInfo[] }
  | { type: "model_load_progress"; payload: { model_id: string; pct: number; state: string } }
  | { type: "memory_updated"; payload: MemorySnapshot }
  | { type: "activity_updated"; payload: HourlyActivityPoint[] }
  | { type: "settings_changed"; payload: AppConfig }
  | {
      type: "engine_health_changed";
      payload: { health: EngineHealth; provider_mode: ProviderMode; detail: string };
    }
  | { type: "chat_updated"; payload: ChatRecord }
  | { type: "chat_deleted"; payload: { chat_id: string } }
  | {
      type: "stream_block_received";
      payload: { chat_id: string; message_id: string; block: StreamBlock };
    }
  | { type: "messages_removed"; payload: { chat_id: string; message_ids: string[] } }
  | { type: "files_dropped"; payload: { files: DroppedFile[]; problems: string[]; at: [number, number] | null } }
  | {
      type: "orchestrator_request_received";
      payload: {
        chat_id: string;
        caller: string;
        sender_label: string;
        model_id: string;
        title: string;
      };
    }
  | {
      type: "orchestrator_request_completed";
      payload: {
        chat_id: string;
        caller: string;
        sender_label: string;
        model_id: string;
        duration_ms: number;
        status: string;
      };
    }
  | { type: "download_progress"; payload: DownloadState }
  | { type: "agent_called"; payload: AgentCalls }
  | { type: "mcp_status_changed"; payload: { endpoint: string | null; error: string | null } }
  | { type: "notice"; payload: Notice }
  | { type: "voice_state_updated"; payload: VoiceDirectorSnapshot }
  | { type: "voice_chat_spawned"; payload: { chat_id: string; open_in_split: boolean } }
  | { type: "test_set_updated" }
  | { type: "resync_required"; payload: { reason: string } };
