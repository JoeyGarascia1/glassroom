import { create } from "zustand";
import { api } from "../api";
import { reasoningChoices } from "../lib/reasoning";
import type {
  AgentCalls,
  AppConfig,
  AppEvent,
  BackdropPreset,
  BootstrapState,
  ChatDetail,
  ChatRecord,
  DownloadState,
  DroppedFile,
  EngineHealth,
  HourlyActivityPoint,
  LinkedWorkspaceInfo,
  LmsEnvironmentInfo,
  MemoryBreakdown,
  MemorySnapshot,
  MessageBlockRecord,
  Mark,
  MessageRecord,
  ModelInfo,
  ModelsTab,
  NavTab,
  Notice,
  ProviderMode,
  Reasoning,
  ShopModelItem,
  StartTurnRequest,
  StreamBlock,
  ThemeMode,
  VoiceDirectorSnapshot,
  WorkspaceDiffSummary,
} from "../types";

export interface ShownNotice extends Omit<Notice, "lasting"> {
  id: number;
}

let lastNoticeId = 0;

/** Adds a message that stays. The same text again replaces the earlier one. */
function addNotice(
  shown: ShownNotice[],
  message: string,
  unload_model: string | null = null
): ShownNotice[] {
  const others = shown.filter((n) => n.message !== message);
  return [...others, { id: ++lastNoticeId, message, unload_model }].slice(-3);
}

/** Loading, thinking or answering right now */
export const isLiveStatus = (status: string) =>
  status === "loading" ||
  status === "thinking" ||
  status === "tool_running" ||
  status === "streaming";

/** Not finished: running, or an agent's task that waits for a free slot */
export const isBusyStatus = (status: string) => status === "queued" || isLiveStatus(status);

const STATUS_WORDS: Record<string, string> = {
  queued: "waiting",
  streaming: "writing",
  tool_running: "working",
};
export const statusLabel = (status: string) => STATUS_WORDS[status] ?? status;

/** Started by an agent, which gets the answer itself */
export const isAgents = (chat: Pick<ChatRecord, "origin">) =>
  ["neon", "claude", "agent"].includes(chat.origin);

/** Two chats side by side need the width at which liquid-glass.css stops stacking them. Stacked,
 *  the second one would take half the height of what the user is reading, so there they choose. */
const splitsByItself = (config: AppConfig | null) =>
  Boolean(config?.auto_split_on_concurrent) && window.matchMedia("(min-width: 760px)").matches;

/** The backend's error for a voice request that the user stopped */
const VOICE_STOPPED = "Stopped";

/** The backend's limits for attached files, so a huge one isn't even read. It allows less for plain
 *  text, but only it knows which files that are */
const MAX_FILES = 20;
const MAX_FILE_BYTES = 50_000_000;

/** Chats per page; matches `CHAT_PAGE_SIZE` in the backend. */
export const CHAT_PAGE = 200;

/** Keeps the preferred model if it is installed. Else one that is loaded, or the main model, which
 *  comes first either way. Only then the first one in the list. With no list (engine offline) the
 *  preference stands, and the backend validates it on send. */
export function pickModel(
  { models, config }: Pick<CockpitState, "models" | "config">,
  ...preferred: string[]
): string {
  if (models.length === 0) return preferred[0] ?? "";
  for (const id of preferred) {
    if (models.some((m) => m.id === id)) return id;
  }
  const main = models.find((m) => m.id === config?.main_model?.now?.model);
  const isLoaded = (m?: ModelInfo) => m?.state === "loaded";
  return ((isLoaded(main) ? main : models.find(isLoaded)) ?? main ?? models[0]).id;
}

/** How many models the sidebar shows before the user has pinned any */
const PINS_AT_FIRST = 3;
/** From this width on, the sidebar is always there */
const WIDE = 900;

/** The models with a switch in the sidebar. Until the user chooses, the main and the bulk model and
 *  the first of the others. So it is again once none of the chosen ones is installed, as on a new Mac. */
export function pinnedModels(
  s: Pick<CockpitState, "models" | "pinnedModelIds" | "config">
): string[] {
  const isInstalled = (id?: string): id is string => s.models.some((m) => m.id === id);
  const pinned = s.pinnedModelIds;
  if (pinned && (!pinned.length || !s.models.length || pinned.some(isInstalled))) return pinned;
  const roles = [s.config?.main_model?.now?.model, s.config?.bulk_model?.now?.model];
  const first = [...roles, ...s.models.map((m) => m.id)];
  return [...new Set(first.filter(isInstalled))].slice(0, PINS_AT_FIRST);
}

const byNewest = (a: ChatRecord, b: ChatRecord) => b.updated_at.localeCompare(a.updated_at);

/** Adds chats that aren't in the list yet, keeping it newest first. */
export function mergeChats(current: ChatRecord[], incoming: ChatRecord[]): ChatRecord[] {
  const known = new Set(current.map((c) => c.id));
  const extra = incoming.filter((c) => !known.has(c.id));
  return extra.length ? [...current, ...extra].sort(byNewest) : current;
}

/** Look of the native window material */
export interface GlassSettings {
  variant: "clear" | "dock" | "regular" | "control_center";
  keepVibrant: boolean;
  scrim: boolean;
}

const DEFAULT_GLASS: GlassSettings = { variant: "clear", keepVibrant: true, scrim: false };

async function applyGlass(glass: GlassSettings) {
  await api.setGlassVariant(glass.variant);
  await api.setGlassClarityOptions(glass.keepVibrant, glass.scrim);
}

/** How much of the wallpaper shows behind chat text, 0 to 100. Up to this it is safe to read on
 *  any wallpaper. */
export const SAFE_CLARITY = 30;
const DEFAULT_CLARITY = SAFE_CLARITY;

function applyClarity(clarity: number) {
  // Fully clear means no veil at all; the safe value leaves 67%
  document.documentElement.style.setProperty(
    "--veil",
    `${Math.round((100 - clarity) * (67 / (100 - SAFE_CLARITY)))}%`
  );
}

const ZOOM_STEPS = [0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];

/** A message of the user that the next one takes the place of */
export interface ComposerEdit {
  chatId: string;
  messageId: string;
  /** Files of that message that stay attached; `id` is the block's */
  files: DroppedFile[];
  /** What was in the composer before, to put back */
  draftBefore: string;
}

/** The key in `parkedBoxes` for text that has no chat yet */
const NEW_CHAT = "";

/** What is in the message box of a chat while the box is at another one */
export interface ParkedBox {
  draft: string;
  files: DroppedFile[];
  edit: ComposerEdit | null;
  model: string;
}

/** Written while its chat was still answering. It is sent when the answer is done */
export interface WaitingMessage {
  text: string;
  files: DroppedFile[];
  model: string;
  reasoning: Reasoning | null;
}

/** Puts a message that wasn't sent back into its chat's box, in front of what was typed since */
function backInBox(
  s: CockpitState,
  chatId: string,
  message: WaitingMessage | undefined
): Partial<CockpitState> {
  if (!message) return {};
  const { [chatId]: _, ...waitingMessages } = s.waitingMessages;
  const here = boxChat(s) === chatId;
  const box = here
    ? { draft: s.composerDraft, files: s.composerFiles, edit: s.composerEdit, model: "" }
    : (s.parkedBoxes[chatId] ?? { draft: "", files: [], edit: null, model: message.model });
  const joined = (typed: string) => [message.text, typed].filter((t) => t.trim()).join("\n\n");
  const back: ParkedBox = {
    ...box,
    files: [...message.files, ...box.files],
    // An edit has the box for itself and puts the rest back afterwards
    ...(box.edit
      ? { edit: { ...box.edit, draftBefore: joined(box.edit.draftBefore) } }
      : { draft: joined(box.draft) }),
  };
  return {
    waitingMessages,
    ...(here
      ? { composerDraft: back.draft, composerFiles: back.files, composerEdit: back.edit }
      : { parkedBoxes: { ...s.parkedBoxes, [chatId]: back } }),
  };
}

/** What the user sees now is no longer new to them */
function seen(s: CockpitState): Partial<CockpitState> {
  if (!s.unseenAnswers.length && !s.unseenFailures.length) return {};
  const inView = chatsInView(s);
  const isUnseen = (id: string) => !inView.includes(id);
  if ([...s.unseenAnswers, ...s.unseenFailures].every(isUnseen)) return {};
  return {
    unseenAnswers: s.unseenAnswers.filter(isUnseen),
    unseenFailures: s.unseenFailures.filter(isUnseen),
  };
}

/** The composer writes to one chat; anything typed as an edit of it must not end up in another */
const withoutEdit = (s: CockpitState): Partial<CockpitState> =>
  s.composerEdit ? { composerEdit: null, composerDraft: s.composerEdit.draftBefore } : {};

/** Moves the message box from one open chat to another, or to a new one (null). What was typed stays
 *  with the chat it was typed for. A chat that doesn't exist yet counts as one, too. */
function moveBox(
  s: CockpitState,
  before: CockpitState,
  from: string | null,
  to: string | null
): Partial<CockpitState> {
  const parkedBoxes = { ...s.parkedBoxes };
  const there: ParkedBox | undefined = parkedBoxes[to ?? NEW_CHAT];
  const here: ParkedBox = {
    draft: s.composerDraft,
    files: s.composerFiles,
    edit: s.composerEdit,
    // Opening a chat may already have set its model
    model: before.selectedModelId,
  };
  const chat = s.chats.find((c) => c.id === from);
  if (from && !chat && before.chats.some((c) => c.id === from)) {
    // Deleted. Its text goes on to the new chat that takes its place, if that has none
    if (!to && !there) return withoutEdit(s);
    void api.forgetDropped(here.files.map((f) => f.id)).catch(() => {});
  } else if (
    here.draft.trim() ||
    here.files.length ||
    here.edit ||
    (from && here.model !== chat?.model_id)
  ) {
    parkedBoxes[from ?? NEW_CHAT] = here;
  }
  delete parkedBoxes[to ?? NEW_CHAT];
  return {
    parkedBoxes,
    composerDraft: there?.draft ?? "",
    composerFiles: there?.files ?? [],
    composerEdit: there?.edit ?? null,
  };
}

/** Chats on screen right now, in a window the user is working in */
const chatsInView = (
  s: Pick<CockpitState, "activeTab" | "primaryChatId" | "secondaryChatId">
): (string | null)[] =>
  s.activeTab === "stream" && document.hasFocus() ? [s.primaryChatId, s.secondaryChatId] : [];

/** Lets go of a finished chat that isn't on screen. An agent's job carries the text of all its
 *  files, and there can be hundreds in a day. Opening the chat loads it again. */
function withoutUnseen<
  T extends Pick<
    CockpitState,
    "chats" | "chatDetails" | "liveTelemetry" | "primaryChatId" | "secondaryChatId"
  >,
>(s: T, chatId: string): Pick<CockpitState, "chatDetails" | "liveTelemetry"> {
  const { chatDetails, liveTelemetry } = s;
  const status = s.chats.find((c) => c.id === chatId)?.status ?? "";
  if (chatId === s.primaryChatId || chatId === s.secondaryChatId || isBusyStatus(status)) {
    return { chatDetails, liveTelemetry };
  }
  const { [chatId]: _detail, ...otherDetails } = chatDetails;
  const { [chatId]: _numbers, ...otherNumbers } = liveTelemetry;
  return { chatDetails: otherDetails, liveTelemetry: otherNumbers };
}

/** Every trace of a deleted chat. An open one gives way to the other pane or to a new chat, never
 *  to some other conversation that the next message would then go to. */
function withoutChat(s: CockpitState, chatId: string): Partial<CockpitState> {
  const chatDetails = { ...s.chatDetails };
  delete chatDetails[chatId];
  const parkedBoxes = { ...s.parkedBoxes };
  delete parkedBoxes[chatId];
  const waitingMessages = { ...s.waitingMessages };
  delete waitingMessages[chatId];
  const open = [s.primaryChatId, s.secondaryChatId].filter((id) => id && id !== chatId);
  const wasOpen = s.primaryChatId === chatId || s.secondaryChatId === chatId;
  return {
    chats: s.chats.filter((c) => c.id !== chatId),
    searchResults: s.searchResults?.filter((c) => c.id !== chatId) ?? null,
    pinnedChatIds: s.pinnedChatIds.filter((id) => id !== chatId),
    unseenFailures: s.unseenFailures.filter((id) => id !== chatId),
    unseenAnswers: s.unseenAnswers.filter((id) => id !== chatId),
    chatDetails,
    parkedBoxes,
    waitingMessages,
    ...(wasOpen && { primaryChatId: open[0] ?? null, secondaryChatId: null }),
  };
}

