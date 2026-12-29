import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  boxChat,
  isBusyStatus,
  isLiveStatus,
  nextModel,
  promptText,
  statusLabel,
  useCockpitStore,
} from "../../store/useCockpitStore";
import type {
  MessageBlockRecord,
  MessageRecord,
  WorkspaceDiffSummary,
  WaitsFor,
} from "../../types";
import {
  IconChevronRight,
  IconClose,
  IconPencil,
  IconSplit,
  IconStop,
  IconSwap,
} from "../Icons";
import { api } from "../../api";
import { explainFailure } from "../../lib/failure";
import { modelName as nameOfModel } from "../../lib/names";
import { readingPlace, readingPlaces, scrollToPlace } from "../../lib/readingPlace";
import { Clock } from "../Clock";
import { CopyButton } from "../CopyButton";
import { RenameField } from "../RenameField";
import { formatSenderBadge } from "../Sidebar/Sidebar";
import { MarkdownBlock } from "./MarkdownBlock";
import { ErrorBoundary } from "../ErrorBoundary";

interface StreamPaneProps {
  chatId: string;
  isSplit: boolean;
  paneRole?: "left" | "right";
}

function parseMeta(raw: string): Record<string, unknown> {
  try {
    return JSON.parse(raw) as Record<string, unknown>;
  } catch {
    return {};
  }
}

function parseDiffBlock(block: MessageBlockRecord): WorkspaceDiffSummary | null {
  const meta = parseMeta(block.metadata_json);
  if (!meta.is_file_diff) return null;
  try {
    return JSON.parse(block.content) as WorkspaceDiffSummary;
  } catch {
    return null;
  }
}

const FileDiffSummaryCard: React.FC<{ diff: WorkspaceDiffSummary }> = React.memo(({ diff }) => {
  const openDiffReview = useCockpitStore((s) => s.openDiffReview);

  return (
    <button
      type="button"
      className="inline-diff-card tactile-press"
      onClick={() => openDiffReview(diff)}
    >
      <div className="inline-diff-left">
        <span className="inline-diff-count">
          {diff.files_changed} {diff.files_changed === 1 ? "file" : "files"} changed
        </span>
        <span className="diff-stat-add">+{diff.total_additions}</span>
        <span className="diff-stat-del">-{diff.total_deletions}</span>
        <span className="inline-diff-repo">{diff.repo_name}</span>
      </div>
      <span className="inline-diff-cta">Review diff →</span>
    </button>
  );
});

const LIVE_THOUGHT_CHARS = 4000;

const ThoughtCard: React.FC<{
  block: MessageBlockRecord;
  isStreaming: boolean;
  hasFinalTextAfter: boolean;
  /** The model put its whole answer into its reasoning */
  isAnswer: boolean;
}> = React.memo(({ block, isStreaming, hasFinalTextAfter, isAnswer }) => {
  const [userExpanded, setUserExpanded] = useState<boolean | null>(null);
  const showThinking = useCockpitStore((s) => s.showThinking);
  const setShowThinking = useCockpitStore((s) => s.setShowThinking);
  const meta = parseMeta(block.metadata_json);
  const durationMs = typeof meta.duration_ms === "number" ? meta.duration_ms : null;
  const startedAt = typeof meta.started_at === "number" ? meta.started_at : null;
  const isLive = isStreaming && !hasFinalTextAfter;
  // One line while it runs, unless the user wants to read along
  const isOpen = isLive ? showThinking : (userExpanded ?? isAnswer);
  // Long reasoning is laid out anew with every word, so only its end is shown while it runs
  const text =
    isLive && block.content.length > LIVE_THOUGHT_CHARS
      ? `[…]${block.content.slice(-LIVE_THOUGHT_CHARS)}`
      : block.content;

  return (
    <div className={`thought-inline ${isLive ? "live" : ""}`}>
      <button
        type="button"
        className="thought-inline-trigger"
        aria-expanded={isOpen}
        onClick={() => (isLive ? setShowThinking : setUserExpanded)(!isOpen)}
      >
        <span className="thought-dot" />
        <span className="thought-label">
          {isLive ? (
            <>
              Thinking
              {startedAt && <Clock since={startedAt} />}
            </>
          ) : durationMs
            ? `Thought for ${(durationMs / 1000).toFixed(1)}s`
            : "Thought"}
        </span>
        <IconChevronRight
          size={12}
          className={`inline-disclosure-chevron ${isOpen ? "open" : ""}`}
        />
      </button>
      {isOpen && <div className="thought-body">{text}</div>}
    </div>
  );
});

