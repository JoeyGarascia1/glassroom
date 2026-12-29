# Connect an agent

GLASSROOM runs an MCP server inside the app, so a frontier chat can run tasks on your local models. The default address is:

```text
http://127.0.0.1:8420/mcp
```

**Check your own address first.** Open **Connect an Agent** in the left rail. It shows the live address, any error, and ready-to-copy setup for each client. Configs saved before the default changed keep port `8000` until you edit the Port field there. After changing the port, update every connected client.

**Open GLASSROOM before the other app.** The bridge only answers while GLASSROOM is open, and some clients look for it only when they start. In Settings, set **When You Close the Window** to **Keep running** so closing the window doesn't stop it.

**Go to:** [Claude Code](#1-claude-code) · [Codex](#2-codex) · [Cursor](#3-cursor) · [Claude Desktop](#4-claude-desktop) · [Antigravity](#5-antigravity) · [Test it](#6-test-it) · [Tools](#tools) · [Share files](#share-files-with-agents) · [Troubleshooting](#troubleshooting)

### Who can connect

| Client | Connects |
| :--- | :--- |
| Claude Code in the terminal, Codex, Cursor, Antigravity | Directly |
| Claude desktop app, **Code** tab | Directly. It uses the same settings as Claude Code in the terminal |
| Claude desktop app, normal chat | Through GLASSROOM's own connector (section 4 below). Unless you connected a folder in Claude, it can't look for files, so give it full paths |
| claude.ai and chatgpt.com in a browser, phone apps | **No.** They call tools from the provider's servers, which can't reach your Mac |

**Never open a tunnel to reach the web chats.** The bridge has no password. It is safe because only programs on this Mac can reach it.

---

## Tools

| Tool | What it does |
| :--- | :--- |
| `list_local_models` | Installed models with real IDs, load state, size, context length, measured speed, and whether each fits in free memory now. Also returns which models you made `main` and `bulk`, the folders whose files agents may pass, `max_parallel` and `free_slots`. |
| `delegate_local_task` | Runs a task and waits for the answer, 45 seconds for most clients. If it isn't finished by then, it returns `status: "running"` with a `job_id`, and the task keeps going. Cancelling the call in the client stops the task. |
| `start_local_job` | Returns a `job_id` immediately, even if the model still has to load. |
| `get_local_job_status` | Status (`queued`, `running`, `completed`, `failed`, `cancelled`), elapsed time, how far the model has read (`reading_pct`) and, once finished, the output. Takes a `job_id`, or a `chat_id` for the latest task in that chat. `wait_seconds` waits for the result instead of polling, and `offset` reads the next part of a long output. Finished tasks stay readable after a restart, as long as their chat exists. If GLASSROOM could not save an answer, a `note` says so: that reply is then the only copy. |
| `cancel_local_job` | Stops a delegated job that is waiting, loading or running. It can't stop your own chats. |
| `unload_local_model` | Frees a loaded model's memory. Refuses while the model is in use. |
| `get_active_runs` | What is running or waiting now, `queued_count`, `max_parallel` and `free_slots`. Your own chats are counted, but their titles aren't shown. `finished` lists the last five finished jobs of agents, so a new session can read a result again. |

### Waiting

- **Why 45 seconds:** many MCP clients give up on a tool call after about 60 seconds, then retry and create duplicate jobs. The time LM Studio needs to start counts too. Claude Code can wait up to 30 minutes, because GLASSROOM sends it a sign of life every 20 seconds. Clients that support MCP tasks get a task and follow it themselves.
- **Extra jobs wait in line.** Agents can use all but one of the parallel runs, so one stays free for your own chats. Other jobs start by themselves when a run ends.
- **Your own answer goes first.** While a model writes an answer for you, new jobs for that model wait, because reading a long file would slow your answer to a crawl. Jobs for other models start meanwhile, and one that is already running goes on. The `note` says so.
- **Some models take one job at a time.** With two at once, LM Studio would fill the memory. `list_local_models` marks them with `one_job_at_a_time`.
- **Some models can't be told how much to think.** LM Studio doesn't offer the setting for every model that has one. `list_local_models` says so in `reasoning_note`, and a job that asked for a level gets a note.
- **Jobs also wait while your Mac is short of memory.** Then agents' jobs run one at a time, or not at all when it is almost out. The job's `note` says so. Your own chats start as always.
- **After a crash of LM Studio's engine** an agent's job runs once more by itself. The `note` says so.

### Models and thinking

- **`model` is optional.** Without it, GLASSROOM uses the **main model** from Models > Installed, or whatever is loaded. With `bulk` it uses the **fast model** set there, for simple work on a lot of material. When you replace a model there, no agent has to learn a new name. An unknown ID returns an error that lists the real IDs.
- **`reasoning`** sets how much a thinking model thinks first: `off`, `low`, `medium` or `high`. A model that can't stop thinking, like Muse Glimmer, gets `low` for `off`. When neither the agent nor you chose a level, it gets `medium` as your main model. Jobs for the fast model then think a little too, or not at all if the model only knows on and off. A model without a `medium`, like Qwen4, uses `high`. A model that doesn't offer the choice works as usual. The `note` says so either way.
- **A model that is gone is named.** If a role or an old chat points to a model you deleted, the job runs on another one and its `note` says which and why.
- **Too long for the model's context:** a task may fill three quarters of it, so there is room for the answer. A longer one is refused before anything loads, with the size of each file, and with ready-made line ranges or groups of files that fit. In a long chat the oldest messages are left out: `history_trimmed` says how many, and the `note` names files that went with them.

### What comes back

- **Every job tool answers in the same shape:** first the facts as JSON (`job_id`, `chat_id`, `model`, `status`, `queue_position`, `elapsed_ms`, token counts, `error` and so on), then the output as plain text. Fields without a value are left out. Output over 30,000 characters comes in parts: pass `next_offset` as `offset` to read on.
- **`truncated: true` means the answer is cut off,** because the model's context was full.
- **`quotes` tells the agent which quoted lines are real.** GLASSROOM looks up each quoted line in the files of that chat: `in_file` lists those that are there word for word, with their line, `differs` those that were changed, next to what the file says, and `not_in_file` the rest. Dates, paths and numbers with a dash where the file has a slash are under `differs` too, quoted or not. If a file was sent more than once in a chat, only its newest text counts. That says nothing about whether the conclusion is right.
- **A misspelled parameter is an error** that names the right ones. Nothing runs, so no answer is about the wrong lines.
- **The same file again** in one chat costs little: if it hasn't changed, the model is only told that it has it.
- **`cancelled_by` and `user_followup`** tell the agent that you stopped its task, or what you wrote in its chat and the answer you got.
- **`simulated: true` means mock mode.** The output is invented, not a model's answer. Switch to live in Settings.

### Chats and labels

- **`chat_id` continues an earlier task** in the same chat.
- **`context` goes to the model before the task,** because models do better with the question last.
- **Labels come from the client.** Each task is labelled with the name the client sends when it connects, so a Codex or Cursor job is never recorded as yours.
- **Agents aren't isolated from each other.** Any connected client can read, continue or cancel another client's tasks, and nothing verifies the name a client gives itself. Your own chats are out of reach for all of them.

---

## Share files with agents

An agent saves tokens only if it doesn't have to read a file first. Share your project folders in **Settings > Files for Agents**. Agents can then pass paths, and GLASSROOM gives the files to the local model:

```json
{
  "task": "Which test failed, and why? Quote the lines you rely on.",
  "files": [{ "path": "/Users/you/project/build.log", "start_line": 1, "end_line": 2000 }]
}
```

- **Nothing is shared until you add it,** and agents can't change the list. Your home folder and `~/Library` can't be shared as a whole.
- **Never read:** links that lead outside a shared folder, and files named like keys or passwords (`.env`, `.pem`, `id_rsa`, `credentials.json` and similar). This goes by name only. **A password inside an ordinary file is read like any other text.**
- **The agent gets only the model's answer,** but that answer can quote the file.
- **You can see what was read:** the chat lists each file under the task, and a click shows its text.
- **Logs may be messy:** colour codes are taken out. A few bytes that aren't UTF-8 are replaced by �, and the `note` says so. A file with many of them has to be converted first.
- **Kinds:** text, PDF, Word (`.docx`, `.doc`, `.rtf`, `.odt`), Excel (`.xlsx`, `.xls`), e-mails (`.eml`) and notebooks (`.ipynb`). Line numbers then count the lines of the text that was read out of the file, not those `grep` finds in it. A part of a PDF or a sheet comes with its page, or with the sheet and its first row. A scan has no text and is refused; if only some pages have none, the `note` says so.
- **Limits:** 20 files per task, 1 MB of text each, and three quarters of the model's context in total.

## Tell agents when to use it

Agents delegate more reliably with a standing rule. The **Connect an Agent** page has this one with a Copy button. It changed on 2026-12-28: if you copied an earlier one, replace it.

```text
To summarise or explain long files you haven't read (from about 30 KB), to check them against a list, or to sort many entries by meaning, give the file paths to the glassroom tools instead of reading them: what you read yourself is read again at every later step. If grep or a script can answer, use that first, also for logs, and pass on only what is left. Put all questions about the same files into one task. Ask for the lines it relies on, each starting with `>`. Check a fact yourself before you build on it. Make code changes yourself. Don't delegate text you have already read.
```

| Client | Where it goes |
| :--- | :--- |
| Claude Code | `~/.claude/CLAUDE.md` |
| Claude desktop app, normal chat | In Claude: Settings > Your Claude > Instructions for Claude |
| Codex | `~/.codex/AGENTS.md` |
| Cursor | Settings > Rules > User Rules |
| Antigravity | `~/.gemini/GEMINI.md` |

GLASSROOM never edits these files itself.

---

## 1. Claude Code

```bash
claude mcp add --transport http --scope user glassroom http://127.0.0.1:8420/mcp
```

Check it with:

```bash
claude mcp list
```

Then start a new session. If a session shows GLASSROOM as failed because the app wasn't open yet, open it and reconnect with `/mcp`.

Optional: to stop Claude Code from asking before each GLASSROOM call, merge this into `~/.claude/settings.json`. It also covers the calls that stop a task or unload a model.

```json
{
  "permissions": {
    "allow": ["mcp__glassroom__*"]
  }
}
```

## 2. Codex

```bash
codex mcp add glassroom --url http://127.0.0.1:8420/mcp
```

Or add this to `~/.codex/config.toml`:

```toml
[mcp_servers.glassroom]
url = "http://127.0.0.1:8420/mcp"
```

## 3. Cursor

Add to `~/.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "glassroom": {
      "url": "http://127.0.0.1:8420/mcp"
    }
  }
}
```

## 4. Claude Desktop

The normal chat can only start a program, not open an address. GLASSROOM brings that program itself, so you need neither Node.js nor `mcp-remote`.

In Claude, open **Settings > Developer > Edit Config** (newer versions may keep it under **Settings > Desktop app**). That shows `~/Library/Application Support/Claude/claude_desktop_config.json`. Add this, then quit Claude completely and open it again:

```json
{
  "mcpServers": {
    "glassroom": {
      "command": "/Applications/GLASSROOM.app/Contents/MacOS/glassroom",
      "args": ["--mcp-stdio"]
    }
  }
}
```

The **Connect an Agent** page shows the path of your copy, in case GLASSROOM isn't in Applications yet. After installing it there, copy the text again.

- It doesn't matter which app you open first. While GLASSROOM is closed, the tools are listed and answer that it has to be opened.
- It follows a changed port by itself.
- If you used `mcp-remote` before, replace that entry.
- The **Code** tab reads this file too. If you also did section 1, `glassroom` is listed twice there. That does no harm.
- This chat doesn't pass on GLASSROOM's general instructions, so the tool descriptions say when to use it.

If the file already lists other servers, add only the `glassroom` entry inside the existing `mcpServers`.

## 5. Antigravity

Add to `~/.gemini/config/mcp_config.json`:

```json
{
  "mcpServers": {
    "glassroom": {
      "serverUrl": "http://127.0.0.1:8420/mcp"
    }
  }
}
```

---

## 6. Test it

This works in mock mode too, with no model loaded.

```bash
npx @modelcontextprotocol/inspector --transport http --server-url http://127.0.0.1:8420/mcp
```

## Troubleshooting

- **"Not sent: 3 chats are running":** that is your limit, so your own message wasn't sent. Wait for one to finish, or raise **Chats running at once** in Settings. Agents' jobs wait in line instead.
- **"Outside the folders shared with agents":** share the project folder in **Settings > Files for Agents**. The last folder an agent was refused stands there with a **Share** button.
- **Does it call at all?** **Connect an Agent** shows the last call and the last refusal since GLASSROOM was opened. If your agent isn't there although you asked it to use GLASSROOM, the connection is missing. If it is there but rarely, it's the standing rule.
- **"Not running" or a port error:** another program is using the port. Pick a different one on the Connect an Agent page, or press **Try again** after closing the other program.
- **A model won't load:** the memory guardrail refused it. Call `list_local_models` to see what fits, or free memory with `unload_local_model`.
- **403 from the server:** only requests addressed to this Mac (`127.0.0.1`, `localhost` or `[::1]`) are accepted. This stops websites from reaching the bridge.