/** What was typed and not sent, by chat. Only text: files are read again when they are attached. */
function unsentText(s: CockpitState): Record<string, string> {
  const box = boxChat(s);
  const typed: Record<string, string> = {};
  for (const [id, parked] of Object.entries(s.parkedBoxes)) {
    typed[id] = parked.edit ? parked.edit.draftBefore : parked.draft;
  }
  typed[box ?? NEW_CHAT] = s.composerEdit ? s.composerEdit.draftBefore : s.composerDraft;
  for (const [id, waiting] of Object.entries(s.waitingMessages)) {
    typed[id] = [waiting.text, typed[id] ?? ""].filter((t) => t.trim()).join("\n\n");
  }
  return Object.fromEntries(Object.entries(typed).filter(([, text]) => text.trim()));
}

type OpenChats = Pick<CockpitState, "primaryChatId" | "secondaryChatId" | "composerChatId">;

/** Two chats side by side, each with its own place to type */
export const isSplitView = (s: Pick<CockpitState, "primaryChatId" | "secondaryChatId">) =>
  Boolean(s.primaryChatId && s.secondaryChatId && s.primaryChatId !== s.secondaryChatId);

/** The open chat the message box stands under */
export const boxChat = (s: OpenChats) =>
  s.composerChatId && s.composerChatId === s.secondaryChatId ? s.secondaryChatId : s.primaryChatId;

/** The chat in the half of a split view at this place, given as parts of the window's size */
const chatAt = (across: number, down: number): string | null =>
  document
    .elementFromPoint(across * window.innerWidth, down * window.innerHeight)
    ?.closest<HTMLElement>("[data-chat]")?.dataset.chat ?? null;

/** Whether text waits for a chat that doesn't exist yet, while the message box is elsewhere */
export const newChatWaits = (s: Pick<CockpitState, "parkedBoxes">) =>
  Boolean(s.parkedBoxes[NEW_CHAT]);

/** The chats in the order of the list in the sidebar */
function chatOrder(s: Pick<CockpitState, "chats" | "pinnedChatIds">): ChatRecord[] {
  const pinned = s.pinnedChatIds.flatMap((id) => s.chats.find((c) => c.id === id) ?? []);
  return [...pinned, ...s.chats.filter((c) => !s.pinnedChatIds.includes(c.id))];
}

/** The chat the composer writes to, or null for a new one. Only Chats shows the box. */
export const composerTarget = (s: OpenChats & Pick<CockpitState, "activeTab">) =>
  s.activeTab === "stream" ? boxChat(s) : null;

/** The model that answers next in an open chat: the one chosen in its message box */
export function nextModel(
  s: OpenChats & Pick<CockpitState, "activeTab" | "selectedModelId" | "parkedBoxes" | "models" | "config">,
  chatId: string,
  own: string
): string {
  if (composerTarget(s) === chatId) return s.selectedModelId;
  const chosen = s.parkedBoxes[chatId]?.model;
  return pickModel(s, ...(chosen ? [chosen, own] : [own]));
}

/** The same change to every copy of a chat's record */
const withChat = (s: CockpitState, chatId: string, change: Partial<ChatRecord>) => {
  const apply = (c: ChatRecord) => (c.id === chatId ? { ...c, ...change } : c);
  const detail = s.chatDetails[chatId];
  return {
    chats: s.chats.map(apply),
    searchResults: s.searchResults?.map(apply) ?? null,
    chatDetails: detail
      ? { ...s.chatDetails, [chatId]: { ...detail, chat: apply(detail.chat) } }
      : s.chatDetails,
  };
};

export interface CustomFolder {
  id: string;
  name: string;
}

const DEFAULT_FOLDERS: CustomFolder[] = [
  { id: "coding", name: "Coding" },
  { id: "research", name: "Research" },
  { id: "writing", name: "Writing" },
  { id: "orchestrator", name: "Orchestrator" },
];

export interface LiveChatTelemetry {
  /** The assistant message these numbers belong to; a new turn starts from zero */
  messageId?: string;
  tokPerSec?: number;
  loadPct?: number;
  evalPct?: number;
  /** How long reading took in similar cases, for a long text */
  expectedMs?: number;
  startedAt?: number;
  firstTokenAt?: number;
  ttftMs?: number;
  promptTokens?: number;
  outputTokens?: number;
  phase?: string;
}

interface CockpitState {
  initialized: boolean;
  config: AppConfig | null;
  models: ModelInfo[];
  /** The list hasn't arrived yet, so an empty one doesn't mean that no model is installed */
  modelsPending: boolean;
  chats: ChatRecord[];
  chatDetails: Record<string, ChatDetail>;
  liveTelemetry: Record<string, LiveChatTelemetry>;
  memory: MemorySnapshot | null;
  engineHealth: EngineHealth;
  engineDetail: string;
  activity24h: HourlyActivityPoint[];
  lmsEnv: LmsEnvironmentInfo | null;
  mcpEndpoint: string | null;
  mcpError: string | null;
  agentCalls: AgentCalls;
  voice: VoiceDirectorSnapshot;

  // Chat history beyond the first page
  chatsPagedThrough: string | null;
  hasOlderChats: boolean;
  searchResults: ChatRecord[] | null;

  // VS Code Workspaces & Diff Review
  vscodeWorkspaces: LinkedWorkspaceInfo[];
  customWorkspacePaths: string[];
  customFolders: CustomFolder[];
  activeDiffReview: WorkspaceDiffSummary | null;

  // Memory Popover & Model Shop
  memoryPopoverOpen: boolean;
  memoryBreakdown: MemoryBreakdown | null;
  shopModels: ShopModelItem[];
  shopSource: "lmstudio-community" | "mlx-community" | "huggingface";
  shopQuery: string;
  /** Sorted by date instead of by downloads */
  shopNewest: boolean;
  shopLoading: boolean;
  /** Why there is no list, in words for the user */
  shopError: string | null;
  downloads: Record<string, DownloadState>;

  // Navigation & Split Layout (Split is a layout state inside Chats, NOT a separate tab)
  theme: ThemeMode;
  backdrop: BackdropPreset;
  activeTab: NavTab;
  /** Kept here, so Models opens where the user left it */
  modelsTab: ModelsTab;
  searchQuery: string;
  /** On a narrow window the sidebar is a drawer over the stage */
  sidebarOpen: boolean;
  primaryChatId: string | null;
  secondaryChatId: string | null;
  pinnedChatIds: string[];
  /** Null until the user pins or unpins one. See `pinnedModels` */
  pinnedModelIds: string[] | null;
  splitRatio: number; // 0.14 .. 0.86 (draggable!)
  selectedModelId: string;
  /** Goes up whenever the saved tests or their results changed */
  testSetVersion: number;
  inspectedModelId: string | null;
  voiceMuted: boolean;
  voicePopoverOpen: boolean;
  devSimulatorOpen: boolean;
  composerToolsEnabled: boolean;
  /** null: the model's own default */
  /** How much each model thinks, where the user chose it. Kept over a restart */
  thinkingChoices: Record<string, Reasoning>;
  /** The chats in which the user chose it, and for which model. Not kept over a restart */
  thinkingChats: Record<string, string>;
  composerDraft: string;
  composerTargetFolder: string | null;
  composerEdit: ComposerEdit | null;
  /** The half of the split view the message box is at. Always one of the open chats */
  composerChatId: string | null;
  /** Unsent text of the chats the box is not at, by chat; `NEW_CHAT` for one without a chat */
  parkedBoxes: Record<string, ParkedBox>;
  /** By chat, one at most */
  waitingMessages: Record<string, WaitingMessage>;
  /** Dropped on the window or chosen, not sent yet */
  composerFiles: DroppedFile[];
  /** Goes up whenever the cursor should jump to the message box */
  composerFocus: number;
  toastMessage: string | null;
  /** Messages that stay until the user closes them, newest last */
  notices: ShownNotice[];
  glass: GlassSettings;
  clarity: number;
  zoom: number;
  /** Chats that failed while nobody was looking at them */
  unseenFailures: string[];
  /** The user's own chats that were answered while they weren't looking */
  unseenAnswers: string[];
  /** Whether reasoning is open while it runs */
  showThinking: boolean;
  /** The list of all keys */
  keysOpen: boolean;
  /** A prompt is on its way to the backend; a second Enter must not send it twice */
  sending: boolean;

  // Actions
  bootstrap: () => Promise<void>;
  refreshModels: () => Promise<void>;
  refreshWorkspaces: () => Promise<void>;
  addCustomWorkspacePath: (path: string) => Promise<void>;
  addCustomFolder: (name: string) => void;
  openWorkspaceDiff: (repoPath: string) => Promise<void>;
  openDiffReview: (diff: WorkspaceDiffSummary | null) => void;
  openInVscode: (path: string) => Promise<void>;
  /** False when it was refused or failed; the reason has been shown */
  toggleModelLoaded: (modelId: string, contextLength?: number) => Promise<boolean>;
  /** Unloads a model and loads it again with another context */
  reloadModel: (modelId: string, contextLength: number) => Promise<void>;
  setProviderMode: (mode: ProviderMode) => Promise<void>;
  /** Pass a function when the change depends on the current settings: saves run one at a time */
  updateConfig: (
    patch: Partial<AppConfig> | ((current: AppConfig) => Partial<AppConfig>)
  ) => Promise<boolean>;
  setGlass: (patch: Partial<GlassSettings>) => void;
  setClarity: (clarity: number) => void;
  /** One step larger or smaller, or 0 for the normal size */
  changeZoom: (step: 1 | -1 | 0) => void;
  /** The user came back to the window: what is open now has been seen */
  windowFocused: () => void;
  wakeEngine: () => Promise<void>;
  trustWorkspace: (repoPath: string, settings: string) => Promise<void>;
  setTheme: (theme: ThemeMode) => void;
  toggleTheme: () => void;
  setBackdrop: (preset: BackdropPreset) => void;
  setActiveTab: (tab: NavTab) => void;
  setModelsTab: (tab: ModelsTab) => void;
  setSearchQuery: (q: string) => void;
  setSidebarOpen: (open: boolean) => void;
  loadOlderChats: () => Promise<void>;
  setSelectedModelId: (id: string) => void;
  /** Marks an answer right or wrong; the same mark again takes it back */
  markAnswer: (msg: MessageRecord, mark: Mark) => Promise<void>;
  /** Keeps the job behind an answer to test models with */
  saveTest: (msg: MessageRecord) => Promise<void>;
  openInspector: (modelId: string | null) => void;
  toggleVoiceMuted: () => void;
  setVoicePopoverOpen: (open: boolean) => void;
  setMemoryPopoverOpen: (open: boolean) => void;
  refreshMemoryBreakdown: () => Promise<void>;
  setShopSource: (source: "lmstudio-community" | "mlx-community" | "huggingface") => void;
  setShopQuery: (q: string) => void;
  setShopNewest: (newest: boolean) => void;
  /** Lists what the shop's source, search and sorting ask for. `again` asks even if it is known. */
  fetchModelShop: (again?: boolean) => Promise<void>;
  downloadShopModel: (item: ShopModelItem) => Promise<void>;
  downloadSttModel: () => Promise<void>;
  downloadTtsModel: () => Promise<void>;
  voiceTogglePushToTalk: () => Promise<void>;
  voiceSendDirective: (transcript: string) => Promise<void>;
  voiceStopSpeaking: () => Promise<void>;
  voicePromoteQa: (interactionId: string) => Promise<void>;
  setDevSimulatorOpen: (open: boolean) => void;
  toggleDevSimulator: () => void;
  toggleComposerTools: () => void;
  setThinkingChoice: (model: string, choice: Reasoning | null) => void;
  setComposerDraft: (draft: string) => void;
  setComposerTargetFolder: (folderId: string | null) => void;
  /** Opens the message box if a setup page hides it, and puts the cursor in it */
  focusComposer: () => void;
  attachFiles: (files: File[]) => Promise<void>;
  /** Starts a chat with a project's uncommitted changes in the message box */
  chatAboutChanges: (repoPath: string, name: string) => Promise<void>;
  removeComposerFile: (id: string) => void;
  /** Keeps what is in the box until the open chat has answered */
  queueMessage: () => void;
  takeBack: (chatId: string) => void;
  sendWaiting: (chatId: string) => Promise<void>;
  setShowThinking: (open: boolean) => void;
  setKeysOpen: (open: boolean) => void;
  startEdit: (chatId: string, message: MessageRecord) => void;
  cancelEdit: () => void;
  /** Asks for another answer to the last message, with the composer's model */
  retryAnswer: (chatId: string, message: MessageRecord) => Promise<void>;
  showToast: (msg: string) => void;
  dismissNotice: (id: number) => void;
  unloadFromNotice: (notice: ShownNotice) => Promise<void>;