const ToolExecutionCard: React.FC<{
  callBlock: MessageBlockRecord;
  resultBlock?: MessageBlockRecord;
}> = React.memo(({ callBlock, resultBlock }) => {
  const [expanded, setExpanded] = useState(false);
  const callMeta = parseMeta(callBlock.metadata_json);
  const resMeta = resultBlock ? parseMeta(resultBlock.metadata_json) : null;
  const toolName = typeof callMeta.name === "string" ? callMeta.name : "local_tool";
  const exitCode = typeof resMeta?.exit_code === "number" ? resMeta.exit_code : null;
  const durationMs = typeof resMeta?.duration_ms === "number" ? resMeta.duration_ms : null;
  const isError = exitCode !== null && exitCode !== 0;

  return (
    <div className={`tool-inline ${isError ? "error" : ""}`}>
      <button
        type="button"
        className="tool-inline-trigger"
        aria-expanded={expanded}
        onClick={() => setExpanded((v) => !v)}
      >
        <span className={`tool-spinner ${resultBlock ? "done" : "running"}`} />
        <span className="tool-name">{toolName}</span>
        <span className="tool-args-preview">{callBlock.content}</span>
        <span className="tool-meta-inline">
          {durationMs !== null && <span className="tool-duration">{durationMs}ms</span>}
          {exitCode === null ? (
            <span className="tool-status running">running</span>
          ) : (
            <span className={`tool-status ${isError ? "fail" : "ok"}`}>
              {isError ? `exit ${exitCode}` : "ok"}
            </span>
          )}
        </span>
        <IconChevronRight
          size={12}
          className={`inline-disclosure-chevron ${expanded ? "open" : ""}`}
        />
      </button>
      {expanded && (
        <div className="tool-body">
          <div className="tool-section-label">Called with</div>
          <pre className="tool-pre">{callBlock.content}</pre>
          {resultBlock && (
            <>
              <div className="tool-section-label">Came back</div>
              <pre className="tool-pre">{resultBlock.content}</pre>
            </>
          )}
        </div>
      )}
    </div>
  );
});

/** How the backend joins a delegated task and its context into one message */
const CONTEXT_MARK = "\n\n---\nContext:\n";
const LONG_PROMPT_CHARS = 1200;

const PromptText: React.FC<{ text: string; contextAt?: number }> = React.memo(({ text, contextAt }) => {
  const [showContext, setShowContext] = useState(false);
  const [showAll, setShowAll] = useState(false);
  const at =
    typeof contextAt === "number" && contextAt >= 0 && contextAt <= text.length
      ? contextAt
      : text.indexOf(CONTEXT_MARK);
  const prompt = at >= 0 ? text.slice(0, at) : text;
  const context =
    at >= 0
      ? text.slice(at).startsWith(CONTEXT_MARK)
        ? text.slice(at + CONTEXT_MARK.length)
        : text.slice(at).replace(/^\s*---\s*Context:\s*/i, "")
      : "";
  const isLong = prompt.length > LONG_PROMPT_CHARS || prompt.split("\n").length > 16;

  return (
    <>
      <div className={`prompt-text ${isLong && !showAll ? "clamped" : ""}`}>{prompt}</div>
      {isLong && (
        <button type="button" className="prompt-more-btn" onClick={() => setShowAll(!showAll)}>
          {showAll ? "Show less" : "Show all"}
        </button>
      )}
      {context && (
        <div className="prompt-context">
          <button
            type="button"
            className="thought-inline-trigger"
            aria-expanded={showContext}
            onClick={() => setShowContext(!showContext)}
          >
            <span className="thought-label">
              Context · {context.split("\n").length.toLocaleString()} lines
            </span>
            <IconChevronRight
              size={12}
              className={`inline-disclosure-chevron ${showContext ? "open" : ""}`}
            />
          </button>
          {showContext && <div className="prompt-context-body">{context}</div>}
        </div>
      )}
    </>
  );
});

