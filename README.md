<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="104" alt="">

# GLASSROOM

**Your own AI models, beside the big ones.**

A native macOS app for running local models next to a frontier chat.<br>
Claude Code, Codex and others hand them work over MCP, and you see everything that runs.

![macOS 14 or later](https://img.shields.io/badge/macOS-14%2B-555?logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-engine-555?logo=rust&logoColor=white)
![Tauri 2](https://img.shields.io/badge/Tauri-2-555?logo=tauri&logoColor=white)
![React 19](https://img.shields.io/badge/React-19-555?logo=react&logoColor=white)

[Install](#install) · [Connect an agent](docs/mcp-setup.md) · [Shortcuts](#keyboard-shortcuts) · [Decisions](docs/decisions.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/window-dark.webp">
  <img src="docs/images/window-light.webp" alt="GLASSROOM with two chats side by side: a question of your own at the left, a job from Claude Code at the right">
</picture>

<sub>With sample data. Left: a chat of your own. Right: Claude Code asked a local model about a long build log.</sub>

</div>

## Why

A frontier model reads a 40,000-token log at every step that follows. A local model can read it once, on your own Mac, and send back five lines. GLASSROOM is the place where that happens: it queues the jobs, checks that the models fit into memory, and shows you each question and answer.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/how-it-works-dark.svg">
  <img src="docs/images/how-it-works-light.svg" alt="Agents send a task and file paths to GLASSROOM and get only the answer back. You chat with it directly. GLASSROOM reads files from the folders you share and passes the work to LM Studio, which runs your local models.">
</picture>

## What it does

**For your agents**
- **Files by path.** The agent names a file in a folder you share. The local model reads it, and only its answer goes back. Text, PDF, Word and Excel files, e-mails and notebooks work.
- **Checked quotes.** Quoted lines are looked up in the file, so the agent knows which ones are real.
- **A queue.** Agents get every slot but one, so your own chat always starts, and a model that is answering you takes no new jobs until it is done. When macOS runs short of memory, their jobs wait.

**For your models**
- **Checked before loading.** What a model needs is worked out from its own `config.json`, for the context and the number of chats at once. What doesn't fit isn't loaded.
- **Two roles, main and fast.** When you replace a model, no agent has to learn a new name.
- **A test set from your own jobs.** Mark answers right or wrong, save a job as a test, and run it on a new model. Once there are enough, GLASSROOM says which model is better.

**For you**
- **Two chats side by side,** and you can write the next message while an answer runs.
- **One shortcut** brings the window up from any app. It shrinks to 480×420, so it fits beside your work.
- **Also in it:** Git changes of your VS Code projects, a model shop for LM Studio, MLX and Hugging Face, and an optional voice panel.

Chats, settings and tests stay on your Mac. Only programs on the same Mac can reach the bridge for agents.

> [!NOTE]
> This is a personal project, version 0.1. It is developed on an 8 GB M1 and prepared for a Mac with 128 GB. The tests use a stand-in for LM Studio, and only a very small real model has been tried so far. The memory figures for large models are calculated, not measured.

## Install

You need an Apple Silicon Mac with macOS 14 or later, Xcode's command line tools, [Rust](https://rustup.rs), [Node.js](https://nodejs.org), [CMake](https://cmake.org/download) and [LM Studio](https://lmstudio.ai/download) 0.4.32 or newer. Without LM Studio the app starts in mock mode, with invented models and answers, and switches to your own models once LM Studio is there.

```bash
git clone https://github.com/JoeyGarascia1/glassroom.git
cd glassroom
npm ci && git config core.hooksPath .githooks
```

macOS asks for the microphone again after every build, unless the app is signed with the same certificate each time. If you want that, make one on your Mac, once:

```bash
scripts/signing-certificate.sh
```

Build the app, put it in Applications and open it. An older copy goes to the Trash:

```bash
scripts/install.sh
```

Then open **Agents** in the strip at the left edge. It has the setup for each client to copy. [docs/mcp-setup.md](docs/mcp-setup.md) explains the tools and what agents may read.

## Keyboard shortcuts

| Keys | What they do |
|---|---|
| `⌃⌥G` | Show or hide GLASSROOM from any app |
| `⌃⌥Space` | Talk from any app: press to talk, press again to send |
| `⌘N` | New chat |
| `⌘L` | Go to the message box |
| `⌘K` | Search chats and models |
| `⌃Tab`, `⌃⇧Tab` | Next and previous chat, or the other half of a split view |
| `⌘.` | Stop the visible chats |
| `Esc` | Close what is open, cancel a recording or stop the answer, in this order |
| `↑` in the empty message box | Take back the message that waits |
| `⌘\` | Show or hide the list of chats in a narrow window |
| `⌘+`, `⌘-`, `⌘0` | Larger, smaller and normal text |
| `⌘,` | Settings |
| `⌘/` | Show all keys |

The first two can be changed in Settings.

## Development

```bash
npm run tauri:dev
```

This checks everything: it builds the interface, then runs the linter and all tests. Every commit runs the fast part, `scripts/check.sh --fast`.

```bash
scripts/check.sh
```

The tests use a stand-in for LM Studio. After an update of LM Studio, and for every new model, check against the real one. This loads the smallest model you have, or the one you name behind `--live`, and unloads it again. It also asks Hugging Face for the shop:

```bash
scripts/check.sh --live
```

```text
crates/glass-core/   The engine: chats, models, memory, queue, MCP server, voice
src-tauri/           The macOS app around it
src/                 The window: React, TypeScript and plain CSS
tests/               Rules of the window, tested without a browser
tools/test-set/      Compare models on the same jobs
docs/                Setup for agents, and why things are the way they are
```

- [docs/decisions.md](docs/decisions.md): every technical decision, with its reasons and what to watch out for
- [docs/liquid-glass-research.md](docs/liquid-glass-research.md): how the glass works in a web view on macOS

## Where your data is

| What | Where |
|---|---|
| Settings and chats | `~/Library/Application Support/glassroom/` (`config.json`, `glassroom.db`) |
| Backups | `backups/` in the same folder: one a day (the last 7), one before every upgrade (the last 3) |
| Log | `~/Library/Logs/GLASSROOM/`, 14 days, without prompts or answers |
| Speech models (optional) | `~/Library/Application Support/glassroom/models/` and `~/.cache/k/` |

**Rescuing a damaged file.** Try this before you go back to a backup, because a backup lacks everything that came after it. Quit GLASSROOM, move `glassroom.db` to another folder, together with `glassroom.db-wal` and `glassroom.db-shm` if they are there, and run this in that folder. It names macOS's own `sqlite3`, because others often lack `.recover`:

```bash
/usr/bin/sqlite3 glassroom.db .recover | /usr/bin/sqlite3 rescued.db
```

Copy `rescued.db` to where `glassroom.db` was, under that name.

**Going back to a backup.** Quit GLASSROOM, move `glassroom.db` away as above, copy the backup to its place and name it `glassroom.db`. Settings > Backups and Log opens the folder.

**Starting without any chats** when `glassroom.db` is gone: move the folder `backups` somewhere else. As long as it is there, GLASSROOM takes a missing file for a loss and says so.