  // Chat & Draggable Split-View actions
  openChat: (chatId: string, opts?: { inSplit?: boolean; keepSplit?: boolean }) => Promise<void>;
  /** False when the chat no longer exists */
  ensureChatLoaded: (chatId: string, opts?: { forceReplace?: boolean }) => Promise<boolean>;
  startNewChat: (folderId?: string | null, modelId?: string) => void;
  /** To the next or previous chat in the list, or to the other half of a split view */
  stepChat: (step: 1 | -1) => void;
  togglePinChat: (chatId: string) => void;
  togglePinModel: (modelId: string) => void;
  pinToSplit: (chatId: string) => Promise<void>;
  closeSplit: (keepChatId?: string) => void;
  swapSplitPanes: () => void;
  /** Puts the message box under that half of the split view */
  writeTo: (chatId: string) => void;
  setSplitRatio: (ratio: number, persist?: boolean) => void;
  deleteChat: (chatId: string) => Promise<void>;
  cancelRun: (chatId: string) => Promise<void>;
  moveChatToFolder: (chatId: string, folderId: string | null) => Promise<void>;
  renameChat: (chatId: string, title: string) => Promise<void>;
  sendPrompt: (prompt: string, opts?: { inSplit?: boolean }) => Promise<void>;
  runSimulation: (
    scenario: "neon_delegation" | "claude_delegation" | "dual_split" | "tool_error"
  ) => Promise<void>;
  handleBackendEventBatch: (events: AppEvent[]) => void;
}

const fileOf = (block: MessageBlockRecord) => {
  try {
    return (JSON.parse(block.metadata_json) as { file?: { path: string; tokens: number } }).file;
  } catch {
    return undefined;
  }
};

/** What the user wrote, without the text of attached files */
export const promptText = (message: MessageRecord) =>
  message.blocks
    .filter((b) => !fileOf(b))
    .map((b) => b.content)
    .join("\n");

const attachedFiles = (message: MessageRecord): DroppedFile[] =>
  message.blocks.flatMap((b) => {
    const file = fileOf(b);
    return file ? [{ id: b.id, path: file.path, tokens: file.tokens }] : [];
  });

/** Whether the next message goes on at the level of the agent's task that this chat began with. The
 *  level stands at the beginning of the prompt, so with another one the model reads the files again.
 *  Only a choice made in this chat counts there, not the one kept for the model */
export const goesOnAsJob = (
  s: Pick<CockpitState, "chats" | "thinkingChats">,
  model: string,
  chatId: string | null
): boolean => {
  const chat = s.chats.find((c) => c.id === chatId);
  return Boolean(
    chat && isAgents(chat) && chat.model_id === model && s.thinkingChats[chat.id] !== model
  );
};

/** How much the model thinks about the next message: what the user chose for it, if the model still
 *  offers it. With null the engine decides */
export const thinkingFor = (
  s: Pick<CockpitState, "models" | "thinkingChoices" | "chats" | "thinkingChats">,
  model: string,
  chatId: string | null
): Reasoning | null =>
  (!goesOnAsJob(s, model, chatId) &&
    reasoningChoices(s.models.find((m) => m.id === model)).find(
      (c) => c === s.thinkingChoices[model]
    )) ||
  null;

/** The parts of a message from the user that are the same however it is sent */
const plainTurn = (
  s: CockpitState,
  model: string,
  chatId: string | null
): Omit<StartTurnRequest, "prompt"> => ({
  chat_id: chatId,
  title: null,
  origin: "me",
  sender_label: "Me",
  model_id: model,
  context: null,
  folder_id: null,
  tools_enabled: s.composerToolsEnabled,
  simulate_error: false,
  reasoning: thinkingFor(s, model, chatId),
  replaces: null,
  keep_files: [],
});

let shopSearchReqId = 0;
let chatSearchReqId = 0;
let searching = false;
/** A text no chat has. Then none has a longer one with it either */
let foundNowhere = "";
let foundNowhereAt = 0;
let bootstrapStarted = false;
let configSaves: Promise<unknown> = Promise.resolve();
let dismissedAutoSplitKey: string | null = null;
const shopQueryCache = new Map<string, ShopModelItem[]>();