/** Shown of a file; the model got all of it */
const FILE_PREVIEW_CHARS = 20_000;

/** A file the agent passed by path */
const AttachedFile: React.FC<{ block: MessageBlockRecord }> = React.memo(({ block }) => {
  const [open, setOpen] = useState(false);
  const file = parseMeta(block.metadata_json).file as {
    path: string;
    lines: [number, number] | null;
    tokens: number;
  };
  const name = file.path.slice(file.path.lastIndexOf("/") + 1);
  return (
    <div className="prompt-context">
      <button
        type="button"
        className="thought-inline-trigger"
        aria-expanded={open}
        title={file.path}
        onClick={() => setOpen(!open)}
      >
        <span className="thought-label">
          {name}
          {file.lines && ` · lines ${file.lines[0]}-${file.lines[1]}`} · about{" "}
          {file.tokens.toLocaleString()} tokens
        </span>
        <IconChevronRight
          size={12}
          className={`inline-disclosure-chevron ${open ? "open" : ""}`}
        />
      </button>
      {open && (
        <div className="prompt-context-body">
          {block.content.slice(0, FILE_PREVIEW_CHARS)}
          {block.content.length > FILE_PREVIEW_CHARS && "\n[…]"}
        </div>
      )}
    </div>
  );
});

/** What a run without any output is doing, and for how long. LM Studio gives no usable load
 *  percentage, so the time is the only honest sign of progress. */
const WaitingLine: React.FC<{ label: string; since: number; expectedMs?: number }> = ({
  label,
  since,
  expectedMs,
}) => (
  <div className="thought-inline live">
    <div className="thought-inline-trigger">
      <span className="thought-dot" />
      <span className="thought-label">
        {label}
        <Clock since={since} expectedMs={expectedMs} />
      </span>
    </div>
  </div>
);

/** An answer that ended in an error: what happened, what helps, and the engine's own words */
const FailureNote: React.FC<{ content: string; canRetry: boolean }> = ({ content, canRetry }) => {
  const [open, setOpen] = useState(false);
  const { said, todo, details } = explainFailure(content);
  return (
    <div className="failure-note">
      <p>
        <strong>{said}</strong> {canRetry && todo}
      </p>
      <button
        type="button"
        className="thought-inline-trigger"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <span className="thought-label">Details</span>
        <IconChevronRight
          size={12}
          className={`inline-disclosure-chevron ${open ? "open" : ""}`}
        />
      </button>
      {open && <pre className="tool-pre">{details}</pre>}
    </div>
  );
};

/** The answer as written, without reasoning, tool output or error notices */
function answerText(msg: MessageRecord): string {
  return msg.blocks
    .filter((b) => b.block_type === "text" && !parseMeta(b.metadata_json).error)
    .map((b) => b.content)
    .join("\n")
    .trim();
}

