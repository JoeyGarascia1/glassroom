import React from "react";
import { clock } from "../../lib/time";
import { useCockpitStore } from "../../store/useCockpitStore";
import { CopyButton } from "../CopyButton";
import { NumberField } from "./fields";

const TOOLS = [
  "list_local_models",
  "delegate_local_task",
  "start_local_job",
  "get_local_job_status",
  "cancel_local_job",
  "unload_local_model",
  "get_active_runs",
];

/** For the client's own instructions: agents rarely delegate unless told when it pays off */
const AGENT_RULE =
  "To summarise or explain long files you haven't read (from about 30 KB), to check them against a list, or to sort many entries by meaning, give the file paths to the glassroom tools instead of reading them: what you read yourself is read again at every later step. If grep or a script can answer, use that first, also for logs, and pass on only what is left. Put all questions about the same files into one task. Ask for the lines it relies on, each starting with `>`. Check a fact yourself before you build on it. Make code changes yourself. Don't delegate text you have already read.";

const CLAUDE_CODE_ALLOW = JSON.stringify(
  { permissions: { allow: ["mcp__glassroom__*"] } },
  null,
  2
);

export const McpView: React.FC = () => {
  const config = useCockpitStore((s) => s.config);
  const mcpEndpoint = useCockpitStore((s) => s.mcpEndpoint);
  const mcpError = useCockpitStore((s) => s.mcpError);
  const updateConfig = useCockpitStore((s) => s.updateConfig);
  const setActiveTab = useCockpitStore((s) => s.setActiveTab);
  const sharesFiles = useCockpitStore((s) => (s.config?.agent_folders.length ?? 0) > 0);
  const connector = useCockpitStore((s) => s.lmsEnv?.connector_path);
  const { last_call: call, last_refusal: refusal } = useCockpitStore((s) => s.agentCalls);

  const port = config?.mcp_port ?? 8420;
  const endpoint = mcpEndpoint ?? `http://127.0.0.1:${port}/mcp`;
  const json = (value: unknown) => JSON.stringify(value, null, 2);
  const clients = [
    {
      name: "Claude Code",
      note: "Run once in a terminal, then start a new session. If a session shows it as failed, open GLASSROOM and reconnect with /mcp.",
      text: `claude mcp add --transport http --scope user glassroom ${endpoint}`,
    },
    {
      name: "Codex",
      note: "Run once in a terminal.",
      text: `codex mcp add glassroom --url ${endpoint}`,
    },
    {
      name: "Cursor",
      note: "Add to ~/.cursor/mcp.json.",
      text: json({ mcpServers: { glassroom: { url: endpoint } } }),
    },
    {
      name: "Claude Desktop",
      note: "For its normal chat. In Claude, open Settings > Developer > Edit Config, add this to claude_desktop_config.json and restart Claude. It works whichever app you open first. Unless you connected a folder in Claude, the chat can't look for files, so give it full paths.",
      text: json({
        mcpServers: {
          glassroom: {
            command: connector ?? "/Applications/GLASSROOM.app/Contents/MacOS/glassroom",
            args: ["--mcp-stdio"],
          },
        },
      }),
    },
    {
      name: "Antigravity (Neon)",
      note: "Add to ~/.gemini/config/mcp_config.json.",
      text: json({ mcpServers: { glassroom: { serverUrl: endpoint } } }),
    },
  ];

  return (
    <div className="stage-content scroll-hidden">
      <div className="cockpit-hero" style={{ marginTop: 18 }}>
        <div>
          <h1 className="hero-title" style={{ fontSize: 24 }}>
            Connect an Agent
          </h1>
          <p className="hero-subtitle">
            Lets a frontier chat run tasks on your local models. Open GLASSROOM before the other
            app, since most only look for it when they start. Tasks appear live in your
            chat list, labelled with the name each app gives itself. Connected apps can see and
            stop each other&apos;s tasks, but not your own chats.
          </p>
        </div>

        <div className="stage-glass-card">
          <div className="stage-card-top">
            <div className="mcp-status-line">
              <span className={`health-dot ${mcpEndpoint ? "healthy" : "offline"}`} />
              <span>{mcpEndpoint ? "Running" : (mcpError ?? "Not running")}</span>
            </div>
            <CopyButton text={endpoint} label="Copy endpoint" />
          </div>
          <code className="mcp-endpoint">{endpoint}</code>
          <span className="setting-hint">
            {call
              ? `Last call: ${call.who}, ${clock(call.at)}.`
              : "No agent has called since GLASSROOM was opened."}
          </span>
          {refusal && (
            <span className="setting-hint agent-refusal">
              Last refused: {refusal.who}, {clock(refusal.at)}. {refusal.why}{" "}
              {refusal.folder && (
                <button type="button" className="kbd-chip" onClick={() => setActiveTab("settings")}>
                  Shared folders
                </button>
              )}
            </span>
          )}
          <NumberField
            label="Port"
            hint="After changing it, update the address in every connected client. Claude Desktop finds it by itself."
            value={port}
            min={1024}
            max={65535}
            onCommit={(mcp_port) => updateConfig({ mcp_port })}
          />
          {!mcpEndpoint && (
            <div className="setting-actions">
              <button
                type="button"
                className="kbd-chip"
                onClick={() => void updateConfig({ mcp_port: port })}
              >
                Try again
              </button>
            </div>
          )}
        </div>

        <div className="stage-cards-grid">
          {clients.map((c) => (
            <div key={c.name} className="stage-glass-card">
              <div className="stage-card-top">
                <span className="stage-card-title">{c.name}</span>
                <CopyButton text={c.text} />
              </div>
              <div className="stage-card-desc">{c.note}</div>
              <pre className="tool-pre">{c.text}</pre>
            </div>
          ))}
          <div className="stage-glass-card">
            <div className="stage-card-top">
              <span className="stage-card-title">When to Use It</span>
              <CopyButton text={AGENT_RULE} />
            </div>
            <div className="stage-card-desc">
              Agents delegate more reliably with a standing rule. Paste this into
              ~/.claude/CLAUDE.md for Claude Code, Settings &gt; Your Claude &gt; Instructions for
              Claude for its desktop chat, ~/.codex/AGENTS.md for Codex, User Rules in Cursor, or
              ~/.gemini/GEMINI.md for Antigravity.
            </div>
            <pre className="tool-pre">{AGENT_RULE}</pre>
            {!sharesFiles && (
              <div className="setting-actions">
                <button type="button" className="kbd-chip" onClick={() => setActiveTab("settings")}>
                  Share a folder first
                </button>
              </div>
            )}
          </div>
          <div className="stage-glass-card">
            <div className="stage-card-top">
              <span className="stage-card-title">Fewer Prompts in Claude Code</span>
              <CopyButton text={CLAUDE_CODE_ALLOW} />
            </div>
            <div className="stage-card-desc">
              Optional. Merge this into ~/.claude/settings.json and Claude Code stops asking before
              each GLASSROOM call, including those that stop a task or unload a model.
            </div>
            <pre className="tool-pre">{CLAUDE_CODE_ALLOW}</pre>
          </div>
          <div className="stage-glass-card">
            <span className="stage-card-title">Tools</span>
            <div className="setting-actions">
              {TOOLS.map((t) => (
                <span key={t} className="kbd-chip">
                  {t}
                </span>
              ))}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
};