export const useCockpitStore = create<CockpitState>((set, get) => ({
  initialized: false,
  config: null,
  models: [],
  modelsPending: false,
  chats: [],
  chatDetails: {},
  liveTelemetry: {},
  memory: null,
  engineHealth: "mock_mode",
  engineDetail: "Initializing GLASSROOM...",
  activity24h: [],
  lmsEnv: null,
  mcpEndpoint: null,
  mcpError: null,
  agentCalls: { last_call: null, last_refusal: null },
  chatsPagedThrough: null,
  hasOlderChats: false,
  searchResults: null,
  voice: {
    status: "standby",
    muted: false,
    stt_model_present: false,
    tts_model_present: false,
    active_runs_watched: 0,
    last_announcement: null,
    interactions: [],
  },

  vscodeWorkspaces: [],
  customWorkspacePaths: [],
  customFolders: DEFAULT_FOLDERS,
  activeDiffReview: null,

  memoryPopoverOpen: false,
  memoryBreakdown: null,
  shopModels: [],
  shopSource: "lmstudio-community",
  shopQuery: "",
  shopNewest: false,
  shopLoading: false,
  shopError: null,
  downloads: {},

  theme: "light",
  backdrop: "clear",
  modelsTab: "installed",
  activeTab: "stream",
  searchQuery: "",
  sidebarOpen: false,
  primaryChatId: null,
  secondaryChatId: null,
  pinnedChatIds: [],
  pinnedModelIds: null,
  splitRatio: 0.5,
  selectedModelId: "",
  testSetVersion: 0,
  inspectedModelId: null,
  voiceMuted: false,
  voicePopoverOpen: false,
  devSimulatorOpen: false,
  composerToolsEnabled: true,
  thinkingChoices: {},
  thinkingChats: {},
  composerDraft: "",
  composerTargetFolder: null,
  composerEdit: null,
  composerChatId: null,
  parkedBoxes: {},
  waitingMessages: {},
  composerFiles: [],
  composerFocus: 0,
  toastMessage: null,
  notices: [],
  glass: DEFAULT_GLASS,
  clarity: DEFAULT_CLARITY,
  zoom: 1,
  unseenFailures: [],
  unseenAnswers: [],
  showThinking: false,
  keysOpen: false,
  sending: false,

  bootstrap: async () => {
    if (bootstrapStarted) return;
    bootstrapStarted = true;
    let state: BootstrapState;
    try {
      state = await api.getBootstrapState();
    } catch (err) {
      // Allow retry if initial IPC bootstrap fails
      bootstrapStarted = false;
      set({ notices: addNotice(get().notices, `GLASSROOM could not start: ${String(err)}`) });
      return;
    }
    const ui = state.ui_state ?? {};

    const systemPrefersDark =
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-color-scheme: dark)").matches;
    const savedTheme: ThemeMode =
      ui.theme === "light" || ui.theme === "dark"
        ? ui.theme
        : systemPrefersDark
          ? "dark"
          : "light";
    document.documentElement.setAttribute("data-theme", savedTheme);
    void api.setWindowTheme(savedTheme);

    const savedBackdrop: BackdropPreset =
      ui.backdrop === "clear" ||
      ui.backdrop === "mesh" ||
      ui.backdrop === "ocean" ||
      ui.backdrop === "daylight"
        ? ui.backdrop
        : "clear";
    const savedMute = typeof ui.voiceMuted === "boolean" ? ui.voiceMuted : false;
    const savedRatio =
      typeof ui.splitRatio === "number" && ui.splitRatio >= 0.14 && ui.splitRatio <= 0.86
        ? ui.splitRatio
        : 0.5;
    const savedPrimary = typeof ui.primaryChatId === "string" ? ui.primaryChatId : null;
    const savedSecondary =
      savedPrimary &&
      typeof ui.secondaryChatId === "string" &&
      ui.secondaryChatId !== savedPrimary
        ? ui.secondaryChatId
        : null;
    const savedCustomFolders = Array.isArray(ui.customFolders)
      ? (ui.customFolders as CustomFolder[])
      : DEFAULT_FOLDERS;
    const savedCustomPaths = Array.isArray(ui.customWorkspacePaths)
      ? (ui.customWorkspacePaths as string[])
      : [];
    const savedPinned = Array.isArray(ui.pinnedChatIds)
      ? (ui.pinnedChatIds as string[])
      : [];
    const savedGlass: GlassSettings = {
      ...DEFAULT_GLASS,
      ...(ui.glass as Partial<GlassSettings> | undefined),
    };
    void applyGlass(savedGlass);
    // Back in the message boxes, also what was waiting to be sent. Nothing goes out by itself
    const unsent = Object.entries((ui.unsent ?? {}) as Record<string, string>).filter(
      ([, text]) => typeof text === "string" && text.trim()
    );
    savedUnsent = JSON.stringify(ui.unsent ?? {});
    const savedClarity =
      typeof ui.clarity === "number" && ui.clarity >= 0 && ui.clarity <= 100
        ? ui.clarity
        : DEFAULT_CLARITY;
    applyClarity(savedClarity);
    const savedZoom = ZOOM_STEPS.find((z) => z === ui.zoom) ?? 1;
    if (savedZoom !== 1) void api.setTextZoom(savedZoom).catch(() => {});

    set({
      initialized: true,
      config: state.config,
      models: state.models,
      modelsPending: state.models_pending,
      chats: state.chats,
      memory: state.memory,
      engineHealth: state.engine_health,
      engineDetail: state.engine_detail,
      activity24h: state.activity_24h,
      lmsEnv: state.lms_env,
      mcpEndpoint: state.mcp_endpoint,
      mcpError: state.mcp_error,
      agentCalls: state.agent_calls,
      voice: state.voice,
      chatsPagedThrough: state.chats[state.chats.length - 1]?.updated_at ?? null,
      hasOlderChats: state.chats.length >= CHAT_PAGE,
      selectedModelId: pickModel(
        state,
        state.chats.find((c) => c.id === savedPrimary)?.model_id ?? ""
      ),
      theme: savedTheme,
      backdrop: savedBackdrop,
      voiceMuted: savedMute,
      splitRatio: savedRatio,
      primaryChatId: savedPrimary,
      secondaryChatId: savedSecondary,
      // The box moves to the open chat right after this and takes its text along
      parkedBoxes: Object.fromEntries(
        unsent
          .filter(([id]) => id !== NEW_CHAT)
          .map(([id, draft]) => [id, { draft, files: [], edit: null, model: "" }])
      ),
      // Until now it was the box of a new chat, and something may be typed there already
      composerDraft: [unsent.find(([id]) => id === NEW_CHAT)?.[1] ?? "", get().composerDraft]
        .filter((text) => text.trim())
        .join("\n\n"),
      pinnedChatIds: savedPinned,
      pinnedModelIds: Array.isArray(ui.pinnedModelIds) ? (ui.pinnedModelIds as string[]) : null,
      customFolders: savedCustomFolders.length ? savedCustomFolders : DEFAULT_FOLDERS,
      customWorkspacePaths: savedCustomPaths,
      glass: savedGlass,
      clarity: savedClarity,
      zoom: savedZoom,
      showThinking: ui.showThinking === true,
      thinkingChoices: (ui.thinkingChoices ?? {}) as Record<string, Reasoning>,
      activeTab: "stream",
    });

    // Open and pinned chats can be older than the first page. Only drop one the backend says is
    // gone; a failed request proves nothing.
    const onFirstPage = new Set(state.chats.map((c) => c.id));
    const elsewhere = [...savedPinned, ...unsent.map(([id]) => id)].filter((id) => !onFirstPage.has(id));
    const wanted = [savedPrimary, savedSecondary, ...elsewhere];
    for (const id of new Set(wanted)) {
      if (!id) continue;
      get()
        .ensureChatLoaded(id)
        .then((exists) => {
          if (!exists) set((s) => withoutChat(s, id));
        })
        .catch(() => {});
    }
    void get().refreshWorkspaces();

    await api.subscribeEvents((batch) => {
      get().handleBackendEventBatch(batch);
    });
    // LM Studio was too slow for the start. If it stays silent, the engine says so by itself
    if (state.models_pending) await loadModelList().catch(() => {});
  },

  refreshModels: async () => {
    try {
      await loadModelList();
    } catch (err) {
      get().showToast(`Model refresh failed: ${String(err)}`);
    }
  },

  refreshWorkspaces: async () => {
    try {
      const discovered = await api.listVscodeWorkspaces();
      const extraPaths = get().customWorkspacePaths;
      const merged = [...discovered];
      for (const p of extraPaths) {
        if (!merged.some((w) => w.path === p)) {
          try {
            const diff = await api.getWorkspaceDiff(p);
            merged.unshift({
              path: diff.repo_path,
              name: diff.repo_name,
              is_git: diff.branch !== "no-git",
              branch: diff.branch,
              files_changed: diff.files_changed,
              total_additions: diff.total_additions,
              total_deletions: diff.total_deletions,
              failed: diff.failed,
              blocked: diff.blocked,
            });
          } catch {}
        }
      }
      set({ vscodeWorkspaces: merged });
    } catch {}
  },

  addCustomWorkspacePath: async (rawPath: string) => {
    const trimmed = rawPath.trim();
    if (!trimmed) return;
    try {
      const diff = await api.getWorkspaceDiff(trimmed);
      const nextPaths = Array.from(new Set([diff.repo_path, ...get().customWorkspacePaths]));
      set({ customWorkspacePaths: nextPaths });
      void api.setUiState("customWorkspacePaths", nextPaths);
      await get().refreshWorkspaces();
      get().showToast(`Linked VS Code folder: ${diff.repo_name}`);
    } catch (err) {
      get().showToast(String(err));
    }
  },

  addCustomFolder: (rawName: string) => {
    const name = rawName.trim();
    if (!name) return;
    const { customFolders } = get();
    if (customFolders.some((f) => f.name.toLowerCase() === name.toLowerCase())) return;
    const plain = name.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "-");
    // Two names of signs only would both be "-"
    const id = plain === "-" || customFolders.some((f) => f.id === plain) ? crypto.randomUUID() : plain;
    const next = [...customFolders, { id, name }];
    set({ customFolders: next });
    void api.setUiState("customFolders", next);
  },

  openWorkspaceDiff: async (repoPath: string) => {
    try {
      const diff = await api.getWorkspaceDiff(repoPath);
      set({ activeDiffReview: diff });
    } catch (err) {
      get().showToast(`Diff inspection failed: ${String(err)}`);
    }
  },

  trustWorkspace: async (repoPath, settings) => {
    try {
      await api.trustWorkspace(repoPath, settings);
      await Promise.all([get().openWorkspaceDiff(repoPath), get().refreshWorkspaces()]);
    } catch (err) {
      get().showToast(String(err));
    }
  },

  openDiffReview: (activeDiffReview) => set({ activeDiffReview }),

  openInVscode: async (path: string) => {
    try {
      await api.openPathInVscode(path);
    } catch (err) {
      get().showToast(String(err));
    }
  },

  toggleModelLoaded: async (modelId, contextLength) => {
    const target = get().models.find((m) => m.id === modelId);
    if (!target) return false;
    try {
      if (target.state === "loaded") {
        set((s) => ({
          models: s.models.map((m) =>
            m.id === modelId ? { ...m, state: "unloading" } : m
          ),
        }));
        turnedOff.add(modelId);
        const models = await api.unloadModel(modelId);
        const memory = await api.getMemorySnapshot();
        const left = models.find((m) => m.state === "loaded");
        set((s) => ({
          models,
          memory,
          // Otherwise the next message would load it again, beside the one that is there
          ...(left && s.selectedModelId === modelId && { selectedModelId: left.id }),
        }));
      } else if (target.state === "unloaded") {
        set((s) => ({
          models: s.models.map((m) =>
            m.id === modelId
              ? { ...m, state: "loading", load_progress_pct: 5 }
              : m
          ),
        }));
        // Without a length the backend uses the profile's default
        const models = await api.loadModel(modelId, contextLength);
        const memory = await api.getMemorySnapshot();
        turnedOff.delete(modelId);
        set((s) => {
          const chosen = models.find((m) => m.id === s.selectedModelId);
          // Who turns one on wants to use it, unless the chosen one is there already
          const keep = chosen?.state === "loaded" || chosen?.state === "loading";
          return { models, memory, ...(!keep && { selectedModelId: modelId }) };
        });
      }
      return true;
    } catch (err) {
      // It says what would help, and that takes longer to read than a passing message stays
      set((s) => ({ notices: addNotice(s.notices, String(err)) }));
      await get().refreshModels();
      return false;
    }
  },

  reloadModel: async (modelId, contextLength) => {
    const before = get().models.find((m) => m.id === modelId);
    if (before?.state !== "loaded") return;
    const chosen = get().selectedModelId;
    if (!(await get().toggleModelLoaded(modelId))) return;
    const meanwhile = get().selectedModelId;
    // Refused, and the reason is on screen: back to how it was
    if (!(await get().toggleModelLoaded(modelId, contextLength))) {
      await get().toggleModelLoaded(modelId, before.active_context_length);
    }
    // Loading takes a while. A model the user chose since then stays chosen
    if ([meanwhile, modelId].includes(get().selectedModelId)) set({ selectedModelId: chosen });
  },

  setProviderMode: async (mode) => {
    try {
      const state = await api.setProviderMode(mode);
      set({
        config: state.config,
        models: state.models,
        selectedModelId: pickModel(state),
        memory: state.memory,
        engineHealth: state.engine_health,
        engineDetail: state.engine_detail,
        lmsEnv: state.lms_env,
        mcpEndpoint: state.mcp_endpoint,
        mcpError: state.mcp_error,
      });
      get().showToast(
        mode === "mock"
          ? "Switched to Zero-Model Mock Mode"
          : "Switched to Live LM Studio MLX Engine"
      );
    } catch (err) {
      get().showToast(String(err));
    }
  },

  updateConfig: (patch) => {
    // A change can depend on the settings before it, so they are saved one after another
    const save = configSaves.then(async () => {
      const cur = get().config;
      if (!cur) return false;
      const change = typeof patch === "function" ? patch(cur) : patch;
      try {
        set({ config: await api.updateConfig(cur, change) });
        return true;
      } catch (err) {
        get().showToast(String(err));
        return false;
      }
    });
    configSaves = save;
    return save;
  },

  setGlass: (patch) => {
    const glass = { ...get().glass, ...patch };
    set({ glass });
    void applyGlass(glass);
    void api.setUiState("glass", glass);
  },

  setClarity: (clarity) => {
    applyClarity(clarity);
    set({ clarity });
    void api.setUiState("clarity", clarity);
  },

  changeZoom: (step) => {
    const at = ZOOM_STEPS.indexOf(get().zoom);
    const zoom = step === 0 ? 1 : (ZOOM_STEPS[at + step] ?? get().zoom);
    if (zoom === get().zoom) return;
    set({ zoom });
    get().showToast(`Text size ${Math.round(zoom * 100)}%`);
    void api.setTextZoom(zoom).catch((err) => get().showToast(String(err)));
    void api.setUiState("zoom", zoom);
  },

  windowFocused: () => set(seen),

  wakeEngine: async () => {
    try {
      await api.wakeEngine();
      await get().refreshModels();
    } catch (err) {
      get().showToast(String(err));
    }
  },

  setTheme: (theme) => {
    document.documentElement.setAttribute("data-theme", theme);
    void api.setWindowTheme(theme);
    set({ theme });
    void api.setUiState("theme", theme);
  },

  toggleTheme: () => {
    const next: ThemeMode = get().theme === "dark" ? "light" : "dark";
    get().setTheme(next);
  },

  setBackdrop: (backdrop) => {
    set({ backdrop });
    void api.setUiState("backdrop", backdrop);
  },

  setModelsTab: (modelsTab) => set({ modelsTab }),

  setActiveTab: (activeTab) => {
    set({ activeTab, sidebarOpen: false });
    if (activeTab === "folders") {
      void get().refreshWorkspaces();
    }
  },

  setSearchQuery: (searchQuery) => {
    set({ searchQuery });
    const reqId = ++chatSearchReqId;
    if (!searchQuery.trim()) {
      foundNowhere = "";
      set({ searchResults: null });
      return;
    }
    // One search at a time: with many chats each takes a while, and every pause in typing would
    // start another. The one that runs goes on with the latest text
    const search = async () => {
      if (searching) return;
      searching = true;
      try {
        for (let query = get().searchQuery.trim(); query; query = get().searchQuery.trim()) {
          const asked = chatSearchReqId;
          const hopeless =
            foundNowhere !== "" && query.includes(foundNowhere) && Date.now() - foundNowhereAt < 5000;
          const found = hopeless ? [] : await api.searchChats(query).catch(() => null);
          if (found && !found.length && !hopeless) {
            foundNowhere = query;
            // Only while typing goes on: a new answer may have it
            foundNowhereAt = Date.now();
          }
          if (asked !== chatSearchReqId) continue;
          if (found) set({ searchResults: found });
          return;
        }
      } finally {
        searching = false;
      }
    };
    window.setTimeout(() => {
      if (reqId === chatSearchReqId) void search();
    }, 180);
  },
  // The list marks failed chats itself, so opening it counts as having seen them. A wide window
  // always shows it, and Esc would first have to close what nobody sees
  setSidebarOpen: (open) => {
    const sidebarOpen = open && window.innerWidth < WIDE;
    set((s) => ({ sidebarOpen, unseenFailures: sidebarOpen ? [] : s.unseenFailures }));
  },
  loadOlderChats: async () => {
    // Everything newer than the last loaded page is in the list, so counting it gives the offset
    // even after chats were added, deleted or opened from search
    const through = get().chatsPagedThrough;
    const offset = through ? get().chats.filter((c) => c.updated_at >= through).length : 0;
    try {
      const page = await api.listChats(offset);
      set((s) => ({
        chats: mergeChats(s.chats, page),
        chatsPagedThrough: page[page.length - 1]?.updated_at ?? s.chatsPagedThrough,
        hasOlderChats: page.length >= CHAT_PAGE,
      }));
    } catch (err) {
      get().showToast(String(err));
    }
  },
  setSelectedModelId: (selectedModelId) => {
    set({ selectedModelId });
    warmUp();
  },

  markAnswer: async (msg, mark) => {
    const next = msg.mark === mark ? null : mark;
    try {
      await api.markAnswer(msg.id, next);
      set((s) => {
        const detail = s.chatDetails[msg.chat_id];
        if (!detail) return {};
        const messages = detail.messages.map((m) => (m.id === msg.id ? { ...m, mark: next } : m));
        return { chatDetails: { ...s.chatDetails, [msg.chat_id]: { ...detail, messages } } };
      });
    } catch (err) {
      get().showToast(String(err));
    }
  },

  saveTest: async (msg) => {
    try {
      await api.saveTest(msg.id);
      get().showToast(
        msg.mark === "right"
          ? "Saved to your test set, under Models"
          : "Saved. Enter the right answer under Models, Test Set"
      );
    } catch (err) {
      get().showToast(String(err));
    }
  },
  openInspector: (inspectedModelId) => set({ inspectedModelId }),

  toggleVoiceMuted: () => {
    const next = !get().voiceMuted;
    set({ voiceMuted: next });
    void api.setUiState("voiceMuted", next);
    void api
      .voiceSetMuted(next)
      .then((voice) => set({ voice }))
      .catch(() => {});
  },
  setVoicePopoverOpen: (voicePopoverOpen) => {
    set({ voicePopoverOpen });
    // Closed while it listens: the user doesn't want to say it after all
    if (!voicePopoverOpen && get().voice.status === "listening") void get().voiceStopSpeaking();
  },
  setMemoryPopoverOpen: (memoryPopoverOpen) => {
    set({ memoryPopoverOpen });
  },
  refreshMemoryBreakdown: async () => {
    try {
      const breakdown = await api.getMemoryBreakdown();
      set({ memoryBreakdown: breakdown, memory: breakdown.snapshot });
    } catch {}
  },
  setShopSource: (shopSource) => set({ shopSource }),
  setShopQuery: (shopQuery) => set({ shopQuery }),
  setShopNewest: (shopNewest) => set({ shopNewest }),
  fetchModelShop: async (again = false) => {
    const { shopSource, shopQuery, shopNewest, config } = get();
    // What a model needs depends on these settings
    const p = config?.profiles?.[config.active_profile];
    const sizes = [p?.default_context_length, p?.max_concurrent_streams, p?.metal_budget_gb].join();
    const cacheKey = `${shopSource}::${shopNewest}::${sizes}::${shopQuery.trim().toLowerCase()}`;
    const reqId = ++shopSearchReqId;
    const known = again ? undefined : shopQueryCache.get(cacheKey);
    if (known) {
      set({ shopModels: known, shopLoading: false, shopError: null });
      return;
    }
    set({ shopLoading: true });
    try {
      const items = await api.searchModelShop(shopSource, shopQuery, shopNewest);
      if (shopQueryCache.size > 48) {
        const oldest = shopQueryCache.keys().next().value;
        if (oldest !== undefined) shopQueryCache.delete(oldest);
      }
      shopQueryCache.set(cacheKey, items);
      if (reqId !== shopSearchReqId) return;
      set({ shopModels: items, shopLoading: false, shopError: null });
    } catch (err) {
      if (reqId !== shopSearchReqId) return;
      set({ shopModels: [], shopLoading: false, shopError: String(err) });
    }
  },
  downloadShopModel: async (item) => {
    try {
      await api.downloadShopModel(item);
    } catch (err) {
      get().showToast(String(err));
    }
  },
  downloadSttModel: async () => {
    try {
      await api.downloadSttModel();
    } catch (err) {
      get().showToast(String(err));
    }
  },
  downloadTtsModel: async () => {
    try {
      await api.downloadTtsModel();
    } catch (err) {
      get().showToast(String(err));
    }
  },
  voiceTogglePushToTalk: async () => {
    const cur = get().voice.status;
    set({ voicePopoverOpen: true });
    try {
      if (cur === "listening") {
        await api.voiceStopListening();
      } else {
        const snap = await api.voiceStartListening();
        set({ voice: snap });
      }
    } catch (err) {
      if (String(err) !== VOICE_STOPPED) get().showToast(String(err));
    }
  },
  voiceSendDirective: async (transcript: string) => {
    const trimmed = transcript.trim();
    if (!trimmed) return;
    try {
      await api.voiceSendDirective(trimmed);
    } catch (err) {
      if (String(err) !== VOICE_STOPPED) get().showToast(`Voice Director: ${String(err)}`);
    }
  },
  voiceStopSpeaking: async () => {
    try {
      const voice = await api.voiceStopSpeaking();
      set({ voice });
    } catch {}
  },
  voicePromoteQa: async (interactionId: string) => {
    try {
      const chat = await api.voicePromoteQa(interactionId);
      await get().openChat(chat.id);
      set({ voicePopoverOpen: false });
      get().showToast(`Promoted Voice Q&A to "${chat.title}"`);
    } catch (err) {
      get().showToast(String(err));
    }
  },

  setDevSimulatorOpen: (devSimulatorOpen) => set({ devSimulatorOpen }),
  toggleDevSimulator: () => set((s) => ({ devSimulatorOpen: !s.devSimulatorOpen })),
  setThinkingChoice: (model, choice) => {
    const { [model]: _, ...others } = get().thinkingChoices;
    const thinkingChoices = choice ? { ...others, [model]: choice } : others;
    const chatId = composerTarget(get());
    set((s) => ({
      thinkingChoices,
      ...(chatId && { thinkingChats: { ...s.thinkingChats, [chatId]: model } }),
    }));
    void api.setUiState("thinkingChoices", thinkingChoices);
  },

  toggleComposerTools: () =>
    set((s) => ({ composerToolsEnabled: !s.composerToolsEnabled })),
  setComposerDraft: (composerDraft) => {
    set({ composerDraft });
    warmUp();
  },
  setComposerTargetFolder: (composerTargetFolder) => set({ composerTargetFolder }),

  focusComposer: () =>
    set((s) => ({ composerFocus: s.composerFocus + 1, sidebarOpen: false, activeTab: "stream" })),

  attachFiles: async (chosen) => {
    const files: DroppedFile[] = [];
    const problems: string[] = [];
    if (chosen.length > MAX_FILES) problems.push(`Only the first ${MAX_FILES} files were added.`);
    for (const file of chosen.slice(0, MAX_FILES)) {
      try {
        if (file.size > MAX_FILE_BYTES) {
          throw `${file.name} is larger than 50 MB.`;
        }
        const added = await api.addFile(file.name, new Uint8Array(await file.arrayBuffer()));
        files.push(added);
        if (added.note) problems.push(added.note);
      } catch (err) {
        problems.push(String(err));
      }
    }
    get().handleBackendEventBatch([
      { type: "files_dropped", payload: { files, problems, at: null } },
    ]);
  },

  chatAboutChanges: async (repoPath, name) => {
    try {
      const file = await api.attachChanges(repoPath);
      get().startNewChat("coding");
      // Text that waits there for a new chat stays. Changes attached before are out of date
      const old = get().composerFiles.filter((f) => f.path === file.path);
      old.forEach((f) => get().removeComposerFile(f.id));
      set((s) => ({ composerFiles: [...s.composerFiles, file] }));
      if (!get().composerDraft.trim()) {
        get().setComposerDraft(`These are my uncommitted changes in ${name}. `);
      }
      get().focusComposer();
    } catch (err) {
      get().showToast(String(err));
    }
  },

  removeComposerFile: (id) => {
    set((s) => ({
      composerFiles: s.composerFiles.filter((f) => f.id !== id),
      composerEdit: s.composerEdit && {
        ...s.composerEdit,
        files: s.composerEdit.files.filter((f) => f.id !== id),
      },
    }));
    void api.forgetDropped([id]).catch(() => {});
  },

  queueMessage: () => {
    const s = get();
    const chatId = composerTarget(s);
    if (!chatId || !s.composerDraft.trim()) return;
    if (s.composerEdit) {
      s.showToast("Wait for the current response or click Stop first.");
      return;
    }
    const earlier = s.waitingMessages[chatId];
    const waiting: WaitingMessage = {
      text: [earlier?.text, s.composerDraft.trim()].filter(Boolean).join("\n\n"),
      files: [...(earlier?.files ?? []), ...s.composerFiles],
      model: s.selectedModelId,
      reasoning: thinkingFor(s, s.selectedModelId, chatId),
    };
    set({
      waitingMessages: { ...s.waitingMessages, [chatId]: waiting },
      composerDraft: "",
      composerFiles: [],
    });
  },
  takeBack: (chatId) => {
    set((s) => backInBox(s, chatId, s.waitingMessages[chatId]));
    if (boxChat(get()) === chatId) get().focusComposer();
  },
  sendWaiting: async (chatId) => {
    const s = get();
    const message = s.waitingMessages[chatId];
    if (!message) return;
    const { [chatId]: _, ...waitingMessages } = s.waitingMessages;
    set({ waitingMessages });
    try {
      const model = pickModel(s, message.model);
      if (!model) throw "There is no model to send it to";
      await api.sendChatMessage(
        {
          ...plainTurn(s, model, chatId),
          // As chosen when it was written. Another model goes by its own choice
          ...(model === message.model && { reasoning: message.reasoning }),
          prompt: message.text,
        },
        message.files.map((f) => f.id)
      );
    } catch (err) {
      if (!get().chats.some((c) => c.id === chatId)) return;
      set((now) => backInBox(now, chatId, message));
      get().showToast(`Your next message wasn't sent and is back in the message box. ${String(err)}`);
      return;
    }
    // It is on its way, so a failure from here on must not bring it back
    await get().ensureChatLoaded(chatId).catch(() => {});
  },
  setShowThinking: (showThinking) => {
    set({ showThinking });
    void api.setUiState("showThinking", showThinking);
  },
  setKeysOpen: (keysOpen) => set({ keysOpen }),

  startEdit: (chatId, message) => {
    set({ composerChatId: chatId });
    const s = get();
    if (composerTarget(s) !== chatId) return;
    set({
      composerEdit: {
        chatId,
        messageId: message.id,
        files: attachedFiles(message),
        draftBefore: s.composerEdit?.draftBefore ?? s.composerDraft,
      },
      composerDraft: promptText(message),
    });
    get().focusComposer();
  },
  cancelEdit: () => set(withoutEdit),

  retryAnswer: async (chatId, message) => {
    const s = get();
    if (s.sending) return;
    const own = s.chats.find((c) => c.id === chatId)?.model_id ?? "";
    const model = nextModel(s, chatId, own);
    if (!model) {
      s.showToast("There is no model to ask. Is LM Studio running?");
      return;
    }
    set({ sending: true });
    try {
      await api.sendChatMessage(
        {
          ...plainTurn(s, model, chatId),
          prompt: promptText(message),
          replaces: message.id,
          keep_files: attachedFiles(message).map((f) => f.id),
        },
        []
      );
      await get().ensureChatLoaded(chatId);
    } catch (err) {
      get().showToast(String(err));
    } finally {
      set({ sending: false });
    }
  },

  showToast: (msg) => {
    set({ toastMessage: msg });
    window.setTimeout(() => {
      if (get().toastMessage === msg) {
        set({ toastMessage: null });
      }
    }, 5200);
  },

  dismissNotice: (id) => set((s) => ({ notices: s.notices.filter((n) => n.id !== id) })),

  unloadFromNotice: async ({ id, unload_model }) => {
    const model = get().models.find((m) => m.id === unload_model);
    if (model && get().chats.some((c) => c.model_id === model.id && isLiveStatus(c.status))) {
      get().showToast(`${model.display_name} is answering now. Stop that first.`);
      return;
    }
    get().dismissNotice(id);
    if (model?.state === "loaded") await get().toggleModelLoaded(model.id);
  },

  ensureChatLoaded: async (chatId, opts) => {
    const detail = await api.getChatDetail(chatId);
    if (!detail) return false;
    // A chat opened from search can be older than the loaded pages
    set((s) => ({ chats: mergeChats(s.chats, [detail.chat]) }));
    set((s) => {
      const existing = s.chatDetails[chatId];
      // Merge DB snapshot carefully when a chat is actively streaming so 250ms-lagged DB rows never wipe live deltas
      if (existing && !opts?.forceReplace && isBusyStatus(detail.chat.status)) {
        const mergedMessages = detail.messages.map((dbMsg) => {
          const liveMsg = existing.messages.find((m) => m.id === dbMsg.id);
          if (!liveMsg) return dbMsg;
          const dbChars = dbMsg.blocks.reduce((sum, b) => sum + b.content.length, 0);
          const liveChars = liveMsg.blocks.reduce((sum, b) => sum + b.content.length, 0);
          return liveChars > dbChars ? liveMsg : dbMsg;
        });
        for (const liveMsg of existing.messages) {
          if (!mergedMessages.some((m) => m.id === liveMsg.id)) {
            mergedMessages.push(liveMsg);
          }
        }
        return {
          chatDetails: {
            ...s.chatDetails,
            [chatId]: { chat: detail.chat, messages: mergedMessages },
          },
        };
      }
      return {
        chatDetails: {
          ...s.chatDetails,
          [chatId]: detail,
        },
      };
    });
    return true;
  },

  openChat: async (chatId, opts) => {
    if (opts?.inSplit) return get().pinToSplit(chatId);
    const { primaryChatId, secondaryChatId } = get();
    // Switch first and load after, so a slow chat can't take over from one clicked later
    const inPair = opts?.keepSplit && (chatId === primaryChatId || chatId === secondaryChatId);
    set({
      sidebarOpen: false,
      activeTab: "stream",
      composerChatId: chatId,
      ...(!inPair && { primaryChatId: chatId, secondaryChatId: null }),
    });
    if (!inPair) {
      void api.setUiState("primaryChatId", chatId);
      void api.setUiState("secondaryChatId", null);
    }
    try {
      if (!(await get().ensureChatLoaded(chatId))) {
        set((s) => withoutChat(s, chatId));
        get().showToast("That chat no longer exists");
      }
    } catch (err) {
      get().showToast(String(err));
    }
  },

  startNewChat: (folderId, modelId) => {
    const s = get();
    const waiting = s.parkedBoxes[NEW_CHAT];
    set({
      ...(waiting &&
        modelId && {
          parkedBoxes: { ...s.parkedBoxes, [NEW_CHAT]: { ...waiting, model: modelId } },
        }),
      primaryChatId: null,
      secondaryChatId: null,
      activeTab: "stream",
      sidebarOpen: false,
      composerTargetFolder: folderId ?? null,
      selectedModelId: modelId ?? get().selectedModelId,
    });
    void api.setUiState("primaryChatId", null);
    void api.setUiState("secondaryChatId", null);
  },

  stepChat: (step) => {
    const s = get();
    if (s.activeTab === "stream" && isSplitView(s)) {
      const other = boxChat(s) === s.primaryChatId ? s.secondaryChatId : s.primaryChatId;
      if (other) s.writeTo(other);
      return;
    }
    const order = chatOrder(s);
    if (!order.length) return;
    const at = order.findIndex((c) => c.id === s.primaryChatId);
    const next = at < 0 ? 0 : (at + step + order.length) % order.length;
    void s.openChat(order[next].id);
  },

  togglePinChat: (chatId) => {
    const cur = get().pinnedChatIds;
    const next = cur.includes(chatId)
      ? cur.filter((id) => id !== chatId)
      : [chatId, ...cur];
    set({ pinnedChatIds: next });
    void api.setUiState("pinnedChatIds", next);
  },

  togglePinModel: (modelId) => {
    const cur = pinnedModels(get());
    const next = cur.includes(modelId) ? cur.filter((id) => id !== modelId) : [...cur, modelId];
    set({ pinnedModelIds: next });
    void api.setUiState("pinnedModelIds", next);
  },

  pinToSplit: async (chatId) => {
    const { chats } = get();
    // The chat being written to stays, whichever half it is in
    let left = boxChat(get());
    let right: string | null = chatId;

    if (!left || left === chatId) {
      const other = chats.find((c) => c.id !== chatId);
      left = chatId;
      right = other?.id ?? null;
    }

    set({
      primaryChatId: left,
      secondaryChatId: right,
      activeTab: "stream",
      sidebarOpen: false,
    });
    void api.setUiState("primaryChatId", left);
    void api.setUiState("secondaryChatId", right);
    const ids = [left, right].filter((id): id is string => Boolean(id));
    try {
      await Promise.all(ids.map((id) => get().ensureChatLoaded(id)));
    } catch (err) {
      get().showToast(String(err));
    }
  },

  closeSplit: (keepChatId) => {
    const keep = keepChatId ?? boxChat(get());
    const liveKey = get()
      .chats.filter((c) => isLiveStatus(c.status))
      .map((c) => c.id)
      .sort()
      .join(",");
    if (liveKey) {
      dismissedAutoSplitKey = liveKey;
    }
    set({
      primaryChatId: keep,
      secondaryChatId: null,
      activeTab: "stream",
    });
    void api.setUiState("primaryChatId", keep);
    void api.setUiState("secondaryChatId", null);
  },

  swapSplitPanes: () => {
    const { primaryChatId, secondaryChatId } = get();
    set({
      primaryChatId: secondaryChatId,
      secondaryChatId: primaryChatId,
    });
    void api.setUiState("primaryChatId", secondaryChatId);
    void api.setUiState("secondaryChatId", primaryChatId);
  },

  writeTo: (chatId) => {
    set({ composerChatId: chatId });
    get().focusComposer();
  },

  setSplitRatio: (ratio, persist = false) => {
    const clamped = Math.max(0.14, Math.min(0.86, ratio));
    set({ splitRatio: clamped });
    if (persist) {
      void api.setUiState("splitRatio", clamped);
    }
  },

  deleteChat: async (chatId) => {
    const s = get();
    const unsent = [
      ...(s.parkedBoxes[chatId]?.files ?? []),
      ...(s.waitingMessages[chatId]?.files ?? []),
    ];
    try {
      await api.deleteChat(chatId);
    } catch (err) {
      get().showToast(String(err));
      return;
    }
    if (unsent.length) void api.forgetDropped(unsent.map((f) => f.id)).catch(() => {});
    set((s) => withoutChat(s, chatId));
    const { primaryChatId, secondaryChatId, pinnedChatIds } = get();
    void api.setUiState("primaryChatId", primaryChatId);
    void api.setUiState("secondaryChatId", secondaryChatId);
    void api.setUiState("pinnedChatIds", pinnedChatIds);
  },

  cancelRun: async (chatId) => {
    try {
      const stopped = await api.cancelRun(chatId);
      // The message that waited says so itself when it comes back
      if (stopped && !get().waitingMessages[chatId]) {
        get().showToast("Stopped local generation");
      }
    } catch (err) {
      get().showToast(`Could not stop run: ${String(err)}`);
    }
  },

  moveChatToFolder: async (chatId, folderId) => {
    try {
      await api.updateChatFolder(chatId, folderId);
      set((s) => withChat(s, chatId, { folder_id: folderId }));
    } catch (err) {
      get().showToast(String(err));
    }
  },

  renameChat: async (chatId, title) => {
    const name = title.replace(/\s+/g, " ").trim();
    if (!name || name === get().chats.find((c) => c.id === chatId)?.title) return;
    try {
      await api.renameChat(chatId, name);
      set((s) => withChat(s, chatId, { title: name }));
    } catch (err) {
      get().showToast(String(err));
    }
  },

  sendPrompt: async (prompt, opts) => {
    const trimmed = prompt.trim();
    if (!trimmed || get().sending) return;
    // Where the message goes is settled now. LM Studio can take half a minute to start, and the
    // user may have opened another chat by then
    const asked = get();
    const owner = boxChat(asked);
    const continueExisting = opts?.inSplit ? null : composerTarget(asked);
    const edit = asked.composerEdit?.chatId === continueExisting ? asked.composerEdit : null;
    const files = asked.composerFiles.map((f) => f.id);
    set({ sending: true });
    try {
      const { selectedModelId, engineHealth } = asked;
      if (!selectedModelId && (engineHealth === "offline" || engineHealth === "waking_engine")) {
        // No model list because LM Studio is closed or only starting. Open it instead of giving up
        get().showToast("Starting LM Studio...");
        await get().wakeEngine();
      } else if (!selectedModelId && asked.modelsPending) {
        await loadModelList();
      }
      const state = get();
      const existingChat = state.chats.find((c) => c.id === continueExisting);
      const model =
        boxChat(state) === owner
          ? state.selectedModelId
          : pickModel(
              state,
              ...[state.parkedBoxes[owner ?? NEW_CHAT]?.model, existingChat?.model_id].filter(
                (id): id is string => Boolean(id)
              )
            );
      if (!model) {
        get().showToast(
          state.engineHealth === "offline"
            ? `There is no model to send to. ${state.engineDetail}`
            : state.engineHealth === "waking_engine"
              ? "LM Studio is still starting. Try again in a moment."
              : "No model is installed yet. Get one in the Model Shop, under Models."
        );
        return;
      }
      if (existingChat && isBusyStatus(existingChat.status)) {
        get().showToast("This chat is still running. Wait, or click Stop first.");
        return;
      }

      turnedOff.delete(model);
      const started = await api.sendChatMessage(
        {
          ...plainTurn(state, model, continueExisting),
          prompt: trimmed,
          folder_id: continueExisting ? null : asked.composerTargetFolder,
          replaces: edit?.messageId ?? null,
          keep_files: edit?.files.map((f) => f.id) ?? [],
        },
        files
      );

      const chatId = started.chat.id;
      set((s) => {
        // Keep whatever was typed while the message was on its way, also right behind it
        const leftOf = (draft: string) =>
          draft.startsWith(prompt)
            ? [edit?.draftBefore, draft.slice(prompt.length).trimStart()].filter(Boolean).join("\n")
            : draft;
        const withoutSent = (b: Omit<ParkedBox, "model">) => ({
          draft: leftOf(b.draft),
          files: b.files.filter((f) => !files.includes(f.id)),
          edit: b.edit === edit ? null : b.edit,
        });
        const here = withoutSent({
          draft: s.composerDraft,
          files: s.composerFiles,
          edit: s.composerEdit,
        });
        // The box may have moved meanwhile, and then the sent text waits at its chat
        const parked = s.parkedBoxes[owner ?? NEW_CHAT];
        return {
          chats: mergeChats(s.chats, [started.chat]),
          ...(!continueExisting && { composerTargetFolder: null }),
          composerDraft: here.draft,
          composerFiles: here.files,
          composerEdit: here.edit,
          ...(parked && {
            parkedBoxes: {
              ...s.parkedBoxes,
              [owner ?? NEW_CHAT]: { ...parked, ...withoutSent(parked) },
            },
          }),
        };
      });
      const now = get();
      const stayed = now.primaryChatId === asked.primaryChatId && now.activeTab === asked.activeTab;
      const inView =
        now.activeTab === "stream" && [now.primaryChatId, now.secondaryChatId].includes(chatId);
      if (stayed && !inView && !continueExisting) {
        const beside = opts?.inSplit ? boxChat(asked) : null;
        const [left, right] = beside ? [beside, chatId] : [chatId, null];
        set({
          primaryChatId: left,
          secondaryChatId: right,
          activeTab: "stream",
          // The box stood for this chat before it existed, so what was typed since goes with it
          ...(!owner && {
            composerDraft: "",
            composerFiles: [],
            parkedBoxes: {
              ...now.parkedBoxes,
              [chatId]: {
                draft: now.composerDraft,
                files: now.composerFiles,
                edit: null,
                model: now.selectedModelId,
              },
            },
          }),
        });
        void api.setUiState("primaryChatId", left);
        void api.setUiState("secondaryChatId", right);
      } else if (!inView) {
        get().showToast(`Sent. The answer arrives in "${started.chat.title}"`);
      }
      await get().ensureChatLoaded(chatId);
    } catch (err) {
      get().showToast(String(err));
    } finally {
      set({ sending: false });
    }
  },

  runSimulation: async (scenario) => {
    try {
      const turns = await api.simulateScenario(scenario);
      for (const t of turns) {
        await get().ensureChatLoaded(t.chat.id);
      }
      if (turns.length >= 2) {
        set({
          primaryChatId: turns[0].chat.id,
          secondaryChatId: turns[1].chat.id,
          activeTab: "stream",
          devSimulatorOpen: false,
        });
        void api.setUiState("primaryChatId", turns[0].chat.id);
        void api.setUiState("secondaryChatId", turns[1].chat.id);
      } else if (turns.length === 1) {
        const currentPrimary = get().primaryChatId;
        const primaryIsLive = Boolean(
          currentPrimary &&
            isLiveStatus(
              get().chats.find((c) => c.id === currentPrimary)?.status ?? ""
            )
        );
        if (
          primaryIsLive &&
          currentPrimary &&
          currentPrimary !== turns[0].chat.id &&
          splitsByItself(get().config)
        ) {
          set({
            secondaryChatId: turns[0].chat.id,
            activeTab: "stream",
            devSimulatorOpen: false,
          });
        } else {
          set({
            primaryChatId: turns[0].chat.id,
            secondaryChatId: null,
            activeTab: "stream",
            devSimulatorOpen: false,
          });
        }
      }
    } catch (err) {
      get().showToast(String(err));
    }
  },

  handleBackendEventBatch: (events) => {
    // A file dropped on one half of a split view is for the chat there. The message box moves first
    for (const evt of events) {
      const at = evt.type === "files_dropped" && evt.payload.files.length ? evt.payload.at : null;
      const half = at && chatAt(...at);
      if (half && half !== composerTarget(get()) && isSplitView(get())) {
        set({ composerChatId: half });
      }
    }
    const toFetch = new Set<string>();
    const forceReplaceIds = new Set<string>();
    let toastToShow: string | null = null;
    let resyncList = false;
    let filesArrived = false;

    set((s) => {
      let models = s.models;
      let modelsPending = s.modelsPending;
      let notices = s.notices;
      let memory = s.memory;
      let activity24h = s.activity24h;
      let config = s.config;
      let engineHealth = s.engineHealth;
      let engineDetail = s.engineDetail;
      let chats = s.chats;
      let chatDetails = s.chatDetails;
      let liveTelemetry = s.liveTelemetry;
      let primaryChatId = s.primaryChatId;
      let secondaryChatId = s.secondaryChatId;
      let activeTab = s.activeTab;
      let voice = s.voice;
      let selectedModelId = s.selectedModelId;
      let testSetVersion = s.testSetVersion;
      let downloads = s.downloads;
      let mcpEndpoint = s.mcpEndpoint;
      let mcpError = s.mcpError;
      let agentCalls = s.agentCalls;
      let searchResults = s.searchResults;
      let pinnedChatIds = s.pinnedChatIds;
      let unseenFailures = s.unseenFailures;
      let unseenAnswers = s.unseenAnswers;
      let waitingMessages = s.waitingMessages;
      let composerFiles = s.composerFiles;
      let parkedBoxes = s.parkedBoxes;

      for (const evt of events) {
        switch (evt.type) {
          case "models_updated":
            models = evt.payload;
            modelsPending = false;
            selectedModelId = pickModel({ models, config }, selectedModelId);
            // An offer to unload is pointless once the model is gone
            notices = notices.filter(
              (n) =>
                !n.unload_model ||
                models.some((m) => m.id === n.unload_model && m.state === "loaded")
            );
            break;
          case "model_load_progress":
            models = models.map((m) =>
              m.id === evt.payload.model_id
                ? {
                    ...m,
                    load_progress_pct: evt.payload.pct,
                    state: evt.payload.state as ModelInfo["state"],
                  }
                : m
            );
            break;
          case "memory_updated":
            memory = evt.payload;
            break;
          case "activity_updated":
            activity24h = evt.payload;
            break;
          case "settings_changed":
            // LM Studio has come while the app was open. Where it is was only looked up at the start
            if (config?.provider_mode === "mock" && evt.payload.provider_mode === "live" && !s.lmsEnv?.lms_path) {
              void api
                .getBootstrapState()
                .then((state) => set({ lmsEnv: state.lms_env }))
                .catch(() => {});
            }
            config = evt.payload;
            break;
          case "engine_health_changed":
            engineHealth = evt.payload.health;
            engineDetail = evt.payload.detail;
            break;
          case "chat_updated": {
            const updated = evt.payload;
            const prevChat = chats.find((c) => c.id === updated.id);
            const wasBusy = prevChat ? isBusyStatus(prevChat.status) : false;
            const nowDone =
              updated.status === "completed" ||
              updated.status === "failed" ||
              updated.status === "cancelled";

            if (!wasBusy && isBusyStatus(updated.status) && liveTelemetry[updated.id]) {
              // A new turn: drop the previous turn's speed and token counts
              liveTelemetry = { ...liveTelemetry };
              delete liveTelemetry[updated.id];
            }

            // A new name alone is no reason to jump to the top
            chats =
              prevChat?.updated_at === updated.updated_at
                ? chats.map((c) => (c.id === updated.id ? updated : c))
                : prevChat
                  ? [updated, ...chats.filter((c) => c.id !== updated.id)]
                  : mergeChats(chats, [updated]);
            searchResults = searchResults?.map((c) => (c.id === updated.id ? updated : c)) ?? null;
            if (chatDetails[updated.id]) {
              chatDetails = {
                ...chatDetails,
                [updated.id]: {
                  ...chatDetails[updated.id],
                  chat: updated,
                },
              };
            }
            if (wasBusy && nowDone) {
              if (updated.id === primaryChatId || updated.id === secondaryChatId) {
                toFetch.add(updated.id);
              } else {
                const seen = { chats, chatDetails, liveTelemetry, primaryChatId, secondaryChatId };
                ({ chatDetails, liveTelemetry } = withoutUnseen(seen, updated.id));
              }
            }
            const inView = chatsInView({ activeTab, primaryChatId, secondaryChatId }).includes(
              updated.id
            );
            if (wasBusy && updated.status === "failed" && !inView) {
              unseenFailures = [...unseenFailures, updated.id];
            } else if (
              wasBusy &&
              updated.status === "completed" &&
              !inView &&
              !isAgents(updated) &&
              // It goes on at once
              !waitingMessages[updated.id]
            ) {
              unseenAnswers = [...unseenAnswers, updated.id];
            } else if (isBusyStatus(updated.status)) {
              unseenFailures = unseenFailures.filter((id) => id !== updated.id);
              unseenAnswers = unseenAnswers.filter((id) => id !== updated.id);
            }
            const liveChats = chats.filter((c) => isLiveStatus(c.status));
            const liveKey = liveChats
              .map((c) => c.id)
              .sort()
              .join(",");
            if (liveChats.length < 2) {
              dismissedAutoSplitKey = null;
            }
            if (
              liveChats.length >= 2 &&
              splitsByItself(s.config) &&
              !secondaryChatId &&
              dismissedAutoSplitKey !== liveKey &&
              // Never take away a finished chat the user is reading, or a new one being written
              liveChats.some((c) => c.id === primaryChatId)
            ) {
              secondaryChatId = (liveChats.find((c) => c.id !== primaryChatId) as ChatRecord).id;
              if (!chatDetails[secondaryChatId]) toFetch.add(secondaryChatId);
            }
            break;
          }
          case "chat_deleted": {
            const before = {
              ...s,
              chats,
              chatDetails,
              primaryChatId,
              secondaryChatId,
              searchResults,
              pinnedChatIds,
              unseenFailures,
              unseenAnswers,
              parkedBoxes,
              waitingMessages,
            };
            ({
              chats,
              chatDetails,
              primaryChatId,
              secondaryChatId,
              searchResults,
              pinnedChatIds,
              unseenFailures,
              unseenAnswers,
              parkedBoxes,
              waitingMessages,
            } = { ...before, ...withoutChat(before, evt.payload.chat_id) });
            toFetch.delete(evt.payload.chat_id);
            break;
          }
          case "orchestrator_request_received": {
            const p = evt.payload;
            const waits = chats.find((c) => c.id === p.chat_id)?.status === "queued";
            toFetch.add(p.chat_id);
            if (
              !waits &&
              primaryChatId &&
              primaryChatId !== p.chat_id &&
              !secondaryChatId &&
              splitsByItself(s.config) &&
              isLiveStatus(chats.find((c) => c.id === primaryChatId)?.status ?? "")
            ) {
              secondaryChatId = p.chat_id;
            }
            break;
          }
          case "orchestrator_request_completed": {
            // The list and the menu bar show the others
            if (evt.payload.status === "failed") {
              toastToShow = `A job from ${evt.payload.sender_label} failed`;
            }
            break;
          }
          case "download_progress": {
            const d = evt.payload;
            downloads = { ...downloads, [d.id]: d };
            if (d.status === "completed") {
              toastToShow = `${d.label} is ready`;
            } else if (d.status === "failed") {
              toastToShow = `Download of ${d.label} failed: ${d.error ?? "unknown error"}`;
            }
            break;
          }
          case "agent_called":
            agentCalls = evt.payload;
            break;
          case "mcp_status_changed":
            mcpEndpoint = evt.payload.endpoint;
            mcpError = evt.payload.error;
            break;
          case "notice":
            // Said while nobody can see the window, a passing message would be gone unread
            if (evt.payload.lasting || document.hidden) {
              notices = addNotice(notices, evt.payload.message, evt.payload.unload_model);
            } else {
              toastToShow = evt.payload.message;
            }
            break;
          case "voice_state_updated":
            voice = evt.payload;
            break;
          case "voice_chat_spawned": {
            const { chat_id, open_in_split } = evt.payload;
            toFetch.add(chat_id);
            if (open_in_split && primaryChatId && primaryChatId !== chat_id) {
              // Beside the chat being written to, which stays
              if (secondaryChatId && s.composerChatId === secondaryChatId) primaryChatId = chat_id;
              else secondaryChatId = chat_id;
            } else {
              primaryChatId = chat_id;
            }
            activeTab = "stream";
            break;
          }
          case "messages_removed": {
            const { chat_id, message_ids } = evt.payload;
            const known = chatDetails[chat_id];
            if (known) {
              chatDetails = {
                ...chatDetails,
                [chat_id]: {
                  ...known,
                  messages: known.messages.filter((m) => !message_ids.includes(m.id)),
                },
              };
            }
            // An answer that starts over is measured anew
            if (message_ids.includes(liveTelemetry[chat_id]?.messageId ?? "")) {
              const { [chat_id]: _, ...others } = liveTelemetry;
              liveTelemetry = others;
            }
            break;
          }
          case "test_set_updated":
            testSetVersion += 1;
            break;
          case "files_dropped":
            composerFiles = [...composerFiles, ...evt.payload.files];
            if (evt.payload.files.length) filesArrived = true;
            if (evt.payload.problems.length) toastToShow = evt.payload.problems.join(" ");
            break;
          case "resync_required": {
            // Force-replace visible panes and evict stale non-visible cached details so no middle chunk gaps remain
            const keepOnly: Record<string, ChatDetail> = {};
            if (primaryChatId) {
              if (chatDetails[primaryChatId]) keepOnly[primaryChatId] = chatDetails[primaryChatId];
              toFetch.add(primaryChatId);
              forceReplaceIds.add(primaryChatId);
            }
            if (secondaryChatId) {
              if (chatDetails[secondaryChatId])
                keepOnly[secondaryChatId] = chatDetails[secondaryChatId];
              toFetch.add(secondaryChatId);
              forceReplaceIds.add(secondaryChatId);
            }
            chatDetails = keepOnly;
            resyncList = true;
            break;
          }
          case "stream_block_received": {
            const { chat_id, message_id, block } = evt.payload;
            const existing = chatDetails[chat_id];
            if (!existing) {
              toFetch.add(chat_id);
              // This is only said once, and the user may open the chat while the model still reads
              if (block.kind === "prompt_eval") {
                liveTelemetry = {
                  ...liveTelemetry,
                  [chat_id]: {
                    messageId: message_id,
                    startedAt: Date.now(),
                    expectedMs: block.data.expected_ms,
                    phase: "prefill",
                  },
                };
              }
              break;
            }
            const known = liveTelemetry[chat_id];
            const current = known?.messageId === message_id ? known : undefined;
            const applied = applyStreamBlock(existing, message_id, block, current);
            chatDetails = { ...chatDetails, [chat_id]: applied.detail };
            if (applied.telemetryPatch) {
              liveTelemetry = {
                ...liveTelemetry,
                [chat_id]: {
                  ...current,
                  ...applied.telemetryPatch,
                  messageId: message_id,
                },
              };
            }
            break;
          }
        }
      }

      return {
        models,
        modelsPending,
        notices,
        memory,
        activity24h,
        config,
        engineHealth,
        engineDetail,
        chats,
        chatDetails,
        liveTelemetry,
        primaryChatId,
        secondaryChatId,
        activeTab,
        voice,
        selectedModelId,
        testSetVersion,
        downloads,
        mcpEndpoint,
        mcpError,
        agentCalls,
        searchResults,
        pinnedChatIds,
        unseenFailures,
        unseenAnswers,
        composerFiles,
        parkedBoxes,
        waitingMessages,
      };
    });
    settleWaiting();
    if (filesArrived) get().focusComposer();
    if (resyncList) {
      // Status changes may have been missed too
      api
        .listChats()
        .then((page) => {
          set((s) => {
            const fresh = new Map(page.map((c) => [c.id, c]));
            const kept = s.chats.map((c) => fresh.get(c.id) ?? c);
            return { chats: mergeChats(kept, page).slice().sort(byNewest) };
          });
          settleWaiting();
        })
        .catch(() => {});
    }

    if (toastToShow) {
      get().showToast(toastToShow);
    }
    toFetch.forEach((cid) => {
      const chat = get().chats.find((c) => c.id === cid);
      const isDone =
        chat?.status === "completed" ||
        chat?.status === "failed" ||
        chat?.status === "cancelled";
      get()
        .ensureChatLoaded(cid, { forceReplace: isDone || forceReplaceIds.has(cid) })
        // A short job can be over before its text got here
        .then(() => set((s) => withoutUnseen(s, cid)))
        .catch(() => {});
    });
  },
}));