const AssistantMessageView: React.FC<{
  msg: MessageRecord;
  isChatLive: boolean;
  waitingLabel: string;
  waitingSince: number;
  /** How long this usually takes, if that is known */
  waitingFor?: number;
  /** The user's message this one answers, if it can be asked again */
  question: MessageRecord | null;
  chatId: string;
  /** The chat's first answer, which depends on nothing before it */
  isFirst: boolean;
}> = React.memo(({
  msg,
  isChatLive,
  waitingLabel,
  waitingSince,
  waitingFor,
  question,
  chatId,
  isFirst,
}) => {
  const resultsByCallId = new Map<string, MessageBlockRecord>();
  for (const b of msg.blocks) {
    if (b.block_type === "tool_result") {
      const m = parseMeta(b.metadata_json);
      if (m.is_file_diff) continue;
      const cid = typeof m.tool_call_id === "string" ? m.tool_call_id : "";
      if (cid) resultsByCallId.set(cid, b);
    }
  }

  const answer = isChatLive ? "" : answerText(msg);
  const isMock = msg.blocks.some((b) => parseMeta(b.metadata_json).mock === true);
  const isCutOff = msg.blocks.some((b) => parseMeta(b.metadata_json).truncated === true);
  const explained = msg.blocks.some((b) => parseMeta(b.metadata_json).error === true);
  const hasText = msg.blocks.some(
    (b) => b.block_type === "text" && b.content.trim().length > 0
  );

  return (
    <div className="stream-msg assistant">
      {msg.blocks.length === 0 && isChatLive && (
        <WaitingLine label={waitingLabel} since={waitingSince} expectedMs={waitingFor} />
      )}

      {msg.blocks.map((blk) => {
        if (blk.block_type === "thought") {
          return (
            <ThoughtCard
              key={blk.id}
              block={blk}
              isStreaming={isChatLive}
              hasFinalTextAfter={hasText}
              isAnswer={!hasText && msg.outcome === "completed"}
            />
          );
        }
        if (blk.block_type === "tool_call") {
          return (
            <ToolExecutionCard
              key={blk.id}
              callBlock={blk}
              resultBlock={resultsByCallId.get(blk.id)}
            />
          );
        }
        if (blk.block_type === "tool_result") {
          const maybeDiff = parseDiffBlock(blk);
          if (maybeDiff) {
            return <FileDiffSummaryCard key={blk.id} diff={maybeDiff} />;
          }
          return null;
        }
        if (parseMeta(blk.metadata_json).error) {
          return <FailureNote key={blk.id} content={blk.content} canRetry={Boolean(question)} />;
        }
        return (
          <ErrorBoundary
            key={blk.id}
            of={blk.content}
            instead={() => <div className="plain-answer">{blk.content}</div>}
          >
            <MarkdownBlock content={blk.content} />
          </ErrorBoundary>
        );
      })}

      {!isChatLive && (answer || msg.tok_per_sec !== null || msg.model_id || question) && (
        <div className="turn-telemetry-footer">
          {isMock && (
            <span className="mock-chip" title="Invented by the mock engine, not a model's answer">
              Mock reply
            </span>
          )}
          {isCutOff && (
            <>
              <span className="mock-chip">Cut off</span>
              {/* "Go on" doesn't work: the question would no longer fit beside the answer */}
              <span className="cut-off-hint">
                The model ran out of room. Send less in a new chat, or load the model with a longer
                context: under Models, click it and move the slider.
              </span>
            </>
          )}
          {msg.outcome === "failed" && !explained && <span className="mock-chip failed">Failed</span>}
          {answer && (
            <CopyButton
              text={answer}
              label="Copy response"
              className="copy-response-btn"
              title="Copy the answer as Markdown, without the reasoning"
            />
          )}
          {question && <RetryButton chatId={chatId} question={question} answeredBy={msg.model_id} />}
          {answer && !isMock && !isCutOff && msg.outcome === "completed" && (
            <JudgeButtons msg={msg} first={isFirst} />
          )}
          {(msg.model_id || msg.outcome === "cancelled") && (
            <AnsweredBy
              modelId={msg.model_id}
              stopped={msg.outcome === "cancelled"}
              speed={
                msg.tok_per_sec === null
                  ? undefined
                  : `${msg.tok_per_sec.toFixed(1)} tokens a second, first word after ${((msg.ttft_ms ?? 0) / 1000).toFixed(1)} s, ${(msg.output_tokens ?? 0).toLocaleString()} tokens in all`
              }
            />
          )}
        </div>
      )}
    </div>
  );
});

