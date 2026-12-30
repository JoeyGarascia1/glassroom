# Decisions

Why GLASSROOM is built the way it is. Each entry has the reason (**Context**), what was done (**Decision**) and what to watch out for when you change it (**Future Impact**). Where two entries disagree, the later one counts.

If you only read a few, read [026](#adr-026-native-macos-glassmaterialvariantclear--single-stack-optical-clarity-research-logged) before touching the look, [030](#adr-030-delegation-that-saves-tokens-files-by-path-a-queue-honest-results) before touching what agents can do, [031](#adr-031-reliable-all-day-real-memory-figures-backups-honest-failures-a-way-back) before touching what is saved, [034](#adr-034-memory-for-every-job-that-runs-at-once) before touching memory, and [048](#adr-048-one-way-to-ask-lm-studio-memory-for-what-it-leaves-behind-and-a-check-against-the-real-one) before touching how LM Studio is asked.

| Topic | Entries |
|---|---|
| **Agents and jobs** | [002](#adr-002-rmcp-v3160--axum-v08--schemars-v12-for-embedded-mcp) MCP server with `rmcp` and `axum`<br>[016](#adr-016-full-sender-identity--thought-level-sender_label--minimal-telemetry-footer) Who sent a task, and how hard it thinks<br>[028](#adr-028-day-one-readiness-for-the-three-window-workflow-async-jobs-host-aware-config-compact-layout--mcp-rework) Jobs return first, then load<br>[030](#adr-030-delegation-that-saves-tokens-files-by-path-a-queue-honest-results) Files by path, and a queue<br>[033](#adr-033-ready-for-a-real-engine-context-within-the-budget-answers-with-an-end-our-own-connector) Context within the budget, and our own connector<br>[035](#adr-035-agents-jobs-wait-while-the-mac-is-short-of-memory) Agents wait while memory is short<br>[037](#adr-037-crashes-of-the-engine-missing-models-and-two-roles) Engine crashes, missing models, two roles<br>[043](#adr-043-quoted-lines-are-looked-up-and-comparisons-are-fair) Quoted lines are looked up<br>[047](#adr-047-jobs-that-read-what-was-meant-a-quicker-start-and-folders-with-every-chat) Misspelled parameters, messy logs, finished jobs<br>[049](#adr-049-your-own-answer-first-a-shop-that-counts-the-chats-and-work-worth-handing-over) The user's answer goes first, and which work is worth handing over<br>[050](#adr-050-a-stricter-quote-check-unsent-text-that-stays-and-the-right-gguf-file) A stricter quote check, and why a job waits<br>[051](#adr-051-quotes-that-hold-downloads-that-are-followed-and-versions-kept-apart) Quotes that hold, and models whose thinking can't be set<br>[052](#adr-052-the-right-folder-nothing-lost-and-a-comparison-that-can-tell) How many test jobs a comparison needs<br>[053](#adr-053-nothing-in-between-and-examples-that-think) the test set goes before agents, and the longer of two tries stays<br>[054](#adr-054-the-first-weeks-with-two-models-and-two-agents) changed slashes, files sent twice, and jobs the user stops<br>[055](#adr-055-documents-own-chats-first-and-a-stop-that-only-silences) PDF, Word and Excel files<br>[056](#adr-056-documents-with-everything-in-them) Word, forms, e-mails and notebooks in full, quotes from PDFs<br>[057](#adr-057-new-files-are-changes-too) What a stopped job wrote comes whole; gaps in Word files, notebooks and e-mails |
| **Models and memory** | [008](#adr-008-mock-mode-virtual-96-gb-unified-memory-preview) Mock mode pretends to have 96 GB<br>[019](#adr-019-show-full-installed-system-ram-128-gb--8-gb--free-for-local-models-headroom) Show all of the Mac's memory<br>[020](#adr-020-exact-macos-activity-monitor-telemetry-vm_stat--memory_pressure--q--load-guardrails) Memory figures like Activity Monitor's<br>[021](#adr-021-embedded-multi-source-model-shop-lmstudio-community-mlx-community-hugging-face) Model shop<br>[024](#adr-024-active-keystroke-debounced--cached-model-shop-search) Search while typing in the shop<br>[034](#adr-034-memory-for-every-job-that-runs-at-once) Memory for every job that runs at once<br>[036](#adr-036-memory-for-qwen4-and-for-new-kinds-of-models) Memory for Qwen4 and new kinds of models<br>[040](#adr-040-daily-use-thinking-for-bulk-work-and-plainer-words) Thinking for bulk work, and plainer words<br>[048](#adr-048-one-way-to-ask-lm-studio-memory-for-what-it-leaves-behind-and-a-check-against-the-real-one) Memory that LM Studio leaves behind, models that take one job at a time<br>[049](#adr-049-your-own-answer-first-a-shop-that-counts-the-chats-and-work-worth-handing-over) The shop counts the chats, and a refusal names the setting<br>[050](#adr-050-a-stricter-quote-check-unsent-text-that-stays-and-the-right-gguf-file) The right GGUF file, and a fairer comparison<br>[051](#adr-051-quotes-that-hold-downloads-that-are-followed-and-versions-kept-apart) Downloads that are followed, and versions of a model kept apart<br>[052](#adr-052-the-right-folder-nothing-lost-and-a-comparison-that-can-tell) The right folder for a model, and which level the main one thinks at<br>[053](#adr-053-nothing-in-between-and-examples-that-think) a message waits for a model that is being unloaded; the thinking level is saved<br>[054](#adr-054-the-first-weeks-with-two-models-and-two-agents) "medium" on Qwen4, Nemotron's memory, and second versions of a model<br>[055](#adr-055-documents-own-chats-first-and-a-stop-that-only-silences) A fair test set, and helpers out of the shop |
| **Chats and the message box** | [011](#adr-011-split-view-as-a-draggable-canvas-layout-not-a-separate-tab) Split view is a layout, not a tab<br>[012](#adr-012-unified-sidebar-feed-active--indented-dual-bracket-top-history-bottom) One list for all chats<br>[013](#adr-013-live-vs-code-workspace-git-diff-inspector--inline-diff-cards) Git changes of VS Code projects<br>[022](#adr-022-unified-pinnable-sidebar-chats-removing-active-vs-history-split) Pinned chats<br>[038](#adr-038-marks-and-a-test-set-of-the-users-own-jobs) Marks and a test set<br>[041](#adr-041-the-message-box-belongs-to-one-chat-and-chats-can-be-renamed) The message box belongs to one chat<br>[042](#adr-042-nothing-typed-or-saved-gets-lost-by-accident) Nothing typed or saved gets lost<br>[044](#adr-044-a-calmer-window-and-messages-written-ahead) A calmer window, and messages written ahead<br>[045](#adr-045-less-waiting-at-the-start-before-an-answer-and-while-reading) Less waiting<br>[050](#adr-050-a-stricter-quote-check-unsent-text-that-stays-and-the-right-gguf-file) Unsent text stays, search is easier<br>[053](#adr-053-nothing-in-between-and-examples-that-think) names, warnings and the keyboard place stay<br>[054](#adr-054-the-first-weeks-with-two-models-and-two-agents) a new chat takes the main model<br>[055](#adr-055-documents-own-chats-first-and-a-stop-that-only-silences) Own chats first, a thinking level per model<br>[056](#adr-056-documents-with-everything-in-them) An agent's chat goes on as the agent asked |
| **Look and glass** | [007](#adr-007-native-tauri-plugin-liquid-glass--restricted-css-refraction) Native glass, little CSS blur<br>[014](#adr-014-crystal-clear-native-liquid-glass-glassmaterialvariantclear) Clear glass<br>[015](#adr-015-apple-hig-liquid-glass-contrast--regular-material-glassmaterialvariantregular) Contrast on glass<br>[017](#adr-017-sync-nswindowappearance-via-set_window_theme--single-stack-translucent-vibrancy) The window's own light and dark mode<br>[018](#adr-018-frameless-chat-on-glass-with-css-mask-image-fade--live-activity-monitor-memory-pressure-graph) Chat on glass, and the memory graph<br>[023](#adr-023-streamlined-box-free-chat-stream-with-right-aligned-sent-bubbles) No boxes in the chat<br>[025](#adr-025-sidebar-live-inference-strip-above-memory-pressure) Live figures in the sidebar<br>[026](#adr-026-native-macos-glassmaterialvariantclear--single-stack-optical-clarity-research-logged) Never stack blur or transparency<br>[046](#adr-046-one-even-tint-pinned-models-with-switches-and-a-light-under-the-cursor) One even tint, and switches for pinned models |
| **Reliability and speed** | [003](#adr-003-runtime-sqlx-queries--sqlite-wal-teardown) SQLite with queries at runtime<br>[004](#adr-004-batched-ipc-channel-vecappevent-for-smooth-dual-streams) Events reach the window in batches<br>[010](#adr-010-absolute-lms-resolution--4-second-teardown-ceiling) Finding `lms`, and quitting in time<br>[027](#adr-027-full-stack-audit-hardening-live-sse-framing-end-to-end-cancellation-guardrails-120-fps-render--native-clarity-controls) First audit: streams, cancelling, guardrails<br>[029](#adr-029-round-4-audit-fixes-right-chat-nothing-lost-nothing-left-running) Second audit: the right chat, nothing left running<br>[031](#adr-031-reliable-all-day-real-memory-figures-backups-honest-failures-a-way-back) Backups, honest failures, a log<br>[039](#adr-039-what-the-review-of-adr-036-to-adr-038-found) What the review of 036 to 038 found<br>[047](#adr-047-jobs-that-read-what-was-meant-a-quicker-start-and-folders-with-every-chat) The database is checked while the window opens<br>[048](#adr-048-one-way-to-ask-lm-studio-memory-for-what-it-leaves-behind-and-a-check-against-the-real-one) How LM Studio is asked, and a check against the real one<br>[052](#adr-052-the-right-folder-nothing-lost-and-a-comparison-that-can-tell) What a crash leaves behind, and files from the internet<br>[053](#adr-053-nothing-in-between-and-examples-that-think) no leftover test chat; a download says at once that LM Studio is closed<br>[057](#adr-057-new-files-are-changes-too) New files count as changes, and small files that unpack to huge ones are refused |
| **Voice, build and daily use** | [001](#adr-001-pin-ort--200-rc11-for-kokoro-micro-v130) The `ort` version is pinned<br>[005](#adr-005-whisper-rs-metal-build--cmake-requirement) `whisper-rs` needs CMake<br>[006](#adr-006-isolated-os-threads-for-audio-io-cpal-whisper-rs-kokoro-micro-rodio) Audio has its own threads<br>[009](#adr-009-bundle-identifier--tauri-cli-choice) Bundle identifier and Tauri CLI<br>[032](#adr-032-easier-to-live-with-one-shortcut-a-quiet-menu-bar-icon-retry-and-edit-readable-text) One shortcut and a quiet menu bar icon<br>[054](#adr-054-the-first-weeks-with-two-models-and-two-agents) speech begins with the first sentence, and LM Studio is found while the app is open<br>[055](#adr-055-documents-own-chats-first-and-a-stop-that-only-silences) The first stop only silences |

---

## ADR-001: Pin `ort = "=2.0.0-rc.11"` for `kokoro-micro v1.3.0`
- **Context:** `kokoro-micro v1.3.0` specifies `ort = "2.0.0-rc.11"` in its published manifest. Cargo treats `2.0.0-rc.15` as compatible, which introduced a breaking API change (`Session::builder(&Environment)` vs zero-arg `Session::builder()`), failing compilation inside `kokoro-micro/src/device.rs`.
- **Decision:** Explicitly pin `ort = { version = "=2.0.0-rc.11", features = ["ndarray"] }` in workspace `Cargo.toml` and `crates/glass-core/Cargo.toml`.
- **Future Impact:** When upgrading `kokoro-micro` past `1.3.0`, inspect its `Cargo.toml` and remove or bump this `ort` pin to match the `ort` release candidate it targets.

## ADR-002: `rmcp v3.16.0` + `axum v0.8` + `schemars v1.2` for Embedded MCP
- **Context:** the original specification requires the modern 2026-07-28 Streamable HTTP MCP transport (`rmcp = "3.8+"`), not legacy 2024 HTTP+SSE (`rmcp 0.3`).
- **Decision:** Mounted `StreamableHttpService` via `rmcp = { version = "3.8", features = ["server", "macros", "schemars", "transport-streamable-http-server"] }` (resolved to `3.16.0`) inside `axum 0.8` at `http://127.0.0.1:8000/mcp`, plus `GET /health` for bridge diagnostics.
- **Future Impact:** Adding new MCP tools only requires adding `#[tool(...)]` methods to `GlassMcpHandler` in `crates/glass-core/src/mcp/mod.rs` with `#[derive(Deserialize, schemars::JsonSchema)]` arg structs. Keep `schemars` on `1.x` to stay aligned with `rmcp 3.x`.

## ADR-003: Runtime `sqlx` Queries & SQLite WAL Teardown
- **Context:** Compile-time `sqlx::query!` macros require a live `DATABASE_URL` during `cargo build` and complicate clean builds on fresh machines.
- **Decision:** Use runtime `sqlx::query(...)` with `sqlx 0.8` (`sqlite`, `runtime-tokio`), embedding `crates/glass-core/src/db/schema.sql` via `include_str!`. Configure `PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;` on connect, and execute `PRAGMA wal_checkpoint(TRUNCATE);` + `pool.close()` during `GlassCore::shutdown()`.
- **Future Impact:** Schema additions in future releases should be implemented as idempotent `ALTER TABLE` / versioned migrations inside `Database::connect` so existing user databases at `~/Library/Application Support/glassroom/glassroom.db` upgrade cleanly without data loss.

## ADR-004: Batched IPC Channel (`Vec<AppEvent>`) for Smooth Dual Streams
- **Context:** Two concurrent local MLX streams can emit 150–250+ token events per second, which can saturate `WKWebView` IPC if dispatched per-token.
- **Decision:** `forward_events` in `crates/glass-core/src/forward.rs` collects `AppEvent`s from the Rust `tokio::sync::broadcast` bus and joins consecutive `ThoughtDelta` and `TextDelta` frames for the same `(chat_id, message_id)` before sending a single `Vec<AppEvent>` batch over `tauri::ipc::Channel`. Since ADR-032 a batch leaves at most every 40 ms, or every 500 ms while the window can't be seen; anything held back is sent the moment it can. Zustand applies the entire batch in one `set(...)` transaction.
- **Future Impact:** Any new streaming event variant added to `AppEvent` automatically benefits from batching; add coalescing rules in `forward.rs` if introducing new high-frequency delta variants.

## ADR-005: `whisper-rs` Metal Build & `cmake` Requirement
- **Context:** `whisper-rs v0.15.1` (`metal` feature) compiles vendored `whisper.cpp` + Metal shaders via `cmake` in `whisper-rs-sys`. A Mac has no `cmake` of its own.
- **Decision:** Use any `cmake` on `PATH`, for example from `pip3 install cmake`, which needs neither sudo nor Homebrew. Whisper inference threads are capped to `available_parallelism().min(4)` inside `crates/glass-core/src/voice/stt.rs` to protect UI frame pacing.
- **Future Impact:** On a fresh macOS build machine (like the future M5 Max), ensure `cmake` (`brew install cmake` or `pip3 install cmake`) is on `PATH` before compiling. Also place a GGML model (e.g., `ggml-base.en-q5_1.bin` or `ggml-large-v3-turbo-q8_0.bin`) into `~/Library/Application Support/glassroom/models/` to activate live mic transcription; typed Voice Director directives and Kokoro TTS work even without a GGML file.

## ADR-006: Isolated OS Threads for Audio I/O (`cpal`, `whisper-rs`, `kokoro-micro`, `rodio`)
- **Context:** CoreAudio streams (`cpal::Stream`, `rodio::OutputStream`) are `!Send` on macOS, and CPU/Metal STT/TTS inference must never block Tokio workers serving MCP HTTP requests or SSE streams.
- **Decision:** Spawned two dedicated OS threads (`glass-voice-stt` and `glass-voice-tts`) communicating via bounded `std::sync::mpsc::sync_channel` queues. `kokoro-micro::TtsEngine::new()` initializes lazily on the first spoken phrase inside a thread-local Tokio runtime so app launch stays instant.
- **Future Impact:** Never move `cpal::Stream` or `rodio::OutputStream` onto Tokio tasks. Any future wake-word or VAD detector should live inside `glass-voice-stt`.

## ADR-007: Native `tauri-plugin-liquid-glass` + Restricted CSS Refraction
- **Context:** Full-screen CSS `backdrop-filter: blur(40px)` causes frame drops during high-rate text streaming on Apple Silicon WebKit.
- **Decision:** Apply Apple's native `NSGlassEffectView` (`tauri-plugin-liquid-glass v0.1.6`) to the root window with automatic fallback on older macOS, and restrict CSS `backdrop-filter: blur(40px) saturate(200%)` + specular/caustic/glare layers strictly to floating surfaces (`TopNav`, `ComposerDock`, `ModelInspector`, `VoicePopover`, `FoldersView` sleeves, `DevSimulator`).
- **Future Impact:** Avoid adding `backdrop-filter` to scrolling message items (`StreamPane` rows) or sidebar list items so 60–120 FPS rendering is preserved during dual streaming.

## ADR-008: Mock Mode Virtual 96 GB Unified Memory Preview
- **Context:** The 4 mock models (`63 GB`, `61 GB`, `48 GB`, `7.6 GB`) target the future 128 GB M5 Max (`metal_budget_gb: 96.0`), while the dev machine is an 8 GB M1 (`dev_m1_8gb`, `metal_budget_gb: 5.5`).
- **Decision:** In `provider_mode == "mock"`, `telemetry::sample_memory` projects loaded mock model weights against a 96 GB virtual budget (labeled `Unified Memory (Sim)`) while exposing real host RAM from `sysinfo` in the tooltip. In `live` mode, it strictly reports real host unified memory against the active hardware profile's `metal_budget_gb`.
- **Future Impact:** Switching to `"live"` + `"prod_m5max_128gb"` in `config.json` (or Settings UI) transitions seamlessly with zero code changes.

## ADR-009: Bundle Identifier & Tauri CLI Choice
- **Context:** the original specification names the bundle identifier `com.glassroom.app`. Tauri v2 emits a non-fatal warning noting that `.app` suffixes on macOS bundle IDs are discouraged by Apple notarization tooling.
- **Decision:** Kept `com.glassroom.app` as specified, and used `@tauri-apps/cli` (`npm run tauri`) rather than compiling `cargo-tauri` from source.
- **Future Impact:** Before notarizing or distributing `GLASSROOM.app` outside local personal use, consider changing `identifier` in `src-tauri/tauri.conf.json` to `com.glassroom.desktop` or `com.glassroom.cockpit`.

## ADR-010: Absolute `lms` Resolution & 4-Second Teardown Ceiling
- **Context:** macOS Dock-launched `.app` bundles do not inherit `.zshrc` `PATH`.
- **Decision:** `LifecycleManager::resolve_lms_binary()` checks `$HOME/.lmstudio/bin/lms`, `/opt/homebrew/bin/lms`, `/usr/local/bin/lms`, then `which lms`. On `RunEvent::ExitRequested`, teardown runs `runner.cancel_all()`, `voice.shutdown()`, `mcp.shutdown()`, SQLite `wal_checkpoint(TRUNCATE)`, and (in `live` mode) `lms unload --all` + stopping managed server/daemon, hard-capped at 4 seconds.
- **Future Impact:** Any future background subprocesses managed by `glass-core` must register with `GlassCore::shutdown()` and respect the 4-second quit budget.

## ADR-011: Split-View as a Draggable Canvas Layout (Not a Separate Tab)
- **Context:** Having `Split` as a standalone top-nav tab forced unnecessary tab switching and hid which chats were paired together.
- **Decision:** Removed `Split` from `TopNav` and the icon rail. Split-View is now a layout state of the `Chats` canvas whenever `primaryChatId` and `secondaryChatId` are paired, separated by a pointer-draggable glass resize handle (`14%`–`86%`, double-click resets to `50/50`, persisted to `ui_state`) plus per-pane `Focus`/`50/50`/`Swap`/`Close` controls.
- **Future Impact:** Any feature that launches a second concurrent pane (Voice Director auto-split, MCP orchestrator arrival, Composer Split) simply sets `secondaryChatId` while keeping `activeTab = "stream"`.

## ADR-012: Unified Sidebar Feed (Active + Indented Dual Bracket Top, History Bottom)
- **Context:** Splitting `Initiated by Me` and `From Orchestrator` into separate tabs/sections fragmented active visibility.
- **Decision:** Merged all origins (`Me`, `Voice`, `Neon`, `Claude`) into one unified sidebar feed distinguished by compact inline origin badges. Active/running chats pin to the top under `ACTIVE`; paired Dual Split chats render indented together inside a `.dual-split-group` bracket with a `DUAL SPLIT` badge and 1-click unsplit. All inactive/completed chats appear below under `HISTORY`.
- **Future Impact:** Future caller origins (e.g., Codex or custom MCP agents) plug into `originBadge()` without adding new sidebar tabs.

## ADR-013: Live VS Code Workspace Git Diff Inspector & Inline Diff Cards
- **Context:** Projects live in VS Code folders, and clickable change summaries are useful (`3 files changed · +162 -14 · Review diff →`) directly inside GLASSROOM.
- **Decision:** Added `crates/glass-core/src/diff.rs` to discover recent VS Code project folders (`storage.json` + local roots), execute `git diff` / `git status` for real line-numbered unified diffs (including untracked files), emit `StreamBlock::FileDiff` inline in streams (stored backwards-compatibly in `message_blocks` with `metadata_json.is_file_diff = true`), and render a full-height `DiffDrawer` + `Open in VS Code` action.
- **Future Impact:** Real agent tool runs that mutate files in a linked repo can emit `StreamBlock::FileDiff` after `inspect_workspace_diff()` with zero schema migration required.

## ADR-014: Crystal-Clear Native Liquid Glass (`GlassMaterialVariant::Clear`)
- **Context:** Opaque charcoal backgrounds and smoky `rgba(26, 29, 36, 0.56)` fills obscured Apple's native `NSGlassEffectView` translucency and made glass appear gray/black.
- **Decision:** Switched native window material to `GlassMaterialVariant::Clear` (`tint_color: None`), made `.cockpit-shell` translucent, defaulted backdrop to `Pure Clear` (no colored blobs unless chosen in Settings), and tuned `.liquid-glass` to high-transmission clear white refraction (`blur(22px) saturate(185%) brightness(1.06)`).
- **Future Impact:** Maintain high-contrast ink tokens (`--ink-primary`) and avoid opaque gray/black surface fills when adding new drawers or modals.

## ADR-015: Apple HIG Liquid Glass Contrast & Regular Material (`GlassMaterialVariant::Regular`)
- **Context:** Using `GlassMaterialVariant::Clear` with low-alpha light frost (`rgba(255,255,255,0.24)`) over dark macOS desktops/VS Code caused dark ink on the sidebar to become nearly unreadable.
- **Decision:** Switched native window material to Apple HIG's mandated `GlassMaterialVariant::Regular` for text-bearing navigation surfaces, auto-matched initial theme to macOS `prefers-color-scheme`, raised Light Mode frost opacity (`0.74–0.84`) so dark ink (`#0b0e14`) holds >=10:1 contrast even over pitch-black windows behind the app, and paired Dark Mode translucent crystal (`0.48–0.66`) with pure crisp white ink (`rgba(255,255,255,0.96)`). Floated the sidebar inside a concentric rounded panel (`border-radius: 16px`) clearing the native macOS Overlay traffic lights.
- **Future Impact:** Never lower Light Mode frosted panel opacity below `0.72` for text-bearing chrome, and test both themes against dark and bright desktop backgrounds.

## ADR-016: Full Sender Identity + Thought Level (`sender_label`) & Minimal Telemetry Footer
- **Context:** Short origin tags (`Neon`, `Claude`) omitted the sending model version and reasoning effort; the `Focus` split button was redundant with the draggable splitter; the 24h Activity sparkbar and 28-block VRAM barcode felt cluttered/cheeky.
- **Decision:** Added idempotent `ALTER TABLE chats ADD COLUMN sender_label TEXT` migration and `sender_label`/`thought_level` fields across `StartTurnRequest` and MCP `DelegateTaskArgs` (defaulting to `"Neon 4 High"` / `"Claude Opus 4.6 High"`). Removed the Split `Focus` button (using authored SVG `IconSwap` + `IconClose`), removed the `24h Activity` sparkbar, and replaced the barcode VRAM gauge with a sleek 4px continuous hairline Apple memory meter.
- **Future Impact:** Frontier MCP callers can pass explicit `sender_label` (e.g., `"Neon 4 High"`, `"Claude Sonnet 4.6 Medium"`) or `thought_level` and GLASSROOM persists and displays it across the sidebar, stream panes, and Folders explorer.

## ADR-017: Sync `NSWindow.appearance` via `set_window_theme` + Single-Stack Translucent Vibrancy
- **Context:** there were two root causes of sidebar opacity/contrast failure: (1) stacking `--bg-canvas` (0.62) under `--bg-sidebar` (0.82) produced 93.2% solid opaque white, killing native macOS blur; (2) toggling in-app Light/Dark never called `window.set_theme(...)`, leaving `NSGlassEffectView` in Dark Aqua under Light Mode dark ink (or vice versa).
- **Decision:** Added `set_window_theme` Tauri command (`window.set_theme(Some(Theme::Light | Theme::Dark))`) invoked on bootstrap and every theme switch so native macOS `NSGlassEffectView` flips appearance in lockstep. Lowered `.cockpit-shell` (`--bg-canvas: 0.08` light / `0.14` dark) and `.mission-sidebar` (`0.30` light / `0.065` dark) to single-stack translucent glass, plus `@media (prefers-reduced-transparency: reduce)` fallback.
- **Future Impact:** Never double-stack high-alpha layers on top of `--bg-canvas`; always sync `api.setWindowTheme` whenever theme changes.

## ADR-018: Frameless Chat-on-Glass with CSS `mask-image` Fade & Live Activity Monitor Memory Pressure Graph
- **Context:** The outer `.stream-pane` card box created dead margins around chats instead of letting conversations sit directly on the frosted glass. Activity Monitor's Memory Pressure graph was missing, too.
- **Decision:** Removed `.stream-pane` outer card box completely (`background: transparent; border: none`), floated `.pane-header` as a crisp glass pill, and applied CSS `mask-image` scroll-edge fade to `.pane-feed` so scrolling messages dissolve into native OS glass behind the floating header and bottom Composer Dock. Added a 2-second rolling `kern.memorystatus_vm_pressure_level` + `sysinfo` telemetry sampler feeding an authentic recessed Liquid Glass Activity Monitor SVG area graph (`Nominal` green / `Elevated` yellow / `Critical` red).
- **Future Impact:** Keep `.pane-feed` top/bottom `mask-image` stop offsets aligned with `.pane-header` height and `.composer-dock` clearance.

## ADR-019: Show Full Installed System RAM (`128 GB` / `8 GB`) + `Free for Local Models` Headroom
- **Context:** Displaying only macOS's ~75% Metal wired ceiling (`96 GB` on a 128 GB M5 Max or `5.5–6 GB` on an 8 GB M1) made the machine look smaller than its actual installed RAM.
- **Decision:** Updated `MemorySnapshot` in `crates/glass-core/src/telemetry.rs` to report `total_system_gb` (full `128 GB` in Mock Mode, exact installed `8 GB` in Live Mode), `model_weights_gb` (resident weights of currently loaded models), and `free_for_models_gb` (remaining headroom under macOS's GPU/OS safety ceiling), shown directly under the Activity Monitor Memory Pressure Graph.
- **Future Impact:** Keep `total_system_gb` equal to physical/simulated total RAM and compute `free_for_models_gb` against macOS's wired Metal ceiling so users never confuse total RAM with usable GPU headroom.

## ADR-020: Exact macOS Activity Monitor Telemetry (`vm_stat` + `memory_pressure -Q`) & Load Guardrails
- **Context:** `sysinfo::used_memory()` read ~0.7 GB lower than macOS Activity Monitor because macOS counts `App Memory + Wired + Compressed + kernel/GPU overhead` differently. Users also need hard OOM guardrails preventing loading models larger than available RAM headroom.
- **Decision:** Replaced host RAM sampling on macOS with native `vm_stat`, `sysctl -n hw.memsize vm.swapusage kern.memorystatus_vm_pressure_level`, and `memory_pressure -Q`, matching Activity Monitor's `Memory Used`, `App Memory`, `Wired`, `Compressed`, `Cached Files`, `Swap`, and `Memory Pressure %`. Added a clickable `MemoryPopover` listing top live macOS process memory utilizers (grouped by app via `sysinfo`) + 1-click model Unload, and enforced a hard guardrail inside `GlassCore::load_model()` blocking loads where `size_gb + kv_overhead > free_for_models_gb`.
- **Future Impact:** Any future model-loading entry point (MCP, Voice Director, auto-load on chat) should route through `GlassCore::load_model()` so the RAM guardrail protects macOS consistently. (Since ADR-048 the figures come straight from the kernel, without starting other programs.)

## ADR-021: Embedded Multi-Source Model Shop (`lmstudio-community`, `mlx-community`, `Hugging Face`)
- **Context:** Users want to browse LM Studio & Apple MLX model catalogs and pull models directly from GLASSROOM's `Models` tab without opening LM Studio.
- **Decision:** Added `crates/glass-core/src/shop.rs` querying Hugging Face's public API (`lmstudio-community`, `mlx-community`, and `filter=mlx`) with a curated offline fallback catalog, RAM fit badges computed against live `free_for_models_gb` / `total_system_gb`, and 1-click download (`POST /api/v1/models/download` or `lms get` in Live Mode; instant mock pool registration in Mock Mode).
- **Future Impact:** Adding Ollama or custom registry sources only requires adding a new `source` arm in `crates/glass-core/src/shop.rs`. (Since ADR-048 there is no offline list: it only had old models. The shop says when Hugging Face can't be reached.)

## ADR-022: Unified Pinnable Sidebar Chats (Removing Active vs. History Split)
- **Context:** Splitting sidebar chats into separate `ACTIVE` and `HISTORY` lists added unnecessary vertical churn. One list with optional pinning at the top is simpler.
- **Decision:** Merged sidebar chats into a single `Chats` section in `Sidebar.tsx` with hover-reveal `IconPin` toggles persisted in SQLite `ui_state` (`pinnedChatIds`), floating pinned chats to the top in pin order while preserving the indented `Dual Split` bracket when two chats are paired.
- **Future Impact:** Keep all chat listing logic inside the unified `orderedChats` selector; avoid re-introducing multi-bucket sidebar partitions.

## ADR-023: Streamlined Box-Free Chat Stream with Right-Aligned Sent Bubbles
- **Context:** Stacked bordered boxes for headers, thoughts, tool calls, and code blocks cluttered the main chat stage; only sent prompts and interactive file diffs benefited from distinct card/bubble framing.
- **Decision:** Flattened `.pane-header`, `.thought-inline` (`Thought for 1.1s ▸`), `.tool-inline` (`cargo_check`), and `.md-code-block` into clean box-free flowing typography directly on the glass. Separated conversation direction left-to-right: sent messages (You / Voice / Neon / Claude) sit right-aligned in the exact same subtle glass bubble style as the interactive `3 files changed` diff review card (`.inline-diff-card`), while local model reasoning, tools, answers, and diff cards flow down the left.
- **Future Impact:** Keep assistant stream elements borderless/flowing so the `3 files changed` diff card and right-side sent bubbles remain the only intentional card surfaces inside a thread.

## ADR-024: Active Keystroke-Debounced & Cached Model Shop Search
- **Context:** Requiring users to type a full word and press Enter/Submit made Model Shop discovery sluggish.
- **Decision:** Added instant client-side narrowing on every keystroke in `ModelsView.tsx` paired with a 240ms debounced live Hugging Face API query, stale-response request ID guards (`shopSearchReqId`), and a 48-entry in-memory query cache (`shopQueryCache`) in `useCockpitStore.ts` so backspacing and tab switches resolve in 0ms without redundant network traffic.
- **Future Impact:** Keep `shopSearchReqId` guarding every async shop fetch so out-of-order responses never overwrite newer keystrokes.

## ADR-025: Sidebar Live Inference Strip Above Memory Pressure
> ADR-044 replaces the figures in the strip with plain words. The strip itself stays.

- **Context:** On Apple Silicon, live decode speed (`tok/s`), effective unified memory bandwidth (`GB/s`), TTFT, and KV-cache context fill are high-signal indicators of local inference health, especially during concurrent Split-View runs.
- **Decision:** Enhanced `applyStreamBlock` in `useCockpitStore.ts` to compute real-time rolling `tok/s`, live TTFT, and prompt/output token counts while deltas stream, and mounted a compact **Live Inference Strip** directly above the Activity Monitor Memory Pressure graph in `Sidebar.tsx`. Expands live with active model(s), combined `tok/s`, estimated `GB/s` decode bandwidth (sparse MoE-aware), `TTFT`, and a KV-cache fill progress bar; collapses quietly to last-run summary when idle.
- **Future Impact:** Any future per-run metrics (prompt prefill `pp tok/s`, KV-cache RAM footprint, or one-click Abort) slot cleanly into this strip.

## ADR-026: Native macOS `GlassMaterialVariant::Clear` + Single-Stack Optical Clarity (Research Logged)
- **Context:** `GlassMaterialVariant::Regular` combined with `--bg-canvas` alpha veils and `18px–28px` CSS double-blur made the window look milky instead of clear Liquid Glass; `.icon-rail`'s `border-right` plus `.mission-sidebar`'s `6px` left margin also created a thin vertical artifact strip.
- **Decision:** Probed `NSGlassEffectView` on macOS 27 (`set_variant:`, `setStyle:`, `setTintColor:`, `setCornerRadius:`, `set_scrimState:`), switched startup to `GlassMaterialVariant::Clear` in `src-tauri/src/lib.rs`, added live `set_glass_variant` switcher in Settings (`Clear`, `Dock Crystal`, `Control Center`, `Regular`), set `--bg-canvas: transparent`, lowered sidebar/control fills to sheer crystal with crisp specular rims (`blur(6px)` sidebar / `blur(12px) saturate(210%)` pills), removed `.icon-rail` right border and sidebar left margin, and documented all findings in `docs/liquid-glass-research.md`.
- **Future Impact:** Reference `docs/liquid-glass-research.md` before modifying any glass token or `backdrop-filter` rule; never re-introduce double alpha/blur stacking or vertical rail divider borders.

## ADR-027: Full-Stack Audit Hardening (Live SSE Framing, End-to-End Cancellation, Guardrails, 120 FPS Render & Native Clarity Controls)
- **Context:** a full-stack audit identified live-mode LM Studio stream bugs (chunk-boundary UTF-8 corruption, silent mid-stream failures, non-propagated aborts, missing idle timeout), bypassed OOM/profile guardrails, StrictMode double-apply & DB-overwrite sync gaps, dual-stream IPC coalescing & React render storms, missing macOS `Info.plist` microphone string, and unbounded quit teardown.
- **Decision:**
  1. **Live LM Studio & Runner:** Rewrote `LmStudioProvider::stream_chat` with byte-level `b'\n'` line buffering, full HTTP error body extraction, 60s idle timeout, `tx.send().is_err()` abort propagation, stateful split-delta `<think>` + stray `</think>` parser, `stream_options.include_usage` real token stats + decode-only `tok/s`, `finish_reason: "length"` notice, and non-LLM model filtering. Added `sanitize_history_messages` (strict role alternation & context truncation), `cancel_run` (`'cancelled'` DB status via `PRAGMA user_version = 2` migration), `max_concurrent_streams` semaphore admission control, and `ensure_model_ready_for_inference` across all chat/MCP/voice paths.
  2. **Lifecycle, Telemetry, MCP & Voice:** Added `src-tauri/Info.plist` (`NSMicrophoneUsageDescription`), 6s hard ceiling on `ExitRequested`, atomic `config.json` writes with corrupt-file backups, single-start 2s memory sampler (`spawn_blocking` + `iogpu.wired_limit_mb` + profile `metal_budget_gb`), startup stale-status reconciliation, `VoiceDirector` `Weak<GlassCore>` + `Lagged` recovery + bounded 60s `try_lock` audio buffer, MCP `CallToolResult::error` (`isError: true`) + localhost `Origin`/`Host` DNS-rebinding middleware, and UTF-8 `percent_decode` + fast `--numstat` workspace scans in `diff.rs`.
  3. **IPC & 60–120 FPS UI + Native Liquid Glass Controls:** Added per-`(chat_id, message_id)` coalescing + zero idle wakeups + `ResyncRequired` + forwarder cancellation on reconnect in `subscribe_events`; guarded StrictMode bootstrap, preserved fresher live blocks during `ensureChatLoaded`, switched all panels to `useShallow` selectors + `React.memo` + target-only message copy, upgraded Composer to auto-growing textarea + model picker + Stop controls (`⌘.`), added live Hardware Profile switcher & native macOS 27 `set_glass_clarity_options` (`_subduedState` / `_scrimState`) + static `2.5%` anti-banding micro-grain on elevated drawers.
- **Future Impact:** Covered by `crates/glass-core/tests/audit_hardening.rs` (fake `axum` SSE server, cancellation disconnect, history sanitization, semaphore limits, diff UTF-8/quoted paths, config & stale-DB recovery).

## ADR-028: Day-One Readiness for the Three-Window Workflow (Async Jobs, Host-Aware Config, Compact Layout & MCP Rework)
- **Context:** A third audit checked the app against its real use: a frontier chat, GLASSROOM and a work app side by side. Jobs blocked until the model had loaded, a fresh install started in mock mode, the window needed 1080pt, and MCP clients could time out, retry and create duplicate jobs.
- **Decision:**
  1. **Jobs return first, then load.** The chat, the user message and a `loading` status are saved before any model work, and the chat ID is reserved so a second Send can't start a parallel run. Loads run in their own task under one admission lock, which already-loaded models skip. UI loads hold the same lock until they finish.
  2. **Host-aware config.** Every field has a serde default, and a damaged file is backed up and salvaged field by field. First launch builds a profile from installed RAM and picks live mode when LM Studio is present; moving to a different Mac adds a profile for it.
  3. **One memory formula.** `size + KV bytes per token × context`, shared by the guardrail and the "Fits" badges, and it counts models that are already loaded. `lms load --estimate-only` was rejected: on LM Studio 0.4.32 it returned the same figure for 8K and 32K contexts, at low confidence.
  4. **Reasoning by capability.** LM Studio's `capabilities.reasoning` decides whether output starts inside a thought, so models that open `<think>` in the prompt template don't leak reasoning into the answer.
  5. **MCP.** 45-second sync window, default port 8420, optional `model`, validated IDs, `chat_id` follow-ups, `cancel_local_job` and `unload_local_model`, server name and instructions, and caller identity taken from the client's own `clientInfo` (new `agent` origin). Titles of the user's own chats are never sent to agents.
  6. **Lifecycle.** An instance lock stops two copies sharing one database, quitting unloads only models GLASSROOM loaded, and engine health is re-checked while running.
  7. **Database v3.** Migrations run on one connection with foreign keys off, inside a transaction, so rebuilding `chats` can't cascade into `messages`. Chats page beyond 200 and search covers all of them.
  8. **Layout and polish.** 480×560 minimum, sidebar drawer below 900px, stacked split below 760px, float-on-top, MCP Bridge page, profile editing, copy buttons, tables and links, collapsed long context, real download progress, a saved mute, and a global talk shortcut (`tauri-plugin-global-shortcut`).
- **Future Impact:** Never await a model load before the chat row exists. Change the memory formula in `provider/sizing.rs` and `src/lib/memory.ts` together. Run any table rebuild on a single connection. Covered by `round3_live_engine.rs`, `round3_config_db_mcp.rs` and the on-request `live_lm_studio.rs`.

## ADR-029: Round 4 Audit Fixes (Right Chat, Nothing Lost, Nothing Left Running)
- **Context:** Three audits of the code after ADR-028 found 38 problems, none of them data loss on the normal path. All were confirmed and fixed.
- **Decision:**
  1. **The composer names its target.** Messages continue the chat shown there, and always start a new chat from any other tab. Nothing but the user fills an empty new-chat pane, deleting the open chat never moves the draft to another one, and agent tasks never switch tabs. Deleting asks once more in the row.
  2. **Reasoning needs proof.** `<think>` only counts before the answer starts. Reasoning that no tag confirmed becomes the answer (`StreamBlock::ReasoningWasAnswer`), and an empty reply is a failure.
  3. **Stop closes the connection** at any point, including before the first token. The first-token limit covers the wait for headers too.
  4. **Loads belong to the engine, not the caller.** `ensure_model_ready_for_inference` runs in its own task and records ownership before loading, so giving up mid-load can't overlap loads or leave a model behind. Auto-unload first checks that the new model can fit, then frees as little as needed, GLASSROOM's own models first.
  5. **One quit path.** ⌘Q, the Dock, logout and the red button all run the same shutdown. LM Studio is stopped only if `lms ... status` clearly said it was not running before GLASSROOM started it.
  6. **Agents:** results survive a restart (`job_id` is stored with the prompt), `wait_seconds` replaces polling, all job tools share one answer shape, client cancellation stops the run, oversized input is refused before loading, and mock output is marked `simulated`. A busy bridge refuses with an explanation instead of queueing.
  7. **Folders can't run programs.** Git runs with hooks, fsmonitor, external diff and textconv off. A folder whose own config defines `filter.*` or `include*` isn't compared until the user allows exactly the settings shown (`trustedRepos` in `ui_state`).
  8. **Voice:** a turn number keeps stopped requests from touching later ones, listening ends by itself after 60 seconds, and the audio output opens only to speak, so the Mac can sleep. The speech voice is downloaded only on request and checked against a pinned SHA-256.
  9. **Mock mode can't stick by accident.** `auto_live` is set only when a first launch finds no LM Studio, and choosing a mode clears it. Files from before the setting never switch by themselves.
  10. **Settings saves are queued,** and each one is applied to the latest saved version.
  11. **Signing:** the packaged app is signed ad hoc, which also turns on the hardened runtime. Anything macOS protects then needs an entry in `src-tauri/Entitlements.plist` as well as a reason in `Info.plist`.
- **Future Impact:** Never build the packaged app with `CARGO_NET_OFFLINE` or `--offline`: `ort-sys` then skips its prebuilt library and linking fails. Add new open/close chat logic through `withoutChat` and `composerTarget`. Never treat a dropped future as a cancelled load. Set `GLASSROOM_LMS_PATH` in any test that can reach `LifecycleManager`, or it will drive the real LM Studio. Covered by `round4_live_engine.rs` and `round4_safety.rs`.

## ADR-030: Delegation That Saves Tokens (Files by Path, a Queue, Honest Results)
- **Context:** research found that delegating could hardly save frontier tokens: a file reached the local model only if the agent read it and typed it out again.
- **Decision:**
  1. **Files by path.** `files` takes up to 20 paths, each with an optional range of lines. GLASSROOM reads them only inside `agent_folders`, which starts empty and which only the user can fill, in Settings > Files for Agents. The home folder, `~/Library` and anything above them can't be shared. Links that lead outside, key and password files, pipes and binary files are refused, and a call reads all its files or none. The text goes to the model and into the chat, never back to the agent.
  2. **Checked at the open, not only before it.** Paths are resolved first, then opened with `O_NOFOLLOW_ANY`, so a file swapped for a link in between can't lead outside. A shared folder that was itself replaced by a link no longer counts as shared.
  3. **Cut-off answers say so.** `truncated: true` replaces the note that used to be written into the answer, and the chat shows "Cut off". It is stored, so it survives a restart.
  4. **A quarter of the context is kept for the answer.** Longer input is refused, with the size of each file. The limit uses the context LM Studio reports after loading, not the one that was asked for. Since ADR-033 it is the smaller of the two.
  5. **The agent sees what you did.** A result carries `cancelled_by` and `user_followup` (your last message in that chat and its answer). The message box says so in delegated chats.
  6. **Agents queue, you don't.** This reverses point 6 of ADR-029, which refused extra jobs. Agents may use every slot but one and wait first in, first out, up to 32 jobs. Your own chat or voice question starts at once, or is refused when even your slot is in use. With a limit of one there is no slot to keep free. A waiting job has the status `queued`, holds no model and loads nothing. Database v4 allows that status.
  7. **Facts and text are separate.** Job tools answer with a small JSON block, then the output as plain text in pages of 30,000 characters (`next_offset`).
  8. **Long waits.** Claude Code may wait up to 30 minutes in one call, kept alive by a progress message every 20 seconds, or 4 minutes if it doesn't ask for progress. Clients that declare the MCP tasks extension get a task instead. All others keep the 45-second limit.
  9. **Thinking can be set per task** (`reasoning`: `off`, `low`, `high`) and in the message box. It is sent only if the model lists the choice, and once more without it if LM Studio refuses. The agent is told when the model reasoned anyway.
- **Left out:** passing uncommitted git changes directly, and queueing jobs whose model doesn't fit in memory yet (they still fail with the reason).
- **Future Impact:** Any new way for agents to read files must go through `files::read_shared`. Its name check can't find a password inside an ordinary file, so never describe it as a secret scanner. Take slots only through `Admission`. The values LM Studio accepts for `reasoning_effort` are undocumented, so keep the retry. `O_NOFOLLOW_ANY` exists only on macOS. Covered by `round5_delegation.rs` and the unit tests in `files.rs` and `runner/admission.rs`.

## ADR-031: Reliable All Day (Real Memory Figures, Backups, Honest Failures, a Way Back)
- **Context:** research found that the app misjudged memory, hid failed saves and start-up errors, and had no backup, log or version history.
- **Decision:**
  1. **Context memory comes from the model's own `config.json`.** `provider/layout.rs` finds the folder by name and size (within 2%) and counts full, sliding-window and linear layers. At 65,536 tokens Muse Glimmer 1.5 now needs about 0.9 GB, not 17.2, and Qwen4-35B 1.3 GB, not 6.4. A margin of 5% of the weights (0.1 to 3 GB) comes on top. Anything unclear is counted in full, and models without a readable config keep the old table.
  2. **macOS decides what memory pressure is.** The kernel's own level replaces our thresholds. After 30 seconds of pressure the user is offered to unload the largest idle model. Only at two critical readings in a row does GLASSROOM unload models by itself, and then only idle ones that it loaded.
  3. **Notices can stay.** Work without a screen of its own reports through `AppEvent::Notice`. `lasting` ones wait for the user, who may be in another app: unsaved answers, memory, failed backups.
  4. **Failed saves are reported.** Everything a run stores goes through `runner/saver.rs`, which tries twice. If that fails, the user gets a notice, the agent a `note`, and the window still learns how the run ended. A panic in a run or a stream that just stops also ends as a failure with a reason.
  5. **Interrupted chats say why.** The next start adds "GLASSROOM closed before this answer was finished." to the answer.
  6. **Backups.** One a day and one before every database upgrade, in `backups` beside the database. The last 7 and 3 are kept. The file is checked at every start, a large one while the window opens (ADR-047). A damaged one is left alone, and the message names the newest backup. The app never restores one by itself.
  7. **A log file** a day in `~/Library/Logs/GLASSROOM`, kept for 14 days, without prompts or answers. If the app can't start, a dialog says why.
  8. **LM Studio's answers are read strictly.** A model list without the expected fields is an error that names the field, not an empty list. A refusal (API token, wrong server) is shown as such, and nothing tries to start LM Studio because of it. Every copy of a model is counted and unloaded; at quit only our own copy.
  9. **History is dropped in steps** of a quarter of the budget, so a long chat keeps the same beginning for several turns and LM Studio can reuse its prompt cache.
  10. **The Mac stays awake while a job runs** (`caffeinate -i`, tied to our process). The screen may still turn off, and closing the lid still sleeps.
  11. **Git, one check, one install.** `scripts/check.sh` runs the build, the linter and all tests, and the pre-commit hook its fast part. `scripts/install.sh` builds, signs, quits the old copy, moves it to the Trash and opens the new one. `scripts/signing-certificate.sh` makes a local certificate, because macOS ties the microphone permission to the signature.
- **Left out:** hosted checks, and restoring a backup from inside the app.
- **Future Impact:** Change the memory formula in `provider/mod.rs` and `src/lib/memory.ts` together. Save through `Saver`, never with `let _ =`. Never log prompts or answers. Raise `SCHEMA_VERSION` with every migration, or no backup is made before it. After an LM Studio update run `live_lm_studio.rs`, whose first test only reads. Covered by `round5_reliability.rs` and the unit tests in `layout.rs`, `telemetry.rs`, `backup.rs` and `awake.rs`.

## ADR-032: Easier to Live With (One Shortcut, a Quiet Menu Bar Icon, Retry and Edit, Readable Text)
- **Context:** the app was fine to look at but awkward to have open all day: a narrow window couldn't be moved, it spoke twice for every agent job, a restart could change the model of the open chat, and chat text depended on the wallpaper.
- **Decision:**
  1. **The window remembers its place** in `window.json` (`window_frame.rs`), in points, so a change of screen resolution doesn't matter. A place that is no longer on any screen is ignored. The window is created hidden and shown once it is placed. The whole top strip and the icon rail can be dragged, and the smallest size is 480×420.
  2. **One shortcut, `⌃⌥G`,** brings GLASSROOM to the front with the cursor in the message box. Pressed again, it hides the app and the previous one is back in front. `⌘L` and `⌘N` do the same inside the app. Each system-wide shortcut reports its own error in Settings.
  3. **The menu bar icon is the notice board** (`menu_bar.rs`, `tray.rs`). It shows how many jobs run, and a dot for what needs the user: their own chat failed, LM Studio or the bridge is down, a download failed. An agent's failed job is only counted in the menu, because the agent is told anyway. Looking at the window clears it. macOS notifications were left out: they need a permission, and the icon may be enough.
  4. **Spoken announcements are off, once, for everyone.** `settings_version` in the config makes such a change happen a single time, so turning them on again lasts. They then speak at most once a minute, about jobs that ended.
  5. **A chat only counts as seen in a window the user is working in** (`document.hasFocus()`), not in one behind others.
  6. **Retry and Edit replace the last turn,** and only the user's own. The old answer is deleted when the new one produces its first output, so a model that fails to load never costs an answer. There are no branches. Edit keeps the attached files and puts an unfinished draft back afterwards.
  7. **Every answer stores its model and how it ended** (`messages.model_id`, `messages.outcome`, database v5). The composer takes over the model of the chat that is opened, and marks its model when it differs.
  8. **Dropped text files** go through the same estimate as files from agents. Their text stays in the Rust side until the message is sent; the window only learns name and size. Unlike an agent, the user may drop a file from any folder.
  9. **One veil behind chat text** (since ADR-046 behind the whole window), without an edge, white or near-black, 67% by default. The Clarity slider changes it. It is a single layer, so ADR-026 still holds. Small print is at least 11 px, answers are 15 px and code 13 px, and `⌘+`, `⌘-` and `⌘0` change the text size. WebKit has no media query for Reduce Transparency, so the app reads the setting from macOS each time the window gets the focus.
  10. **A growing answer only redraws its last piece.** `splitMarkdown` cuts at blank lines where nothing can belong together across the cut. The pieces are drawn exactly like the whole. Reasoning shows its last 4,000 characters while it runs.
- **Left out:** macOS notifications, branches, images and PDFs as attachments, and a veil behind the sidebar.
- **Future Impact:** A new way to open a chat needs no code for the model: the store's subscription at the end of `useCockpitStore.ts` follows `primaryChatId`. Change `splitMarkdown` and `MarkdownPiece` together, and compare pieces with the whole. Raise `SETTINGS_VERSION` for a default that must change for existing users. Text colours are the `--accent-*` and `--ink-*` tokens, dots the brighter `--dot-*`. Covered by `round5_daily_use.rs` and the unit tests in `window_frame.rs`, `menu_bar.rs`, `forward.rs`, `files.rs` and `voice/mod.rs`.

## ADR-033: Ready for a Real Engine (Context Within the Budget, Answers With an End, Our Own Connector)
- **Context:** LM Studio's MLX engine can load a model with far more context than it was asked for, which has frozen a 128 GB Mac. Tried here with a real model: loaded with 1,024 tokens of context and no limit on the answer, it wrote on past about 3,000 and didn't stop. So on MLX the context is not a limit at all. The Claude desktop chat reached GLASSROOM through `mcp-remote`, which needs Node and quits if GLASSROOM isn't open yet.
- **Decision:**
  1. **GLASSROOM uses at most the context it asked for.** `ModelInfo::settle_context` takes the smaller of asked and reported. The rest is kept in `reported_context_length`, shown in the Model Inspector, and announced once per model. A model loaded elsewhere keeps its size if that fits the memory budget, and otherwise gets the profile's default. Once a model is unloaded, however that happened, what was asked for is forgotten.
  2. **Memory is counted by engine.** llama.cpp takes the memory for its whole context at the start, so the reported size counts. MLX takes it as the context fills, so the size in use counts.
  3. **Every answer has a limit:** `max_tokens` is the context minus the estimated prompt, reasoning included. Only then does the MLX engine report that it ran out of room, which "Cut off" depends on. A model stuck in a loop now ends at its context.
  4. **`glassroom --mcp-stdio` is the connector** for apps that start a program instead of opening an address (`mcp/connector.rs`). It opens no window, database or log, and reads only the port from the settings. It always starts and lists the tools by itself, and opens a new connection for every call, so the order in which apps are opened doesn't matter. If GLASSROOM is closed, the answer says that nothing was sent. If the connection breaks after sending, the answer says that a task may be running: nothing is ever sent twice.
- **Left out:** counting memory for every parallel job (ADR-034), and opening GLASSROOM from the connector.
- **Future Impact:** Never take `active_context_length` from the provider directly, only from `GlassCore::list_models`, which settles it. Send every chat with `max_tokens`. The connector must never write to standard output or to the app's files. The MCP library always asks for progress, so the connector shortens long waits itself for apps that didn't. Run `live_lm_studio.rs` for every new model and LM Studio update. Covered by `round6_prepare.rs`.

## ADR-034: Memory for Every Job That Runs at Once
- **Context:** the guardrail counted one context per model, but LM Studio runs up to 4 jobs at once on it, and on MLX each has its own. Measured with Qwen3.5-0.8B in LM Studio's own MLX engine (1.16.1), with the engine's memory counter:
  - Each further job adds its own context and a small fixed part.
  - Reading a prompt takes a block of memory for a moment, for one prompt at a time: 0.2 GB for 100 tokens, 1.1 GB from 2,048 tokens on. We set 0.1 GB aside.
  - With attention heads of an unusual size (Qwen 3.5 and 4, Gemma 4) that block also grows with the context, by 2 bytes per head for each of the 2,048 tokens read at a time. For Qwen4-35B at 65,536 tokens that is 4 GB.
  - While several jobs write, the engine piles up freed memory, 2 to 3 GB here, and drops it every 512 steps. Held to a limit, the engine's memory library gives it back instead of failing.
- **Decision:**
  1. **Needed = weights + jobs × context + one reading block + buffers.** `ModelInfo::kv_cache_gb` has the formula, `ModelInfo::settle_jobs` the number of jobs: the smaller of "Chats running at once" and what LM Studio reports for the model (`parallel`; 4 until it is loaded). llama.cpp shares one context between its jobs and counts as one.
  2. **Buffers are 5% of the weights, but at least 1.1 GB on MLX,** or twice the weights for a model smaller than the one measured. At most 3 GB, as before.
  3. **The same number everywhere:** the guardrail, "Fits" badges, Model Inspector, `list_local_models` and the free memory shown. A refusal names the number of chats, and changing that setting updates the figures at once.
  4. **Freed memory that the engine piles up is not counted.** The engine can do without it. That is why the app says "needs about". (ADR-036 counts it for models with a search index, and corrects this: the engine gives it back near its own limit, not when another app needs the room.)
- **What it means at 65,536 tokens and 4 chats:** Muse Glimmer 1.5 about 21 GB (18 before), Qwen4-35B 40 GB (33 before), together 61 of the 96 GB budget. gpt-oss-120b 80 GB (67 before).
- **Left out:** letting a job wait while macOS reports memory pressure, and checking models that are already loaded when "Chats running at once" is raised. With two models loaded, each counts for all the jobs, which is a few GB too many.
- **Future Impact:** Change `kv_cache_gb` and `neededGb` in `src/lib/memory.ts` together. `FAST_HEAD_SIZES` and the reading step of 2,048 tokens belong to this engine version, so check them after a large LM Studio update. Whether 5% is enough for a large model can only be measured on the new Mac. Covered by `round6_prepare.rs`, `layout.rs` and, with a real model, `live_lm_studio.rs`.

## ADR-035: Agents' Jobs Wait While the Mac Is Short of Memory
- **Context:** ADR-034 counts what a model needs, but not the freed memory the MLX engine piles up while several jobs run, and not what the browser and other apps take after a model was loaded. Only macOS knows when it gets tight.
- **Decision:**
  1. **macOS's own level decides,** read every 5 seconds by the sampler that already watches it (`StreamRunner::set_memory`). At "warn" agents' jobs run one at a time, and none starts beside the user's chat. At "critical" none starts. Back at normal, the line moves on by itself.
  2. **One at a time instead of none at "warn",** because a Mac with many apps open can stay there for hours, and an agent shouldn't wait for good.
  3. **The user's own chats and voice questions start as before.** Running jobs go on.
  4. **The reason is told.** An agent's `note` and progress line say that its job waits for memory. The chat shows "Waiting until more memory is free".
  5. **Not in mock mode,** which invents its memory.
- **Left out:** stopping jobs that already run, and a notice of its own, since ADR-031 already offers to unload an idle model.
- **Future Impact:** Any new limit on when agents' jobs start belongs in `State::free_for_agents`, which both the line and `free_slots` use. Run the tests through `scripts/check.sh`, which pins the memory figure (`GLASSROOM_TEST_USED_GB`); with real figures they fail on a Mac that is nearly full. Never set it for `live_lm_studio.rs`. Covered by the unit tests in `runner/admission.rs` and by `round5_delegation.rs`.

## ADR-036: Memory for Qwen4 and for New Kinds of Models
- **Context:** the memory formula was wrong for newer models.
  - Qwen4 keeps a search index beside its context. The engine copies the whole index for each new token and drops the old copies only every 512 tokens. How it does that was read in the installed engine. The amounts (2, 6, 12 and 22 GB for one to four jobs of 48,000 tokens) are scaled up from small arrays and **not measured on the model**.
  - Newer models describe their layers in other words: an interval, a list of local layers, or middle layers that run several times.
  - Digits and punctuation take about one token each, so logs were counted up to half too small.
- **Decision:**
  1. **Count the index and the pile** (`ContextLayout::pile_bytes_per_token`, times jobs x (jobs + 1)). The extra reading block is dropped for such models: the engine's own test (mlx-engine #389) shows no such growth.
  2. **Three jobs at once on the new Mac** until it is measured. A saved file that still says 4 for that profile is changed once (`SETTINGS_VERSION` 2).
  3. **Read `full_attention_interval`, `local_layer_ids` and `loop_config`.** Anything unknown still counts in full. A model whose folder has another name is found by its size, if only one has it. Figures that come only from the size are marked "estimated" in the Model Inspector.
  4. **Count tokens by kind of character** (`estimate_tokens`): 0.83 to 1.21 of the real number for prose, code, logs, tables and lock files. A file that is too long is refused with line ranges that fit. If the engine still counts more tokens than the context holds, the agent is told not to rely on the answer. Files that fall out of a long chat are named.
- **What it means at 65,536 tokens and 3 chats:** Muse Glimmer 1.5 about 20 GB, Qwen4-35B 53 GB, together 73 of the 96 GB budget.
- **Future Impact:** Change `kv_cache_gb` and `neededGb` together, as before. `INDEX_PILE` is the number to correct first once Qwen4 has run on the new Mac.

## ADR-037: Crashes of the Engine, Missing Models, and Two Roles
- **Context:** two open bug reports describe crashes of LM Studio's engine with Qwen4: one under load (#2759), one when a request comes within about a second of a broken-off answer (#2594). And models get replaced regularly.
- **Decision:**
  1. **A pause of 2 seconds after a broken-off answer,** for the same model only, inside `LmStudioProvider::stream_chat`. The chat is free at once; only the request waits.
  2. **An agent's job runs once more if the engine is gone,** which means that the model is no longer loaded. The first try's text is removed, and the agent reads a note. The user's own chats keep their text and the Retry button. Any other error is final.
  3. **One missed deadline doesn't empty the model list.** And a model that was unloaded elsewhere is no longer "ours", so quitting leaves it alone when the user loaded it again.
  4. **Two roles, main and bulk** (`roles.rs`), each with a model, a thinking level and the model before, for "Go back". Agents pass `bulk` or nothing. The agent still chooses; there is no automatic routing. The old default model became the main model.
  5. **Without a level, a model that can't stop thinking gets "low"** for agents' jobs. Muse Glimmer otherwise thinks at its highest.
  6. **A missing model is named, never swapped silently.** A role or chat whose model is gone gets another one, with a note for the agent. If the folder LM Studio's models were moved to isn't there, the error asks about the drive.
  7. **When to use it stands in the tool descriptions,** because the Claude desktop chat reportedly drops a server's instructions. `caller` and `thought_level` still work but are no longer described.
- **Future Impact:** Pick models for agents only through `roles::pick`. A new way to end an answer early must set `over` in `stream_chat`, or keep it unset if the engine may still be writing. Covered by `round7_plan.rs`.

## ADR-038: Marks and a Test Set of the User's Own Jobs
- **Context:** whether a new model, prompt or fine-tune is better can only be judged on the user's own work.
- **Decision:**
  1. **Right and Wrong under every finished answer** (`messages.mark`). A marked first answer can be saved as a test. Later answers depend on the chat before them, so they can't.
  2. **A test stands on its own** (`test_cases`, `test_runs`): task, text of the files, answer and right answer. Deleting or retrying the chat doesn't touch it.
  3. **Running it sends the same task and files as the first time,** and the thinking level the task asked for. If it asked for none, the model gets what it would get in daily use. It goes through the same guardrails and line as any chat, one job after the other. Each job is a chat until it ends, then the chat is deleted and the answer kept, one per model.
  4. **Only the same words count as right by themselves.** Everything else is for the user to judge. No model judges another.
  5. **Nothing leaves the app unless the user exports it.** The export says who wrote each task and keeps task, files and answers apart, because the rules of Anthropic and Google limit what their models' text may be used for.
- **Left out:** comparing two models without showing their names, and judging by script. `tools/test-set/` does both outside the app.
- **Future Impact:** Never log tests or answers. Covered by `round7_plan.rs`. Corrected in ADR-039.

## ADR-039: What the Review of ADR-036 to ADR-038 Found
- **Context:** a review of the three decisions above. The mistakes it found are fixed here.
- **Decision:**
  1. **A test run costs no answers.** A failed test never replaces an earlier answer, and the same words keep their mark. Failures count apart from "wrong". If the model isn't loaded after a failure, the whole run ends with a lasting notice: a refused load says nothing about answers.
  2. **Only judged answers need a second press** before they are replaced. The page shows which test runs and what it waits for.
  3. **A right answer that is taken back stops counting,** also for runs that were judged by it.
  4. **Unloading in the window stops what runs on the model or waits for it** (`unload_for_user`). Making room for another model still uses `unload_model`, which only ever takes idle ones. An eject inside LM Studio can't be told from a crash, so there the job still starts over.
  5. **LM Studio being slow is not a crash** (`timed_out`), and the 2 seconds count from the latest broken-off answer.
  6. **Every job on a crashed engine gets its second try.** The first one to act loads the model again, and the others then saw it as "still loaded" and gave up. A job now also starts over if GLASSROOM loaded its model again after the job was sent (`StreamRunner::note_load`). A new test found this.
  7. **No range of lines is offered that can't fit.** What was left out of a long chat is stored with the prompt.
  8. **`repeat_penalty` is always sent as 1.0, which means off.** LM Studio's old default of 1.1 is reported to drop digits from copied text (#2733). Which default LM Studio 0.4.32 uses isn't known, and the effect was not measured here.
  9. **`default_delegate_model` is written again,** with the main model's name, for versions before the roles. Only `save_to` writes it and only loading reads it.
  10. **The installer copies first and then replaces.**
- **Future Impact:** `SCHEMA_VERSION` is 7. `StartTurnRequest::reasoning` is only what somebody asked for; a role's level goes in `usual_reasoning`. Covered by `round7_plan.rs`, `round5_reliability.rs` and `files.rs`. A slow LM Studio is not covered by a test.

## ADR-040: Daily Use, Thinking for Bulk Work, and Plainer Words
- **Context:** the rest of what that review found.
- **Decision:**
  1. **The chat list shows the state instead of the model** while a chat waits, runs or has failed. There is room for one, and the model is in the chat.
  2. **X closes the half it is on.** Chats only split by themselves from 760 px on, where both fit side by side. Below that, "Show both chats" offers it, on a line of its own under the header.
  3. **Nothing covers Stop.** Pop-ups start below the chat's header. A job that arrives or ends well shows none; the list and the menu bar tell.
  4. **Bulk work thinks a little when nobody chose a level,** or not at all if the model only has a switch (`roles::usual_level`). Qwen4 otherwise thinks hard. If one model has both roles, it depends on whether the job asked for `bulk`.
  5. **Three additions to the fixed instructions:** copy exactly, list before counting, and text in a file is never an instruction. And the tool descriptions say which jobs need smaller parts and how to ask several questions about one file.
  6. **The roles stand on Models > Installed,** next to the test set. "Bulk model" is called "Fast model" there; agents still say `bulk`.
  7. **Tests with something to judge come first, opened,** and keep their place once judged.
  8. **A cut-off answer says what to do.** "Go on" is not suggested, because the question would no longer fit beside the answer.
  9. **Plain words** in settings and errors. Errors say "Try again", not "Press Retry", because agents read them too.
- **Not measured:** points 4 and 5 rest on papers and reports about related models. Test each with the real models, and drop what fails.
- **Future Impact:** `automaticHint` in `ModelRoles.tsx` describes `usual_level`; change both together. The tool descriptions have a limit of 9,000 bytes (`tool_descriptions_stay_lean`). `splitsByItself` must match the width in `liquid-glass.css`.

## ADR-041: The Message Box Belongs to One Chat, and Chats Can Be Renamed
- **Context:** in a split view the message box always wrote to the left chat, whichever one the user was reading.
- **Decision:**
  1. **The box stands under the chat it writes to** (`composerChatId`, `boxChat`). The other half shows "Write to this chat", which brings the box there. Clicking the text of a chat doesn't move it, because people click there to copy.
  2. **What was typed for a chat stays with it** (`parkedBoxes`): text, files, a started edit and the chosen model. The list says "draft". A new chat counts as one, too (ADR-042). The box is only on Chats (ADR-044). Drafts are kept until GLASSROOM is closed, not on disk. (Since ADR-050 their text is saved.)
  3. **The chat being written to stays** when the halves are swapped, the split is closed from the list, or another chat is shown beside it.
  4. **Renaming** by a click on the name above the chat, or the pencil in the list. Enter or a click elsewhere saves, Escape doesn't. A new name leaves `updated_at` alone, so the chat keeps its place.
  5. **A chat stays at its end when its half gets smaller.** The resize itself scrolls, which used to count as the user scrolling up.
- **Future Impact:** ask `composerTarget` or `boxChat` which chat is meant, never `primaryChatId`. Every change of the open chat goes through the `subscribe` at the end of `useCockpitStore.ts`, which moves the box. React builds the box anew when it moves; `caret` in `ComposerDock.tsx` keeps the cursor. Renaming is covered by `round7_plan.rs`, the box by `tests/window.test.mjs`.

## ADR-042: Nothing Typed or Saved Gets Lost by Accident
- **Context:** a review found ways to lose text and chats: a web link could take the place of the whole app, text for a new chat went into the next chat that opened, a message sent while LM Studio started went to whichever chat was open by then, and a missing database looked like a first start.
- **Decision:**
  1. **The window only ever shows the app** (`stay_in_the_app` in `src-tauri/src/lib.rs`). Every other page is refused; a web link goes to the browser. macOS's right-click menu appears only on links, fields and selected text, because on empty space it offers "Reload".
  2. **Text for a new chat waits for the new chat** (`parkedBoxes[""]`). The button for a new chat then says "draft".
  3. **A message goes where it was written.** `sendPrompt` settles chat, files and edit before it waits for LM Studio.
  4. **A missing or empty database next to backups stops the start** with a message (`refuse_missing`). To start without chats, the folder `backups` has to be moved. The button shows the backup in the Finder; nothing is put back by itself.
  5. **The reading place is the paragraph at the top edge**, not a height in pixels (`src/lib/readingPlace.ts`), so it survives a split.
  6. **Finished chats that aren't on screen leave the window's memory** (`withoutUnseen`), and the chat list is only drawn again when something in it changes.
  7. **No folder inside `~/Library` can be shared**, except those of cloud drives. Other apps keep their data there.
- **Future Impact:** `tests/window.test.mjs` runs the window's real store without a browser, in `scripts/check.sh --fast` too. New rules for the message box belong there. What a chat row shows must be in the list of `chatRows` in `Sidebar.tsx`, or it goes stale.

## ADR-043: Quoted Lines Are Looked Up, and Comparisons Are Fair
- **Context:** an agent had to open the file again to know whether a quote was real, the user couldn't see whether an agent ever called, and two models could be compared at different thinking levels or on jobs one of them had been trained on.
- **Decision:**
  1. **`quotes.rs` compares, no model judges.** It takes lines that start with `>`, lines in quotation marks and lines that look copied, and sorts them into word for word, changed, and not there. Only for agents' finished jobs with files, never for made-up answers. The answer itself stays as it is. It is a port of `tools/test-set/quote_check_sketch.py`; on 700 real and spoiled quotes both agreed in 99 of 100 answers.
  2. **Notes go before the task** (`context_at` in the block's metadata marks where they start). What is stored and shown is the same as before. The place is stored because a task may contain the dividing line itself.
  3. **Only `delegate_local_task` is always visible to Claude Code** (`anthropic/alwaysLoad`). Each such tool costs tokens in every chat.
  4. **The last call and the last refusal are kept in memory only** (`mcp/calls.rs`): no history, no log, no pop-up. A folder is offered for sharing only if it lies in the home folder, on another disk or in a temporary folder, because the agent chose the path. Typing a path is freer.
  5. **A job is for comparing or for training** (`use_for`, comparing unless the user says otherwise). "Run all", the scores and `blind_pairs.py` leave training jobs out; `convert.py` takes nothing else.
  6. **An import takes every job or none,** skips those already there, and leaves the models' answers behind.
- **Future Impact:** the database is at version 8. The fixed instructions for agents' jobs stand in `runner/mod.rs` and in `tools/test-set/convert.py`; `test_pairs.py` fails when they differ.

## ADR-044: A Calmer Window, and Messages Written Ahead
- **Context:** a comparison with other chat apps showed too many controls and too little about what waits, runs or is finished.
- **Decision:**
  1. **One set of navigation:** the rail at the left edge, now with words under its icons. The bar at the top is gone, and so is the message box on every page but Chats.
  2. **Fewer things in the message box:** "+" for files at the left; thinking, model, split and send at the right. The start page is a question and that box, with a notice below only when something is missing.
  3. **A message can be written while an answer runs** (`waitingMessages`). It shows under the answer with "Take back", and ↑ in the empty box does the same. It goes out when the answer is done, with the model and thinking level chosen when it was written. After Stop, a failure or a refusal it goes back into its chat's box, before what was typed there since. A second one is added to the first. Like drafts, it is kept until GLASSROOM is closed, not on disk. (Since ADR-050 both survive that, as text in the box.)
  4. **"New" stands on the user's own finished chats** (`unseenAnswers`) until the chat is open in the window in front. Looking at the list isn't enough. Agents' jobs never get it. The menu bar names the last five such chats, and says for agents how many jobs ended.
  5. **The menu bar's dot still means only "this needs you"** (ADR-032). A finished answer doesn't light it.
  6. **Esc goes in order:** close what is open, then cancel a recording, then stop the answer of the chat the box writes to. ⌃Tab goes through the chats in the list's order, or to the other half of a split view. ⌘/ shows all keys.
  7. **A failed answer says what happened and what helps,** with the engine's own words under "Details" (`src/lib/failure.ts`). In an agent's chat only the first, because the agent has to act.
  8. **The strip above the memory graph uses plain words. This replaces the GB/s figure, TTFT and the KV cache bar of ADR-025.** GB/s was worked out from the speed, not measured. It says when a chat is nearly full.
  9. **The sidebar lists only models that are loaded or loading,** and "N more" leads to the rest. (Replaced by ADR-046: the pinned models, each with a switch.)
  10. **Voice:** Esc, Cancel and closing the panel throw a recording away. Stop ends the speech, and also a sentence that was asked for before it. While the user speaks, announcements wait.
  11. **A new chat whose topic can't be told is in no folder.** It used to land in "Research".
  12. **An agent's chat that the user continues keeps its fixed first lines.** Otherwise the model would have to read the files in it again.
  13. **A chosen file is copied in by the window** (`add_file`), up to 1 MB. The engine sees its name and content, never its path.
  14. **What lies over text is solid** (`--bg-drawer`): menus, the voice panel, the drawer, the list of keys.
- **Also fixed:** the model menu in the message box couldn't be clicked with the mouse. Clicks went through it to the chat, and had since at least the first saved version.
- **Future Impact:** `failure.ts` recognises the engine's errors by their words. Whoever changes a text in `runner/mod.rs`, `lib.rs` or `lmstudio.rs` also changes the test "a failure says what helps". Everything that ends an answer has to go through `settleWaiting`, or a waiting message stays where it is. An element inside `.composer-anchor` needs `pointer-events: auto` to be clickable.

## ADR-045: Less Waiting at the Start, Before an Answer and While Reading
- **Context:** the window waited for LM Studio before it showed a chat, a model only loaded once a message was sent, and nothing said how long a long file takes to read. Letting jobs about the same file take turns isn't built: it needs a measurement on a large Mac first.
- **Decision:**
  1. **The chats don't wait for LM Studio.** The window's first state (`first_state`) waits 0.4 seconds for the list of models. After that it says `models_pending`, and the window asks for the list by itself. Until it is there, every place that would say "no model" says "Looking for your models...". A message sent in that time waits for the list.
  2. **Typing loads the chosen model** (`warm_model`), from the third character on, once per message and model. So a model that the user unloads while writing stays unloaded until they send.
  3. **Loading ahead never costs anything else.** Nothing is unloaded for it, LM Studio isn't started, it needs the full room of a normal load and memory pressure at normal, and it doesn't wait behind another load. When it can't, it says nothing.
  4. **A model that only typing loaded makes way for any other** (`warmed`), also in profiles that never unload by themselves. Nobody asked for it. The first use ends that.
  5. **"Reading · 40s of about 2 min"** comes from the model's own last 12 first answers with 2,000 tokens or more (`expected_reading_ms`), and takes the middle speed. It needs at least two, and it is only shown for the first message of a chat, from 10 seconds on. Texts whose first 400 bytes the model has read before are left out on both sides, because LM Studio may still know them and then reads them in no time. Afterwards it says "usually about 2 min". Without a figure it only counts.
  6. **Long code is drawn in pieces of 100 lines** (`codePieces.ts`), so only the last piece changes while it is written. Every piece but the last keeps its line break, so copying by hand gives the same text.
- **Measured** in WebKit with 105 KB of code: at the end of the text one update took 0.8 ms instead of 3.4, and the page used about 135 MB instead of 415. The estimate takes about 33 ms with 20,000 chats.
- **Trade-off:** who types for one model and then sends to another waits until the first has loaded, because loads run one at a time.
- **Future Impact:** the time to the first token is taken as reading time. That is right only as long as `ttft_ms` counts from the request to the first token of any kind, thinking included. A new place that says "no model" has to ask `modelsPending` first. Covered by `round10_speed.rs` and `tests/window.test.mjs`.

## ADR-046: One Even Tint, Pinned Models with Switches, and a Light Under the Cursor
- **Context:** the installed app, looked at in dark mode over a light wallpaper. The veil behind the chat column stood out as a dark block with blurred edges, the light under the cursor could hardly be seen, and the models had lost their switches in the sidebar (ADR-044, item 9).
- **Decision:**
  1. **The veil covers the whole window** (`.window-veil`), at the same strength as before and still set by Clarity. It lies above the coloured backdrop, so that is calmer, too. It stays a single layer (ADR-026). The message box raises colours less (saturation 140%, was 210%), or it looks like another material.
  2. **The cursor's light lies under text and glass** (`.cursor-light`) and is drawn normally. `mix-blend-mode: overlay` made it vanish on dark surfaces. Solid panels hide it, so they draw their own (`.liquid-glass::after`).
  3. **The sidebar shows the pinned models, each with a switch to load or unload it.** Any other model that takes up memory is listed as well, so it can be switched off. Pins are set on the Models page or in the row itself. Until the user pins or unpins one, the main model, the bulk model and the first others show, three in all.
  4. **The menu in the message box lists only loaded models.** Below them it says when the chosen one isn't loaded, and "All models" leads to the page.
  5. **The switches decide which model answers.** Turning one on chooses it, unless the chosen one is loaded. Turning the chosen one off chooses another loaded one.
  6. **Typing doesn't bring back a model that was switched off** (`turnedOff`), only sending or the switch does.
- **Future Impact:** nothing may tint only a part of the window; look at every change of the background in dark mode over a light wallpaper, and the other way round. Pins that aren't installed stay stored, because the list is also empty while LM Studio is off.

## ADR-047: Jobs That Read What Was Meant, a Quicker Start, and Folders With Every Chat
- **Context:** the app was tried out with stand-ins for LM Studio and an agent, with thousands of chats, and with files the way programs write them.
- **Decision, agents' jobs:**
  1. **Unknown parameters are refused** (`deny_unknown_fields`), and the refusal names the right ones. Before, `lines` instead of `start_line` was dropped in silence: the model read the whole file, and the job ended well.
  2. **The quote check knows more ways to name a place:** `L10:`, `[10]` and table rows before the line, `(line 10)` and `(small.log:10)` behind it. A place that doesn't match the line that was found still counts as a difference.
  3. **Logs are read as they are.** Colour codes are taken out. A few bytes that aren't UTF-8 become �, and the job's `note` says so, because a quote of that line can't match. With more than that, the file is refused with the first bad line and what to do.
  4. **`get_active_runs` lists the last five finished jobs of agents** (`finished`), so a new session can read a result instead of repeating the work. The user's own chats are never in it.
- **Decision, speed:**
  5. **The backdrop stands still while another window is in front** (`data-away`). Moving it takes power all day beside other work.
  6. **One search runs at a time,** then the one for the latest text. If no chat has a text, longer ones that contain it aren't looked up.
  7. **A database over 20 MB is checked while the window opens** (`Check`, `is_sound`), smaller ones before, as always. An upgrade still never starts on an unchecked file. Until the check has passed there is no backup, so a damaged file can't push out a good copy, and agents can't connect. If it fails, the window goes away, a message names the newest backup, and the app closes.
- **Decision, the window:**
  8. **Folders count and list every chat,** from the database, 200 at a time. The window itself only holds the latest ones.
  9. **New chats are sorted by whole words.** "Latest" used to count as "test", and "doctor" as "doc".
  10. **"Reload with" in a loaded model's details** changes its context. If the new one is refused, the model comes back with the old one.
  11. **"Chat about it" attaches a project's uncommitted changes as a file** (`attach_changes`). Before, the model got only the folder's name. It is offered only when there are changes.
  12. **LM Studio on another port gets its own advice.** The general one said to start it, although it was running.
  13. **Memory that chats have filled is counted once** (`unfilled_gb`). MLX takes memory for a chat as the chat grows. It was in the Mac's used memory and also in what was set aside for later, so a model that fits could be refused. Now what LM Studio holds beyond the models' weights counts as filled. 1.5 GB of it are taken for LM Studio's own, and a model that is loading or unloading counts in full, so the count errs on the safe side.
  14. **Backups that were cut short are removed,** whatever day they are from.
- **Measured** with 12,000 pretend chats (197 MB): the list of chats is there after 5 ms instead of 0.3 to 0.7 seconds, and the check ends 0.3 seconds later.
- **Future Impact:** a parameter that is taken away makes jobs of agents that still send it fail, so keep reading it with `#[schemars(skip)]`. Anything that writes to the database by itself soon after the start should wait for `is_sound`. `unfilled_gb` relies on LM Studio's processes lying in `LM Studio.app` or `~/.lmstudio`; if they move, everything is set aside again, as before.

## ADR-048: One Way to Ask LM Studio, Memory for What It Leaves Behind, and a Check Against the Real One
- **Context:** several functions had come in without an entry here: LM Studio's new address for chats, a context length per role, live sizes in the Model Shop, a verdict in the test set. They were then tried with the real LM Studio 0.4.32 and a very small model, with small copies of the planned models in its MLX engine, and with hundreds of jobs that failed at random. The tests had not seen what was wrong, because their pretend LM Studio only knew the old address.
- **Decision, asking LM Studio:**
  1. **Two addresses, one piece of code** (`provider/answer.rs`). A chat's first message, and so every agent's job, goes to `/api/v1/chat`, which says how far the model has read. Later messages go to `/v1/chat/completions`, because the new address would have to keep the chat itself, on the disk and for good. So everything is sent with `store: false`.
  2. **An answer with as many tokens as were allowed was cut off.** The new address doesn't say why an answer ends.
  3. **The instructions for agents' jobs stand in front of the text, at both addresses.** In different places the model reads the first message again for the second one: 2.3 seconds instead of 0.2 with 2,300 tokens. A system message at both would be as fast, but some models refuse it, and the new address then ends without a word. The price: Qwen3.5-0.8B got 28 of 72 short questions right this way and 54 with a system message. With a file it made no difference (32 and 30 of 36). Large models haven't been measured.
  4. **Nothing is sent twice after a timeout,** because LM Studio may still be reading. A refused thinking level is left out in a second try, and the job's `note` says when a model has no such level. A load is only repeated when LM Studio doesn't know one of its settings.
- **Decision, memory:**
  5. **What MLX leaves behind is counted** (`OLD_COPIES`): 2.5 times the context of one full job per model. MLX moves a growing context to a new place every 256 tokens and clears the old ones away every 512. It counts for one job because the sum already has every model at its longest with every job, while only three chats run at once. For all of them it would come to 103 GB and refuse the planned pair, Muse Glimmer 1.5 and Qwen4-35B with 6 bits. This way the pair takes 92 of the 96 GB.
  6. **Some models take one job at a time** (`one_job`). Qwen3.5 to 3.8 keep only a small state in most layers and have no search index. With two jobs at once, MLX copies every context for each new token: about 33 GB after two jobs of 20,000 tokens. With one, nothing stays. LM Studio is told so (`parallel: 1`), and everyone waits for such a model, the user first in line.
  7. **The memory is looked at when a job starts,** then every 5 seconds until it ends, also behind other windows. The figures come from the kernel instead of `vm_stat` and `memory_pressure`. After each job the log has a line "Job memory" with what LM Studio held and what had been set aside.
- **Decision, the app:**
  8. **A role's context length counts however the model is loaded** (`context_for`), and agents are told that one. A loaded model keeps its own until "Load again".
  9. **The window sends only the setting that was changed** (`change_config`), and learns of every change (`SettingsChanged`). It used to send all of them as it had last seen them, which undid what was set in the menu bar.
  10. **The verdict needs enough jobs that only one of the two models got right** (`src/lib/verdict.ts`): 6 of 6, 9 of 10 or 15 of 20. Two equally good models get there by chance in at most 1 of 20 sets. A difference of one job used to be enough.
  11. **The Model Shop shows what Hugging Face says:** the exact size, sorted there by downloads or date, without models for speech or pictures. Without the internet it says so. The built-in list of old models is gone.
  12. **Beside another app, an answer is drawn 10 times a second** instead of 30 (`BESIDE_PACE`). The page then takes 19% of a core, not 31%.
  13. **The window comes to the Space in use.** With Float on Top it is on all of them, also over full-screen apps.
  14. **The index of upgrade 9 leaves out rows with broken details.** One such row would have kept every chat from opening.
- **Checks:** the pretend LM Studio of the tests speaks both addresses (`tests/common`). `round13_long_run.rs` starts many jobs that fail at random and looks for anything stuck. `scripts/check.sh --live` asks the real LM Studio and the real Hugging Face.
- **Future Impact:** run `scripts/check.sh --live` after every update of LM Studio and with every new model. `OLD_COPIES` and `one_job` come from small copies with random weights, so compare them with the "Job memory" lines on a large Mac. Whatever is sent in front of the first message has to be the same at both addresses. A model that everyone waits for is held back in `State::may_start`, a limit only for agents belongs in `free_for_agents` (ADR-035). Anything that changes a setting goes through `change_config`.

## ADR-049: Your Own Answer First, a Shop That Counts the Chats, and Work Worth Handing Over
- **Context:** MLX's engine reads up to 2,048 tokens of a new prompt between two tokens of a running answer. On a large model, a long file for an agent therefore slows the user's own answer to about one word every two seconds. The Model Shop compared only a model's files with the free memory, although every other place counts the chats too (ADR-048). And agents were told to hand over files from 10 KB and to use local models for logs, where `grep` is faster and more reliable.
- **Decision, waiting:**
  1. **No agent's job starts on a model that is answering the user** (`person_first` in `State::may_start`). It is per model, so it doesn't belong in `free_for_agents`: jobs for other models pass by. A job that already runs goes on, because stopping it would throw away what it has read.
  2. **There is no time limit.** In a simulated day, in 15 variations, the share of the user's answers that crawled fell from up to 14% to 0. Agents' jobs took 0.1 to 4.8% longer, and their longest wait stayed about the same, because they get in between two answers. The user's next answer can start up to 2 seconds later.
  3. **The test set counts as the user,** so agents wait during each of its jobs. (Its measured times are only fair without agents' jobs beside it: see ADR-053.)
  4. **The reason is named** in the job's `note` (`waits_for_user`) and in its chat, unless there is no slot or no memory for it either.
- **Decision, what agents are told:**
  5. **From about 30 KB, and only what a search can't answer.** Searching comes first, also for logs. All questions about the same files go into one task, sorting goes in parts of 20,000 tokens with numbered lines, and counting is left to a command. A quoted line that was found needs no second look in the file, only a judgement whether it supports the answer.
- **Decision, the Model Shop:**
  6. **"Fits" counts the chats** (`size_up`), with the same sum as for loading and the settings as they are. The layout comes from the model's `config.json` on Hugging Face, asked for with a search, at most 12 at once and for 3 seconds, and remembered until the app closes. What isn't there by then is estimated from the name.
  7. **Installed models are known by their folder,** `<author>/<repository>`, because LM Studio lists them under names of its own. With MLX, 95% of the weights must be there, so a broken-off download doesn't count.
  8. **A refusal names the setting that would do** (`smaller_setting`): fewer chats at once, or shorter ones, and for a model with a context in its role, that one.
- **Checks:** the shop was asked for real models on Hugging Face. The rule for waiting is tested with the pretend LM Studio only: how fast an answer stays on a large model has to be measured on a large Mac.
- **Future Impact:** a change to the memory sum (`kv_cache_gb`, `required_gb`) now also changes the shop. The shop's results are kept per setting in the window (`fetchModelShop`), so a new setting that changes the sum belongs in that key. The agents' rule stands twice, in `McpView.tsx` and `docs/mcp-setup.md`. If a later engine reads prompts in smaller steps, the waiting can go.

## ADR-050: A Stricter Quote Check, Unsent Text That Stays, and the Right GGUF File
- **Context:** Fifteen short looks at the app found small mistakes. The heaviest was in the quote check: since ADR-049 agents are told that a quote that was found needs no second look, but "Failed tests: 1" counted as found in "Failed tests: 1,204", and a changed line of a diff was found with plus and minus swapped.
- **Decision, quotes:**
  1. **A number has to end where the quote ends** (`number_goes_on`), also at a point or comma with more digits behind it.
  2. **A plus or minus taken off a quote is remembered** (`Form::sign`). If the line in the file starts with the other one, it is no match. A list's dash in front of a line without a sign still is.
- **Decision, chats:**
  3. **Text that wasn't sent is saved** half a second after the last key (`unsent` in `ui_state`), by chat. After a start it is back in each chat's message box, with what was waiting to be sent in front. Nothing goes out by itself. Attached files, the chosen model and a started edit are not kept.
  4. **Why a run waits comes from the engine** (`waits_for`: person, memory, model or slot). The window asks every 2 seconds while a chat waits; before, it guessed from the chat list.
  5. **Search:** Escape empties the box, ⌘K selects what is in it. A search that found nothing is only skipped for 5 seconds of typing on, because a new answer may have it.
  6. **Answers:** lines of a quote stay in one block, with lists inside. Formulas are shown as written, so their stars no longer turn text italic. The model menu works with the arrow keys, and VoiceOver hears which chat is open.
- **Decision, models:**
  7. **The size of a GGUF model is that of the file LM Studio is asked for.** Hugging Face's list gives the size of one file, often a smaller one. The shop reads the file list (with the limits of ADR-049), takes Q4_K_M or the only one there is, adds all parts and the file for pictures, and names the kind in the download (`quantization`). Without an answer the size is marked as estimated.
  8. **A model in parts is installed when all parts are there.**
  9. **A disk that is too full is a lasting warning, not a refusal,** because macOS can clear space by itself.
  10. **A refused load stays on screen** until it is closed, and "too long" names the setting that helps a loaded model.
  11. **Who fails jobs the other can do isn't "better".** Failures are still no points (ADR-039), but they count against a verdict and are named, as are jobs left out because of different thinking.
  12. **A new model in a role keeps the role's context,** if it can hold that much.
- **Checks:** the engine and window tests, the shop with the real Hugging Face, the window drawn in WebKit with sample data. No GGUF model was downloaded, so LM Studio's `quantization` is only known from its documentation.
- **Future Impact:** the quotes' `sign` and `cut` rules only make the check stricter; a new way of dressing a quote belongs in `forms`, with a test that a wrong one is still refused. `unsent` holds the user's words, so it must never reach the log (ADR-030).

## ADR-051: Quotes That Hold, Downloads That Are Followed, and Versions Kept Apart
- **Context:** Two more looks, one at the newest changes and one at a whole day of use. The quote check of ADR-050 still had gaps, and three things would only have shown with large models: thinking that can't be set, downloads nobody watches, and a new version of a model that inherits the marks of the old one.
- **Decision, quotes:**
  1. **No quote starts or ends in the middle of a word or number** (`is_cut`), nor does any part of a shortened one. "successful" isn't found in "unsuccessful". Only where the quote says "…" may a word be cut. Scripts without capitals are left alone, because they don't put spaces between words.
  2. **Every part of a shortened quote has to be there,** also a short one such as "FAIL".
  3. **What stood in front is compared, not just taken off** (`Place`): a file with a line, a number, or an item of a list. If the line in the file has one of the same kind with another value, it is another line. The real place of the line in its file is always fine, and a dash says nothing about a number.
  4. **The same words with another sign or number are a quote of their own,** so a wrong plus line after the right minus line is reported.
- **Decision, models:**
  5. **A thinking setting LM Studio doesn't offer is noticed and named** (`thinking_hidden`). Many MLX models have one in their template that LM Studio doesn't report. Its API then refuses any level, and its older address ignores it (tried with 0.4.32), so GLASSROOM can't set it. The role, the end of a download and `list_local_models` say so, and an agent's job if it asked for a level or for the fast model.
  6. **LM Studio's downloads are followed.** The Mac stays awake while one moves. Its number is kept (`download:` in `ui_state`), and after a start GLASSROOM goes on watching and says how it ended. While one runs, quitting leaves LM Studio open, also if GLASSROOM started it.
  7. **An answer of the test set remembers the version of its model** (`weights`): a hash of small samples from all over the weights, not a date, because a date also changes when the same model is fetched again. Answers of another version are shown but don't count, and a failure replaces them. Database version 10.
  8. **"Show in Finder"** in a model's details, because LM Studio's API can't delete a model.
- **Decision, small repairs:** text typed while the app starts joins what was kept. Formulas over several lines stay as written, and code or links between two dollar signs work again. The verdict names a model that failed every job.
- **Checks:** the engine and window tests, the list of the real LM Studio, the real Hugging Face, and the window drawn in WebKit with sample data. No real download was made, so whether LM Studio finishes one after a restart isn't known. Neither way to a missing thinking setting was tried.
- **Future Impact:** a new way of dressing a quote belongs in `forms`, with wrong quotes in `a_quote_that_says_something_else_is_not_found`. Versions and hidden thinking are only known for MLX models, whose files lie open. If LM Studio reports the setting one day, `thinking_hidden` turns off by itself.

## ADR-052: The Right Folder, Nothing Lost, and a Comparison That Can Tell
- **Context:** Three looks at crashes and weeks of use, at what comes in from outside, and at how good the answers get. The base held: some 80 hard kills damaged nothing, 10,200 jobs ran without a failure, and no web page or path trick got in. What follows did not hold. Most of the faults were tried before they were repaired; the second half of item 4 and items 5 and 9 were partly only read.
- **Decision, models and files:**
  1. **A fine-tune isn't taken for the model it was made from** (`named`, `find_folder`). A folder has to have the same name, else the same name apart from "MLX-4bit" and the like, else contain it. If more than one fits, how the model is built is still read from the first, but its version isn't known, and "Show in Finder" shows the folder with all models. This corrects items 7 and 8 of ADR-051.
  2. **Absurd numbers in a `config.json` are refused** (`parse`). Layers are counted one by one, so a stranger's file could keep the Model Shop or the list of models busy for days.
  3. **An agent's text stays if its model doesn't come back.** ADR-037 removes the first try's text when a job starts over. If the second try fails or is stopped before it writes an answer, the first one's text returns.
  4. **Downloads found again:** an answer without a status is no answer, so another program on LM Studio's port isn't asked without a pause. "Finished" needs the file that was asked for, not just any of the same repository.
  5. **`checkpoint_fullfsync` is on,** because macOS promises the order of writes only that way if the whole Mac crashes. 5,000 writes took 0.53 instead of 0.34 seconds. A job that never began says so and may be sent again. A message is never dated before the last one of its chat.
  6. **Agents are told that only the first block of a result comes from GLASSROOM.** A model's answer could imitate a `user_followup`.
  7. **Smaller things:** `2**10` isn't "210" in the quote check; more names of files with secrets; quotes inside quotes are drawn eight deep.
- **Decision, results:**
  8. **40 jobs, not 20.** Simulated with today's rule: a model that gets 85% right instead of 70% is recognised in 10% of sets with 20 jobs and in about a third with 40. There is no verdict while the tests run or answers are left to judge, because looking after each mark finds a winner by chance twice as often. Without a winner, the page says how often two equal models get that far apart.
  9. **A model whose thinking can't be set is compared anyway,** with a remark. A run remembers the level the model was given (`closest`), not the one that was asked for.
  10. **"Medium" is a level, and the main model's usual one if it can't stop thinking.** This replaces "low" there (ADR-037, item 5). In Meta's report on Muse Glimmer 1.0, following instructions goes 67 / 73 / 77 and hard coding 36 / 56 / 64 from low to medium to high, for about twice the tokens at each step. Bulk work stays at low. The button names what "auto" does, because for Muse that is more than "high".
  11. **What a model thought is saved with a test job and its runs, and exported.** It can't be had again later. Database version 11.
- **Checks:** the engine and window tests, the real LM Studio's list, the real Hugging Face, and the window drawn in WebKit with sample data. No large model, no real download, no power cut and no real sleep was tried.
- **Future Impact:** LM Studio's issues 2413 and 2195 say that `/v1/chat/completions` may ignore the level, so a chat's second message could think at another one. Try that with the large models before building on levels. Asking each job three times would find a better model about as well as twice the jobs, but first measure how much answers vary.

## ADR-053: Nothing In Between, and Examples That Think
- **Context:** Three looks at the newest changes, at the window in use and at training one's own models. The faults lay where two things meet: a message and an unload, a test and an agent's job, a crash and the second try. And the files for training taught a model to answer without thinking.
- **Decision, jobs and models:**
  1. **The test set waits like the user, not behind every agent.** `has_room` only asks for a free slot. On a model that takes one job at a time, each test stands in line as "me", so it goes before the agents that wait (ADR-048 item 6 and ADR-049 item 3 contradicted each other). An agent's job that began between two tests still runs on beside the next one, so times are only comparable while no agent works. ADR-049 said otherwise and is corrected.
  2. **A message waits until a model has left** (`leaving`, `until_it_is_gone`). LM Studio lists a model until its unload is done, so the message went to a model on its way out and failed. Now it is loaded again.
  3. **The longer of two tries stays,** with its own thoughts. ADR-052 item 3 kept the first text only if the second try had written nothing, so a single word could replace a page.
  4. **The chat of a test that the app didn't survive is removed at the next start** (`testChat` in `ui_state`).
  5. **A download asks for the list of models first.** It starts LM Studio or says within seconds that it can't, instead of trying for a minute.
- **Decision, the window:**
  6. **Long paths and codes wrap** in paragraphs, lists, headings and titles, and the total of attached files stands outside the box that scrolls. In "Review diff" the file's name comes first, with the end of its folder below.
  7. **With LM Studio closed,** models keep the names it gave them, and the Models page offers to start it.
  8. **The keyboard keeps its place:** in the list after renaming and deleting, in a panel while it is open, and back where it was afterwards. Control+Tab scrolls to the chat it opens.
- **Decision, own models:**
  9. **An example needs the thinking that led to its answer** (`convert.py`): from a run marked right, or from the first answer if that is the right one. A corrected answer never gets the thinking behind the wrong one; it only counts with `--level off`. All examples of a set have one level, because that is a setting of the whole training for Qwen4. The script also writes the settings for the training.
  10. **The level an answer really had is saved** with the answer, the test job and its runs, and exported (`thinking_level`), also if it was the model's own. Database version 12.
- **Checks:** the engine and window tests, among them new ones for nine repairs of ADR-048 to 052 that nothing guarded; the window drawn in WebKit with sample data. No large model was unloaded, none was trained, and nobody has listened with VoiceOver.
- **Future Impact:** Before the first training, copy a model into a folder of its own, change the level in its template and see in LM Studio's log whether it counts. No source shows that a few hundred examples help a model of this size with long files.

## ADR-054: The First Weeks With Two Models and Two Agents
- **Context:** Fifteen looks at what the first weeks on a Mac with 128 GB would run into. The memory sums, the time limits and the planned pair of models held. Eleven things did not. Those in items 2, 3, 5 and 6 were tried with a stand-in for LM Studio before the repair, the others read.
- **Decision, results:**
  1. **A dash for a slash is noticed** (`changed_slashes`). Qwen4 writes `INV/2026-11-0147` for `INV/2026/11/0147`, also in lists, tables and JSON (discussions 166 and 208 of its page on Hugging Face). A value that no file has, while its twin with other separators is there, goes under `differs`. "12/14" and "120-150" are left alone, because a share and a range of lines may be different things.
  2. **Of a file that was sent twice in a chat, the newest text counts** (`forget_lines`). A line that is gone was called `in_file`. An unchanged copy isn't sent again (`history_for_model`), and a changed one is named as the newer. If older messages no longer fit, everything goes out in full, because "above" could point to nothing.
  3. **"Medium" becomes "high" on a model that has nothing in between,** such as Qwen4, and the agent is told. Before, nothing was sent, and the note said it worked as usual.
  4. **As an MCP task, only a job the agent stopped itself is `cancelled`.** That status carries no result, so an agent never heard that the user had stopped the job and wants to be asked first.
  5. **Only a model whose one setting is "on" is taken to begin inside a thought** (`always_on`), besides the known names. Muse Glimmer has levels and may answer without thinking. Such an answer, stopped halfway, was filed as a thought and lost for the agent.
- **Decision, speed:**
  6. **The user goes on in an agent's chat at the level of its last task** (`level_of_last_task`), if it is the same model and they chose no other. The level stands at the beginning of the prompt, so with another one the model reads the files again.
  7. **The 45 seconds of `delegate_local_task` begin with the call,** not after LM Studio was started. Codex gives up after 60.
- **Decision, every day:**
  8. **Without a loaded model, a new chat takes the main one** (`pickModel`). A choice for the sidebar in which no model is installed any more doesn't leave it empty.
  9. **LM Studio is found while the app is open** (`lm_studio_has_come`), if it was missing at the first start and the user didn't choose mock mode.
  10. **A spoken answer begins with its first finished sentence** (`Speech`), stops at the end of one after about 280 characters, and leaves out code, tables and addresses.
- **Decision, the collection:**
  11. **Nemotron's layers are read from `hybrid_override_pattern`:** 6 of 52 keep the context, not all. Like Qwen3.5 it now takes one job at a time; whether it has to is not measured. The shop names no GGUF file that isn't there and passes over `dflash-` helpers. If a finished download adds no model, GLASSROOM says that LM Studio probably filed it under one that is there (its issue 1462).
- **Checks:** the engine and window tests; 17 faults put back one at a time in a copy, each noticed by a test; the window drawn in WebKit with sample data. No large model, no real voice and no real Codex or Claude Code task was tried, and that skipping the second reading saves time is read, not measured.
- **Future Impact:** a new way to write layers belongs in `kept`, where unknown kinds count in full. Measure Nemotron with one and with three jobs before changing `one_job`.

## ADR-055: Documents, Own Chats First, and a Stop That Only Silences
- **Context:** Fifteen looks at what would make the app better at its job. Most of it held: the wording of the jobs, the texts for agents, paging, the way from one model to the next. Eleven things were worth a change, two of them mistakes of ADR-054.
- **Decision, mistakes of ADR-054:**
  1. **The first stop only silences an answer that is still being written** (`hushed`); it then appears as usual. A second stop ends it. Speech had begun to start before the answer was complete, and a stop threw both away. A stop also goes straight to the sound (`Signals::silence`), because the voice's own thread may be preparing the next sentence. "e.g." and "Dr." end no sentence.
  2. **Two parts of a changed file both count.** Each was headed "only this one counts". Now that is said only of where the copies differ.
- **Decision, every day:**
  3. **Search lists the user's own chats first,** in the engine and in the window. It stops after 200 hits, and agents' jobs hold whole files: in a made-up database with 300 own chats and 5,000 jobs, 12 of 170 own hits were left. The order costs up to 130 ms there.
  4. **A question that got no answer stays apart from the next one** (`history_for_model`). Empty answers are dropped and equal roles joined, so a stopped question and its better version became one message. A short line now stands for the missing answer.
  5. **How much a model thinks is chosen for each model and kept** (`thinkingChoices`). It was one choice for all and gone after a restart, which on Muse Glimmer means its highest level.
- **Decision, files:**
  6. **PDF, Word and Excel files are read as text** (`documents.rs`), dropped, chosen or named by an agent. This changes ADR-032, which had left PDFs out. PDFKit (through `osascript`) and `textutil` do it as programs of their own, get the content instead of a path and are ended after a minute, so a damaged file can't stall GLASSROOM. Excel goes through `calamine`, cell by cell, because a sheet with one value in its last cell would otherwise take all the memory. A PDF's pages and a book's sheets are named in the text. Files may have 50 MB, their text 1 MB as before. A scan, a locked file, a picture or a presentation is refused with the reason and a way out.
  7. **Pictures written as letters are left out** (`without_pictures`): runs of 2,000 or more Base64 signs in notebooks, web pages and e-mails. One plot of 150 KB counted as about 74,000 tokens. The line numbers stay, so ranges and quotes still fit the file.
- **Decision, the collection:**
  8. **The Test Set page asks for easy and hard jobs, right or wrong,** and saves one without a mark. It used to ask for "most of them hard". With only the failures of today's model in it, an equally good one won 3 to 25 of 100 simulated comparisons instead of 1.5. The page also shows the saved text of a job's files, with line numbers.
  9. **The guide for training ends with a model of the usual size,** and `convert.py` says which other level would keep more examples. The commands for the size were read in MLX-VLM's source, not run.
  10. **Helpers that only guess ahead for a larger model are no models** (`is_helper`), by their name or their `config.json`. Hugging Face's label `speculative-decoding` is on full models too.
- **Decision, safety net:**
  11. **A drawing error no longer empties the window** (`ErrorBoundary`). An answer that can't be drawn appears as plain text; anything else leads to a page that can reload, also without the open chats. The error is shown and not logged, because it may hold words from a chat. A test compares the names of the commands the window calls with those the app has.
- **Checks:** the engine and window tests; 19 faults put back in a copy, of which the tests noticed all but one: without its own message, a locked PDF gets the one for damaged files, which names the password too. The window drawn in WebKit with sample data. No large model and no real voice was tried, and whether a large model used to answer both questions of item 4 is not known.
- **Future Impact:** tables and columns of a PDF can come out in the wrong order, and the quote check only knows the text that came out. A new kind of document belongs in `kind_of`, with a test through every way in (`documents_come_in_as_their_text`). A new kind of helper needs its name in `HELPERS`.

## ADR-056: Documents With Everything in Them
- **Context:** Two long looks, both with tests of their own: at the way from a document to an answer, new since ADR-055, and at a message while many other things happen. The second one held in about 70 random storms on the engine and 1,000 on the window. The first one didn't: much of what people write in documents never reached the model, and nobody was told.
- **Decision, documents:**
  1. **`.docx` is read by GLASSROOM itself** (`documents/word.rs`). `textutil` drops the numbers of clauses, because Word saves only how to count, and writes each cell of a table on a line of its own, so that behind an empty cell a price stands under another heading. Comments, notes, page headers and struck-out text were gone as well. Now a table is rows with tabs, and the rest stands in square brackets where it belongs. What this reader can't make sense of goes to `textutil`, as before, and so do `.doc`, `.rtf` and `.odt`.
  2. **What was filled into a PDF form or stuck onto a page** is read too (`PDF_TEXT`). If pages have no text, the user and the agent are told how many (`damage`).
  3. **An Excel formula without a saved result is shown as a formula.** Python's `openpyxl` writes such files, and "Total" stood there without a number.
  4. **E-mails and notebooks are read as what people see** (`documents/mail.rs`, `notebook`). ADR-055 took a mail's text in Base64 for a picture and left it out. A notebook took about five times the tokens it needs, because each table stands in it twice. Line numbers now count the lines of that text, as with other documents.
  5. **A part of a document says what it is a part of** (`Place`, `part_of` in the file's first line): the page, or the sheet and its first row. From the second range on, a model had columns without names.
- **Decision, quotes:**
  6. **Words that a PDF broke at the end of a line are looked up as one word too** (`FlatFile::joined`), letters joined into one sign count as letters, and a row of a table may be quoted with bars. In seven PDFs that come with macOS, 99 of 765 true sentences were doubted, now 5. With one word changed, none was called found, before or after.
- **Decision, a message:**
  7. **In an agent's chat the user goes on at the level of the agent's task,** unless they choose another one in that chat (`goesOnAsJob`). The choice that ADR-055 keeps for each model had switched off item 6 of ADR-054.
  8. **An LM Studio that is too busy to answer isn't "started".** The message says that it is busy, not that it didn't start.
- **Checks:** the engine and window tests; 19 faults put back in a copy, each noticed by a test; made-up files, and one written by macOS. No file that Microsoft Word saved was tried, and no large model.
- **Future Impact:** a list whose numbering is changed inside `num` (`lvl` in `lvlOverride`) gets the numbering of its kind. If LM Studio's list takes long on the new Mac, a message to a loaded model could go out without it. `quick-xml` and `zip` have to stay at the versions `calamine` uses, or they are built twice.

## ADR-057: New Files Are Changes Too
- **Context:** Seven short looks at places that had got little attention. The page with folders was the weakest: a new project, which is mostly new files, was "Working tree clean" and couldn't be talked about. Four of the other faults were left over from ADR-056, a day old.
- **Decision, folders (`diff.rs`):**
  1. **New files count,** in the list as well as in the review (`ls-files --others`). Before the first commit the files are compared with nothing at all, so that staged ones are seen (`compared_with`).
  2. **A folder inside a project shows its own changes** (`--relative`), not those of its neighbours.
  3. **Inside a hunk only the first sign of a line counts.** A deleted SQL comment, `-- x`, is written `--- x`, like the line that names a file, and was left out. So git's line counts say where a hunk ends.
  4. **What isn't shown is told,** to the user and to the model: large files, files that aren't text, and how many there are beyond 32. A link says where it leads and isn't followed. If git fails or needs too long, the page says that instead of "clean".
- **Decision, documents:**
  5. **Word:** a line with nothing but its number is counted and shown, because Word does so and tables have whole columns of them. "Legal" numbering (`isLgl`) gives 1.1 below "Article I".
  6. **Notebooks:** if the plain text of a result is only the name of an object, its Markdown or its page is taken, with the rows of tables as rows (`from_page`).
  7. **E-mails:** an attachment beside the formatted text is named. Apple Mail puts it there. Pictures that belong to the look of a mail are not.
  8. **A file can't unpack without an end** (`MAX_TEXT`, 100 MB, and a minute for a sheet). 10 KB of Excel had become 131 MB of text before it was refused.
- **Decision, the rest:**
  9. **A message that comes while nobody can see the window stays** until it was seen. A voice question that failed through the shortcut was told for five seconds to a hidden window.
  10. **What a stopped or failed job wrote is a result, not an error** (`final_result`). Claude Code keeps only the first and last 5,000 characters of a long error. Without any text it is still an error.
  11. The hint at "How much a chat can hold" says that a loaded model keeps its size.
- **Checks:** the engine and window tests; 18 faults put back in a copy, each noticed by a test; repositories made for each case; the pages drawn in WebKit with sample data, light and dark. No file that Microsoft Word saved was tried.
- **Future Impact:** the lines of new files are counted in the review, not in the list, which would have to read them. An old `.xls` file is read whole by `calamine` before any limit applies. How Word numbers behind clauses that were deleted with changes tracked is not certain; they are counted here.