async function loadModelList() {
  try {
    const [models, memory] = await Promise.all([api.listModels(), api.getMemorySnapshot()]);
    useCockpitStore.setState((s) => ({
      models,
      memory,
      selectedModelId: pickModel({ models, config: s.config }, s.selectedModelId),
    }));
  } finally {
    useCockpitStore.setState({ modelsPending: false });
  }
}

/** From this many characters on it is a message and not a slip of the finger */
const WARM_FROM = 3;
/** Models the user switched off. Typing alone doesn't bring them back, only sending or the switch */
const turnedOff = new Set<string>();
/** The message box and model that loading ahead was last asked for */
let warmedFor: string | null = null;

/** Marks a model as explicitly unloaded (e.g. from the macOS menu bar) so typing never
 *  auto-reloads it, and switches `selectedModelId` to any remaining loaded model. */
export function markModelTurnedOff(modelId: string) {
  turnedOff.add(modelId);
  useCockpitStore.setState((s) => {
    const left = s.models.find((m) => m.state === "loaded" && m.id !== modelId);
    if (left && s.selectedModelId === modelId) {
      return { selectedModelId: left.id };
    }
    return {};
  });
}

/** Asks for the chosen model while the user still types, so the answer starts sooner. Once per
 *  message: whoever unloads the model while writing doesn't want it back before sending. */