/** Asks the user's last question again. Names the model if another one will answer. */
const RetryButton: React.FC<{
  chatId: string;
  question: MessageRecord;
  answeredBy: string | null;
}> = ({ chatId, question, answeredBy }) => {
  const retryAnswer = useCockpitStore((s) => s.retryAnswer);
  const sending = useCockpitStore((s) => s.sending);
  const other = useCockpitStore((s) => {
    const own = s.chats.find((c) => c.id === chatId)?.model_id ?? "";
    const next = nextModel(s, chatId, own);
    if (!next || next === answeredBy) return null;
    return nameOfModel(s.models, next);
  });
  return (
    <button
      type="button"
      className="copy-response-btn"
      disabled={sending}
      title="Asks again. This answer is replaced when the new one starts."
      onClick={() => void retryAnswer(chatId, question)}
    >
      {other ? `Retry with ${other}` : "Retry"}
    </button>
  );
};

/** Whether the answer was any good, and keeping its job to test other models with. */
const JudgeButtons: React.FC<{ msg: MessageRecord; first: boolean }> = ({ msg, first }) => {
  const markAnswer = useCockpitStore((s) => s.markAnswer);
  const saveTest = useCockpitStore((s) => s.saveTest);
  return (
    <>
      {(["right", "wrong"] as const).map((mark) => (
        <button
          key={mark}
          type="button"
          className={`copy-response-btn mark-btn ${mark}`}
          aria-pressed={msg.mark === mark}
          title={`Remember that this answer is ${mark}`}
          onClick={() => void markAnswer(msg, mark)}
        >
          {mark === "right" ? "Right" : "Wrong"}
        </button>
      ))}
      {first && (
        <button
          type="button"
          className="copy-response-btn"
          title="Keeps this question, its files and the answer on this Mac, to try other models on it"
          onClick={() => void saveTest(msg)}
        >
          Save as test
        </button>
      )}
    </>
  );
};

const AnsweredBy: React.FC<{ modelId: string | null; stopped: boolean; speed?: string }> = ({
  modelId,
  stopped,
  speed,
}) => {
  const name = useCockpitStore((s) => modelId && nameOfModel(s.models, modelId));
  return (
    <span className="answered-by" title={speed}>
      {[name, stopped && "Stopped"].filter(Boolean).join(" · ")}
    </span>
  );
};

export const StreamPane: React.FC<StreamPaneProps> = React.memo(({ chatId, isSplit, paneRole }) => {
  const detail = useCockpitStore((s) => s.chatDetails[chatId]);
  const chatSummary = useCockpitStore((s) => s.chats.find((c) => c.id === chatId));
  const modelId = chatSummary?.model_id ?? detail?.chat.model_id;
  // Narrow selector: never re-render active StreamPanes on unrelated background model_load_progress ticks
  const model = useCockpitStore((s) => (modelId ? s.models.find((m) => m.id === modelId) : undefined));
  const modelName = useCockpitStore((s) => (modelId ? nameOfModel(s.models, modelId) : ""));
  const telemetry = useCockpitStore((s) => s.liveTelemetry[chatId]);
  const ensureChatLoaded = useCockpitStore((s) => s.ensureChatLoaded);
  const pinToSplit = useCockpitStore((s) => s.pinToSplit);
  const otherRunning = useCockpitStore((s) => {
    const running = isSplit ? [] : s.chats.filter((c) => isLiveStatus(c.status));
    return running.length >= 2 ? running.find((c) => c.id !== chatId)?.id : undefined;
  });
  const closeSplit = useCockpitStore((s) => s.closeSplit);
  const swapSplitPanes = useCockpitStore((s) => s.swapSplitPanes);
  const cancelRun = useCockpitStore((s) => s.cancelRun);
  const openInspector = useCockpitStore((s) => s.openInspector);
  const startEdit = useCockpitStore((s) => s.startEdit);
  const waiting = useCockpitStore((s) => s.waitingMessages[chatId]);
  const takeBack = useCockpitStore((s) => s.takeBack);
  const writingHere = useCockpitStore((s) => boxChat(s) === chatId);
  const [renaming, setRenaming] = useState(false);
  const renamedByKey = useRef(false);
  const editedId = useCockpitStore((s) => s.composerEdit?.messageId);

  const feedRef = useRef<HTMLDivElement | null>(null);
  const pinnedToBottomRef = useRef(true);
  const [scrolledUp, setScrolledUp] = useState(false);
  const feedSizeRef = useRef("");

  useEffect(() => {
    if (!detail) {
      ensureChatLoaded(chatId).catch(() => {});
    }
  }, [chatId, detail, ensureChatLoaded]);

  useEffect(() => setRenaming(false), [chatId]);

  // A chat opens at its end, or where the user was reading before the view split or came back
  const loaded = Boolean(detail);
  useLayoutEffect(() => {
    const place = readingPlaces.get(chatId);
    pinnedToBottomRef.current = !place;
    setScrolledUp(Boolean(place));
    if (place && feedRef.current) scrollToPlace(feedRef.current, place);
  }, [chatId, loaded]);

  useEffect(
    () => () => {
      const { primaryChatId, secondaryChatId } = useCockpitStore.getState();
      if (chatId !== primaryChatId && chatId !== secondaryChatId) readingPlaces.delete(chatId);
    },
    [chatId]
  );

  const msgSig = detail
    ? detail.messages.map((m) => m.blocks.map((b) => b.content.length).join(",")).join("|")
    : "";

  useEffect(() => {
    const el = feedRef.current;
    if (!el || !pinnedToBottomRef.current) return;
    el.scrollTop = el.scrollHeight;
    // The message box covers more of the half it moves to, and a finished answer gets its buttons
  }, [msgSig, writingHere, chatSummary?.status, waiting]);

  // A smaller window or half would otherwise push the end of the answer behind the message box
  const shown = Boolean(chatSummary ?? detail);
  useEffect(() => {
    const el = feedRef.current;
    if (!el) return;
    const observer = new ResizeObserver(() => {
      feedSizeRef.current = `${el.clientWidth}x${el.clientHeight}`;
      const place = readingPlaces.get(chatId);
      if (pinnedToBottomRef.current) el.scrollTop = el.scrollHeight;
      else if (place) scrollToPlace(el, place);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [shown, chatId]);

  const handleFeedScroll = () => {
    const el = feedRef.current;
    // A new size also scrolls. That wasn't the user, and the observer above deals with it
    if (!el || !detail || feedSizeRef.current !== `${el.clientWidth}x${el.clientHeight}`) return;
    const distFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const pinned = distFromBottom < 48;
    pinnedToBottomRef.current = pinned;
    setScrolledUp((prev) => (prev === !pinned ? prev : !pinned));
    if (pinned) readingPlaces.delete(chatId);
    else readingPlaces.set(chatId, readingPlace(el));
  };

  const jumpToLatest = () => {
    const el = feedRef.current;
    if (!el) return;
    pinnedToBottomRef.current = true;
    setScrolledUp(false);
    readingPlaces.delete(chatId);
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  };

  // Only the engine knows why a run waits, and that can change while it does
  const inLine = (chatSummary ?? detail?.chat)?.status === "queued";
  const [waitsFor, setWaitsFor] = useState<WaitsFor | null>(null);
  useEffect(() => {
    if (!inLine) return;
    let over = false;
    const ask = () =>
      void api
        .waitsFor(chatId)
        .then((reason) => !over && setWaitsFor(reason))
        .catch(() => {});
    ask();
    const again = window.setInterval(ask, 2000);
    return () => {
      over = true;
      window.clearInterval(again);
      setWaitsFor(null);
    };
  }, [inLine, chatId]);
  // The list entry follows every status event; the copy inside `detail` can be older
  const chat = chatSummary ?? detail?.chat;
  if (!chat) {
    return (
      <div className="stream-pane-empty">
        <span>Loading thread...</span>
      </div>
    );
  }

  const sender = formatSenderBadge(chat.origin, chat.sender_label);
  const live = isLiveStatus(chat.status);
  const queued = chat.status === "queued";
  const busy = isBusyStatus(chat.status);
  const lastAssistant = detail?.messages
    .slice()
    .reverse()
    .find((m) => m.role === "assistant");
  // The status stays "loading" until the first token; the run's own phase says more
  const reading = telemetry?.phase === "prefill";
  const waitingLabel = reading
    ? `Reading${telemetry.evalPct ? ` (${Math.round(telemetry.evalPct)}%)` : ""}`
    : queued
      ? {
          person: `Waiting until your own answer from ${modelName} is done`,
          memory: "Waiting until more memory is free",
          model: `Waiting for the other chat with ${modelName}`,
          slot: "Waiting for a free slot",
        }[waitsFor ?? "slot"]
      : model?.state === "loading"
        ? `Loading ${modelName} into memory`
        : `Preparing ${modelName}`;
  const waitingSince =
    (reading && telemetry.startedAt) || Date.parse(chat.updated_at) || Date.now();
  // Only the user's own last message can be replaced, never an agent's
  const lastPrompt = detail?.messages.findLast((m) => m.role !== "assistant");
  const replaceable = !busy && lastPrompt?.role === "user" ? lastPrompt : null;
  const displayTps = telemetry?.tokPerSec ?? lastAssistant?.tok_per_sec ?? null;

  return (
    <section className={`stream-pane ${isSplit ? "split" : "single"}`}>
      <header className="pane-header">
        <div className="pane-header-left">
          <span className={`pane-sender caller-tag ${sender.cls}`} title={sender.label}>
            {sender.label}
          </span>
          <span className="pane-header-sep">/</span>
          {renaming ? (
            <RenameField
              chatId={chatId}
              title={chat.title}
              onDone={(byKey) => {
                renamedByKey.current = byKey;
                setRenaming(false);
              }}
            />
          ) : (
            <h2 className="pane-title">
              <button
                type="button"
                autoFocus={renamedByKey.current}
                title={`${chat.title}\nClick to rename`}
                onClick={() => setRenaming(true)}
              >
                <span>{chat.title}</span>
                <IconPencil size={11} />
              </button>
            </h2>
          )}
        </div>

        <div className="pane-header-right">
          <button
            type="button"
            className="pane-model-link"
            title="About this model"
            onClick={() => openInspector(chat.model_id)}
          >
            {modelName}
          </button>

          {busy && (
            <>
              <span className="pane-live-indicator">
                {live && <span className="phase-pulse" />}
                {statusLabel(chat.status)}
              </span>
              <button
                type="button"
                className="pane-stop-btn tactile-press"
                title={`${queued ? "Take this task out of the line" : "Stop generation"} (${isSplit ? "⌘. stops both halves" : "⌘."})`}
                onClick={() => void cancelRun(chat.id)}
              >
                <IconStop size={10} />
                <span>Stop</span>
              </button>
            </>
          )}

          {displayTps !== null && (
            <span className="pane-tps">{Math.round(displayTps)} tokens/s</span>
          )}

          {!isSplit ? (
            <button
              type="button"
              className="pane-action-btn ghost tactile-press"
              title="Show another chat beside this one"
              onClick={() => pinToSplit(chat.id)}
            >
              <IconSplit size={13} />
              <span>Split</span>
            </button>
          ) : (
            <>
              {paneRole === "left" && (
                <button
                  type="button"
                  className="pane-action-btn ghost tactile-press swap-panes-btn"
                  title="Swap panes"
                  aria-label="Swap panes"
                  onClick={swapSplitPanes}
                >
                  <IconSwap size={13} />
                </button>
              )}
              <button
                type="button"
                className="pane-action-btn ghost tactile-press"
                title="Close this half"
                aria-label="Close this half"
                onClick={() => {
                  const { primaryChatId, secondaryChatId } = useCockpitStore.getState();
                  const other = primaryChatId === chat.id ? secondaryChatId : primaryChatId;
                  closeSplit(other ?? undefined);
                }}
              >
                <IconClose size={13} />
              </button>
            </>
          )}
        </div>
      </header>

      {/* A line of its own: over the header it would cover Stop */}
      {otherRunning && (
        <button
          type="button"
          className="show-both-btn tactile-press"
          onClick={() => void pinToSplit(otherRunning)}
        >
          <span className="phase-pulse" />
          <span>Show both chats</span>
        </button>
      )}

      <div ref={feedRef} className="pane-feed scroll-hidden" onScroll={handleFeedScroll}>
        <div className="pane-feed-inner">
          {(detail?.messages ?? []).map((msg, idx, arr) => {
            if (msg.role === "user" || msg.role === "orchestrator") {
              const files = msg.blocks.filter((b) => parseMeta(b.metadata_json).file);
              const textBlock = msg.blocks.find((b) => !parseMeta(b.metadata_json).file);
              const contextAt = textBlock ? parseMeta(textBlock.metadata_json).context_at : undefined;
              const text = promptText(msg);
              const toneCls = msg.role === "orchestrator" ? sender.cls : "me";
              return (
                <div
                  key={msg.id}
                  className={`stream-msg prompt tone-${toneCls} ${msg.role === "orchestrator" ? "orchestrator" : "user"} ${editedId === msg.id ? "editing" : ""}`}
                >
                  <div className="prompt-origin-line">
                    <span className={`caller-tag ${toneCls}`}>
                      {msg.role === "orchestrator" ? sender.label : "You"}
                    </span>
                    {msg.role === "orchestrator" && (
                      <>
                        <span className="prompt-origin-sep">→</span>
                        <span>{modelName}</span>
                      </>
                    )}
                    <span className="prompt-actions">
                      <CopyButton text={text} className="text-btn" title="Copy this message" />
                      {msg === replaceable && (
                        <button
                          type="button"
                          className="text-btn"
                          title="Change this message and ask again"
                          onClick={() => startEdit(chatId, msg)}
                        >
                          Edit
                        </button>
                      )}
                    </span>
                  </div>
                  <PromptText text={text} contextAt={typeof contextAt === "number" ? contextAt : undefined} />
                  {files.map((b) => (
                    <AttachedFile key={b.id} block={b} />
                  ))}
                </div>
              );
            }
            const isLastMsg = idx === arr.length - 1;
            return (
              <AssistantMessageView
                key={msg.id}
                msg={msg}
                isChatLive={busy && isLastMsg}
                waitingLabel={busy && isLastMsg ? waitingLabel : ""}
                waitingSince={busy && isLastMsg ? waitingSince : 0}
                waitingFor={reading && busy && isLastMsg ? telemetry.expectedMs : undefined}
                question={isLastMsg ? replaceable : null}
                chatId={chatId}
                isFirst={idx === 1}
              />
            );
          })}
          {/* An agent's job that starts over has no answer to show this in */}
          {busy && detail && detail.messages.at(-1)?.role !== "assistant" && (
            <div className="stream-msg assistant">
              <WaitingLine
                label={waitingLabel}
                since={waitingSince}
                expectedMs={reading ? telemetry.expectedMs : undefined}
              />
            </div>
          )}
          {waiting && (
            <div className="stream-msg prompt tone-me user waiting">
              <div className="prompt-origin-line">
                <span>You · sent when this answer is done</span>
                <span className="prompt-actions">
                  <button
                    type="button"
                    className="text-btn"
                    title="Back into the message box (↑ in an empty box)"
                    onClick={() => takeBack(chatId)}
                  >
                    Take back
                  </button>
                </span>
              </div>
              <PromptText text={waiting.text} />
              {waiting.files.length > 0 && (
                <div className="prompt-context thought-label">
                  With {waiting.files.map((f) => f.path.slice(f.path.lastIndexOf("/") + 1)).join(", ")}
                </div>
              )}
            </div>
          )}
        </div>
      </div>

      {scrolledUp && (
        <button
          type="button"
          className="jump-latest-pill tactile-press"
          onClick={jumpToLatest}
          title="Jump to latest message"
        >
          {busy && <span className="phase-pulse" />}
          <span>↓ Latest</span>
        </button>
      )}
    </section>
  );
});