function warmUp() {
  const s = useCockpitStore.getState();
  if (s.composerDraft.trim().length < WARM_FROM) {
    warmedFor = null;
    return;
  }
  const box = `${boxChat(s) ?? NEW_CHAT} ${s.selectedModelId}`;
  const model = s.models.find((m) => m.id === s.selectedModelId);
  if (box === warmedFor || !model || s.config?.provider_mode !== "live") return;
  warmedFor = box;
  // The engine decides whether there is room
  if (model.state === "unloaded" && !turnedOff.has(model.id)) void api.warmModel(model.id).catch(() => {});
}

/** Sends the messages whose chat has answered. After Stop or a failure they go back into the box:
 *  the next step was meant for an answer that never came. */
function settleWaiting() {
  const s = useCockpitStore.getState();
  for (const [chatId, message] of Object.entries(s.waitingMessages)) {
    const status = s.chats.find((c) => c.id === chatId)?.status;
    if (!status || isBusyStatus(status)) continue;
    if (status === "completed") {
      void s.sendWaiting(chatId);
      continue;
    }
    useCockpitStore.setState((now) => backInBox(now, chatId, message));
    s.showToast(
      `${status === "failed" ? "That answer failed" : "Stopped"}. Your next message is back in the message box.`
    );
  }
}

// The message box belongs to one open chat. Every way to change that chat ends up here, so none can
// leave another chat's text, model or half an edit behind.
useCockpitStore.subscribe((s, before) => {
  const box = boxChat(s);
  const from = boxChat(before);
  const change: Partial<CockpitState> = {
    ...(box !== from && moveBox(s, before, from, box)),
    ...seen(s),
  };
  if (s.composerChatId !== boxChat(s)) change.composerChatId = boxChat(s);
  const edit = change.composerEdit === undefined ? s.composerEdit : change.composerEdit;
  // The other pages have no message box; the edit waits
  const boxShown = s.activeTab === "stream";
  if (edit && boxShown && edit.chatId !== composerTarget(s)) {
    Object.assign(change, withoutEdit({ ...s, ...change }));
  } else if (edit && !s.sending && (box !== from || s.chatDetails !== before.chatDetails)) {
    const last = s.chatDetails[edit.chatId]?.messages.findLast((m) => m.role !== "assistant");
    if (last && last.id !== edit.messageId) {
      const typed = change.composerDraft ?? s.composerDraft;
      const changed = typed.trim() !== promptText(last).trim();
      change.composerEdit = null;
      change.composerDraft = [edit.draftBefore, changed ? typed : ""]
        .filter((text) => text.trim())
        .join("\n\n");
      if (changed) change.toastMessage = "The chat went on, so your text is a new message now.";
    }
  }
  // The record of an old chat is only there once it is loaded
  const known = s.chats.find((c) => c.id === box);
  const isNew = () => box !== from || !before.chats.some((c) => c.id === box);
  if (known && (box !== from || s.chats !== before.chats) && isNew()) {
    const chosen = box !== from && box ? s.parkedBoxes[box]?.model : undefined;
    const model = pickModel(s, ...(chosen ? [chosen] : []), known.model_id, s.selectedModelId);
    if (model !== s.selectedModelId) change.selectedModelId = model;
  } else if (!box && from && s.selectedModelId === before.selectedModelId) {
    // The model chosen for the text that waited for a new chat
    const chosen = s.parkedBoxes[NEW_CHAT]?.model;
    if (chosen) change.selectedModelId = pickModel(s, chosen, s.selectedModelId);
  }
  if (Object.keys(change).length) useCockpitStore.setState(change);
});

/** Unknown when this window joined after the model had started reading the prompt */
const ttftSince = (startedAt: number | undefined, now: number) =>
  startedAt === undefined ? undefined : now - startedAt;

function applyStreamBlock(
  detail: ChatDetail,
  messageId: string,
  block: StreamBlock,
  prevTelemetry?: LiveChatTelemetry
): {
  detail: ChatDetail;
  telemetryPatch?: Partial<LiveChatTelemetry>;
} {
  let telemetryPatch: Partial<LiveChatTelemetry> | undefined;
  const now = Date.now();
  // Shallow-copy ONLY the target message so React.memo skips all prior messages at 60–120 FPS
  const messages = [...detail.messages];
  let msgIdx = messages.findIndex((m) => m.id === messageId);
  let msg: MessageRecord;
  if (msgIdx === -1) {
    msg = {
      id: messageId,
      chat_id: detail.chat.id,
      role: "assistant",
      created_at: new Date().toISOString(),
      tok_per_sec: null,
      ttft_ms: null,
      prompt_tokens: null,
      output_tokens: null,
      model_id: detail.chat.model_id,
      outcome: null,
      mark: null,
      blocks: [],
    };
    messages.push(msg);
    msgIdx = messages.length - 1;
  } else {
    msg = { ...messages[msgIdx], blocks: [...messages[msgIdx].blocks] };
    messages[msgIdx] = msg;
  }

  const estimatePromptTokens = () => {
    if (prevTelemetry?.promptTokens) return prevTelemetry.promptTokens;
    const totalChars = detail.messages
      .filter((m) => m.id !== messageId)
      .reduce((acc, m) => acc + m.blocks.reduce((s, b) => s + b.content.length, 0), 0);
    return Math.max(64, Math.round(totalChars / 3.8));
  };

  const nextSeq = () =>
    msg!.blocks.length ? msg!.blocks[msg!.blocks.length - 1].seq_index + 1 : 0;

  switch (block.kind) {
    case "load_progress":
      telemetryPatch = {
        loadPct: block.data.pct,
        promptTokens: estimatePromptTokens(),
        phase: "loading",
      };
      break;
    case "prompt_eval":
      telemetryPatch = {
        evalPct: block.data.pct,
        expectedMs: block.data.expected_ms ?? prevTelemetry?.expectedMs,
        startedAt: prevTelemetry?.startedAt ?? now,
        promptTokens: estimatePromptTokens(),
        phase: "prefill",
      };
      break;
    case "thought_delta": {
      const last = msg.blocks[msg.blocks.length - 1];
      if (last && last.block_type === "thought") {
        msg.blocks[msg.blocks.length - 1] = {
          ...last,
          content: last.content + block.data,
        };
      } else {
        const blk: MessageBlockRecord = {
          id: `live_thought_${msg.id}_${msg.blocks.length}`,
          message_id: msg.id,
          seq_index: nextSeq(),
          block_type: "thought",
          content: block.data,
          metadata_json: JSON.stringify({ started_at: now }),
        };
        msg.blocks.push(blk);
      }
      const startedAt = prevTelemetry?.startedAt ?? now;
      const firstTokenAt = prevTelemetry?.firstTokenAt ?? now;
      const deltaTok = Math.max(1, Math.round(block.data.length / 3.8));
      const outputTokens = (prevTelemetry?.outputTokens ?? 0) + deltaTok;
      const elapsedSec = Math.max(0.16, (now - firstTokenAt) / 1000);
      telemetryPatch = {
        startedAt,
        firstTokenAt,
        ttftMs: prevTelemetry?.ttftMs ?? ttftSince(prevTelemetry?.startedAt, now),
        promptTokens: estimatePromptTokens(),
        outputTokens,
        tokPerSec: +(outputTokens / elapsedSec).toFixed(1),
        phase: "thinking",
      };
      break;
    }
    case "reasoning_was_answer": {
      const last = msg.blocks[msg.blocks.length - 1];
      if (last?.block_type === "thought") {
        msg.blocks[msg.blocks.length - 1] = { ...last, block_type: "text", metadata_json: "{}" };
      }
      break;
    }
    case "tool_call_start": {
      msg.blocks.push({
        id: block.data.id,
        message_id: msg.id,
        seq_index: nextSeq(),
        block_type: "tool_call",
        content: block.data.args_json,
        metadata_json: JSON.stringify({ name: block.data.name, status: "running" }),
      });
      telemetryPatch = { phase: "tool" };
      break;
    }
    case "tool_call_result": {
      msg.blocks.push({
        id: `${block.data.id}_res`,
        message_id: msg.id,
        seq_index: nextSeq(),
        block_type: "tool_result",
        content: block.data.output,
        metadata_json: JSON.stringify({
          tool_call_id: block.data.id,
          duration_ms: block.data.duration_ms,
          exit_code: block.data.exit_code,
        }),
      });
      break;
    }
    case "text_delta": {
      const last = msg.blocks[msg.blocks.length - 1];
      if (last && last.block_type === "text") {
        msg.blocks[msg.blocks.length - 1] = {
          ...last,
          content: last.content + block.data,
        };
      } else {
        msg.blocks.push({
          id: `live_text_${msg.id}_${msg.blocks.length}`,
          message_id: msg.id,
          seq_index: nextSeq(),
          block_type: "text",
          content: block.data,
          metadata_json: "{}",
        });
      }
      const startedAt = prevTelemetry?.startedAt ?? now;
      const firstTokenAt = prevTelemetry?.firstTokenAt ?? now;
      const deltaTok = Math.max(1, Math.round(block.data.length / 3.8));
      const outputTokens = (prevTelemetry?.outputTokens ?? 0) + deltaTok;
      const elapsedSec = Math.max(0.16, (now - firstTokenAt) / 1000);
      telemetryPatch = {
        startedAt,
        firstTokenAt,
        ttftMs: prevTelemetry?.ttftMs ?? ttftSince(prevTelemetry?.startedAt, now),
        promptTokens: estimatePromptTokens(),
        outputTokens,
        tokPerSec: +(outputTokens / elapsedSec).toFixed(1),
        phase: "streaming",
      };
      break;
    }
    case "file_diff": {
      msg.blocks.push({
        id: `live_diff_${msg.id}_${msg.blocks.length}`,
        message_id: msg.id,
        seq_index: nextSeq(),
        block_type: "tool_result",
        content: JSON.stringify(block.data),
        metadata_json: JSON.stringify({
          is_file_diff: true,
          files_changed: block.data.files_changed,
          total_additions: block.data.total_additions,
          total_deletions: block.data.total_deletions,
        }),
      });
      break;
    }
    case "run_stats": {
      msg.tok_per_sec = block.data.tok_per_sec;
      msg.ttft_ms = block.data.ttft_ms;
      msg.prompt_tokens = block.data.prompt_tokens;
      msg.output_tokens = block.data.output_tokens;
      const last = msg.blocks[msg.blocks.length - 1];
      if (block.data.truncated && last) {
        msg.blocks[msg.blocks.length - 1] = {
          ...last,
          metadata_json: JSON.stringify({ ...JSON.parse(last.metadata_json), truncated: true }),
        };
      }
      telemetryPatch = {
        tokPerSec: block.data.tok_per_sec,
        ttftMs: block.data.ttft_ms,
        promptTokens: block.data.prompt_tokens,
        outputTokens: block.data.output_tokens,
        phase: "completed",
      };
      break;
    }
    case "error": {
      msg.blocks.push({
        id: `live_err_${msg.id}_${msg.blocks.length}`,
        message_id: msg.id,
        seq_index: nextSeq(),
        block_type: "text",
        content: `\n**Error:** ${block.data}`,
        metadata_json: JSON.stringify({ error: true }),
      });
      break;
    }
  }

  return {
    detail: { ...detail, messages },
    telemetryPatch,
  };
}

/** What the database has of the texts below, so that nothing is saved twice */
let savedUnsent = "{}";
let savingUnsent: number | null = null;

// Text that wasn't sent outlives the app, saved shortly after the last key
useCockpitStore.subscribe((s, before) => {
  if (
    !s.initialized ||
    (s.composerDraft === before.composerDraft &&
      s.composerEdit === before.composerEdit &&
      s.parkedBoxes === before.parkedBoxes &&
      s.waitingMessages === before.waitingMessages)
  ) {
    return;
  }
  saveUnsentIn(500);
});

function saveUnsentIn(ms: number) {
  if (savingUnsent !== null) window.clearTimeout(savingUnsent);
  savingUnsent = window.setTimeout(() => {
    savingUnsent = null;
    const unsent = unsentText(useCockpitStore.getState());
    const before = savedUnsent;
    const now = JSON.stringify(unsent);
    if (now === before) return;
    savedUnsent = now;
    api.setUiState("unsent", unsent).catch(() => {
      if (savedUnsent === now) savedUnsent = before;
      if (savingUnsent === null) saveUnsentIn(5000);
    });
  }, ms);
}
