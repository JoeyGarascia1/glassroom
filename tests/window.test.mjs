// The rules of the message box: what is typed for a chat stays with it (ADR-041, ADR-042).
// Runs the window's real store in Node, with a stand-in for the engine. No browser, no app.
import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { build } from "esbuild";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

const calls = [];
let answers = {};
globalThis.engine = new Proxy(
  {},
  {
    get: (_, name) => async (...args) => {
      calls.push([name, ...args]);
      return answers[name]?.(...args);
    },
  }
);
globalThis.window = {
  innerWidth: 1000,
  innerHeight: 500,
  setTimeout: (run, ms) => setTimeout(run, Math.min(ms, 1)).unref(),
  clearTimeout: (timer) => clearTimeout(timer),
};
globalThis.document = {
  hasFocus: () => true,
  documentElement: { setAttribute: () => {}, style: { setProperty: () => {} } },
};

const dir = mkdtempSync(join(tmpdir(), "glassroom-window-"));
const out = join(dir, "store.mjs");
await build({
  entryPoints: [fileURLToPath(new URL("../src/store/useCockpitStore.ts", import.meta.url))],
  bundle: true,
  platform: "node",
  format: "esm",
  outfile: out,
  logLevel: "warning",
  plugins: [
    {
      name: "engine",
      setup(b) {
        b.onResolve({ filter: /\/api$/ }, () => ({ path: "engine", namespace: "engine" }));
        b.onLoad({ filter: /.*/, namespace: "engine" }, () => ({
          contents: "export const api = globalThis.engine;",
        }));
      },
    },
  ],
});
const { useCockpitStore: store, composerTarget, markModelTurnedOff, newChatWaits, pinnedModels, thinkingFor } =
  await import(pathToFileURL(out));
/** One of the window's helpers, by its file's name */
const helper = async (name) => {
  const outfile = join(dir, `${name}.mjs`);
  await build({
    entryPoints: [fileURLToPath(new URL(`../src/lib/${name}.ts`, import.meta.url))],
    bundle: true,
    format: "esm",
    outfile,
  });
  return import(pathToFileURL(outfile));
};
/** The store as a newly opened window has it, for the test of the start */
const { useCockpitStore: opened } = await import(`${pathToFileURL(out)}?opened`);
const { useCockpitStore: startingAlone } = await import(`${pathToFileURL(out)}?alone`);
const { useCockpitStore: startingInChat } = await import(`${pathToFileURL(out)}?chat`);
const { isEarlier, withoutEarlier } = await helper("versions");
const { explainFailure } = await helper("failure");
const { modelName } = await helper("names");
const { elapsed } = await helper("time");
const { codePieces } = await helper("codePieces");
const { verdict, winsNeeded } = await helper("verdict");
const { MarkdownBlock } = await (async () => {
  const outfile = join(dir, "markdown.mjs");
  await build({
    entryPoints: [fileURLToPath(new URL("../src/components/Stage/MarkdownBlock.tsx", import.meta.url))],
    bundle: true,
    platform: "node",
    format: "esm",
    outfile,
    jsx: "automatic",
    // Found from the project, not from the folder this is built in
    plugins: [
      {
        name: "react",
        setup(b) {
          b.onResolve({ filter: /^react(\/|$)/ }, ({ path }) => ({ path: import.meta.resolve(path), external: true }));
        },
      },
    ],
  });
  return import(pathToFileURL(outfile));
})();
rmSync(dir, { recursive: true });
const fresh = store.getState();

const chat = (id, more) => ({
  id,
  title: `Chat ${id}`,
  origin: "me",
  model_id: "one",
  status: "completed",
  updated_at: `2026-01-0${id.charCodeAt(0) - 64}`,
  ...more,
});
const says = (id, role, content) => ({
  id,
  role,
  blocks: [{ id: `${id}b`, block_type: "text", content, metadata_json: "{}" }],
});
const file = (id) => ({ id, path: `/${id}.txt`, tokens: 5 });
const s = () => store.getState();
const type = (text) => s().setComposerDraft(text);
const event = (type, payload) => s().handleBackendEventBatch([{ type, payload }]);
const box = () => [composerTarget(s()), s().composerDraft];
const sent = () => calls.filter(([name]) => name === "sendChatMessage").map(([, turn]) => turn);
const settled = () => new Promise((done) => setTimeout(done, 5));
let saved;

beforeEach(() => {
  calls.length = 0;
  saved = Object.fromEntries(
    ["A", "B", "C"].map((id) => [
      id,
      { chat: chat(id), messages: [says(`${id}1`, "user", `ask ${id}`), says(`${id}2`, "assistant", "yes")] },
    ])
  );
  answers = {
    getChatDetail: (id) => saved[id] ?? null,
    sendChatMessage: ({ chat_id }) => {
      const id = chat_id ?? "N";
      saved[id] ??= { chat: chat(id, { updated_at: "2026-02-01" }), messages: [] };
      return { chat: saved[id].chat, job_id: "job" };
    },
  };
  const model = (id) => ({ id, display_name: id, state: "loaded", reasoning_options: [] });
  store.setState(
    {
      ...fresh,
      chats: ["C", "B", "A"].map((id) => saved[id].chat),
      models: [model("one"), model("two")],
      selectedModelId: "one",
      engineHealth: "healthy",
      config: { auto_split_on_concurrent: true },
    },
    true
  );
});

test("text for a new chat waits there while another chat is open", async () => {
  type("for a new chat");
  s().setSelectedModelId("two");
  await s().openChat("A");
  assert.deepEqual(box(), ["A", ""]);
  assert.equal(s().selectedModelId, "one");
  assert.ok(newChatWaits(s()));
  s().startNewChat(null);
  assert.deepEqual(box(), [null, "for a new chat"]);
  assert.equal(s().selectedModelId, "two");
  assert.ok(!newChatWaits(s()));
});

test("a chat opened by voice doesn't take the text either", () => {
  type("for a new chat");
  event("voice_chat_spawned", { chat_id: "C", open_in_split: false });
  assert.deepEqual(box(), ["C", ""]);
  assert.ok(newChatWaits(s()));
});

test("text and files stay with their chat while other pages are open", async () => {
  type("for a new chat");
  await s().openChat("A");
  type("a");
  store.setState({ composerFiles: [file("f")] });
  for (const tab of ["models", "folders", "settings", "mcp"]) {
    s().setActiveTab(tab);
    assert.equal(s().composerDraft, "a", tab);
    // Every way back to the box leads to the chat it was at
    s().focusComposer();
    assert.deepEqual(box(), ["A", "a"], tab);
  }
  assert.equal(s().composerFiles.length, 1);
  s().startNewChat(null);
  assert.deepEqual(box(), [null, "for a new chat"]);
  assert.equal(s().composerFiles.length, 0);
});

test("a started edit waits at its chat", async () => {
  await s().openChat("A");
  type("half a thought");
  s().startEdit("A", saved.A.messages[0]);
  type("ask A better");
  s().startNewChat(null);
  assert.deepEqual(box(), [null, ""]);
  await s().openChat("A");
  assert.deepEqual(box(), ["A", "ask A better"]);
  assert.equal(s().composerEdit.messageId, "A1");
  s().cancelEdit();
  assert.deepEqual(box(), ["A", "half a thought"]);
});

test("nothing typed is lost when the chat goes on during an edit", async () => {
  const goesOn = async () => {
    saved.A = { ...saved.A, messages: [says(`A${Math.random()}`, "user", "ask A")] };
    await s().ensureChatLoaded("A");
  };
  await s().openChat("A");
  type("half a thought");
  s().startEdit("A", saved.A.messages[0]);
  await goesOn();
  assert.equal(s().composerEdit, null);
  assert.deepEqual(box(), ["A", "half a thought"]);
  s().startEdit("A", saved.A.messages[0]);
  type("ask A better");
  await goesOn();
  assert.deepEqual(box(), ["A", "half a thought\n\nask A better"]);
});

test("a message goes where it was written, however long LM Studio takes to start", async () => {
  for (const health of ["offline", "waking_engine"]) {
    calls.length = 0;
    const models = s().models;
    store.setState({ models: [], selectedModelId: "", engineHealth: health, primaryChatId: null });
    let started;
    answers.wakeEngine = () => new Promise((done) => (started = done));
    answers.listModels = () => models;
    type("a new question");
    store.setState({ composerFiles: [file("mine")] });
    const sending = s().sendPrompt("a new question");
    await s().openChat("B");
    type("for B");
    store.setState({ composerFiles: [file("for-b")] });
    started();
    await sending;
    assert.equal(sent().length, 1, health);
    assert.equal(sent()[0].chat_id, null);
    assert.equal(sent()[0].model_id, "one");
    assert.deepEqual(calls.find(([name]) => name === "sendChatMessage")[2], ["mine"]);
    assert.deepEqual(box(), ["B", "for B"]);
    assert.deepEqual(s().composerFiles.map((f) => f.id), ["for-b"]);
    assert.ok(!s().parkedBoxes[""]?.draft, "the sent text is gone");
    type("");
    store.setState({ composerFiles: [] });
  }
});

test("a model shop is only offered when there really is no model", async () => {
  for (const [health, words] of [
    ["waking_engine", /still starting/],
    ["offline", /no model to send to/],
    ["healthy", /Model Shop/],
  ]) {
    store.setState({ models: [], selectedModelId: "", engineHealth: health });
    answers.listModels = () => [];
    type("hello");
    await s().sendPrompt("hello");
    assert.match(s().toastMessage, words);
    assert.deepEqual(box(), [null, "hello"]);
  }
  assert.equal(sent().length, 0);
});

test("what is typed while a new chat starts goes on in that chat", async () => {
  type("first");
  const sending = s().sendPrompt("first");
  type("and then");
  await sending;
  assert.deepEqual(box(), ["N", "and then"]);
  assert.ok(!newChatWaits(s()));
});

test("what was typed right behind a message on its way stays, without the message", async () => {
  await s().openChat("A");
  type("first question");
  const sending = s().sendPrompt("first question");
  type("first question and one more");
  await sending;
  assert.deepEqual(box(), ["A", "and one more"]);
});

test("a folder for a new chat doesn't end up on an open one", async () => {
  s().startNewChat("coding");
  await s().openChat("A");
  await s().sendPrompt("more");
  assert.equal(sent()[0].folder_id, null);
  assert.equal(s().composerTargetFolder, "coding");
});

test("a dropped file goes to the half it was dropped on", async () => {
  await s().openChat("A");
  await s().pinToSplit("B");
  type("a");
  document.elementFromPoint = (x, y) => ({
    closest: () => ({ dataset: { chat: x < 500 && y < 500 ? "A" : "B" } }),
  });
  event("files_dropped", { files: [file("f")], problems: [], at: [0.75, 0.5] });
  assert.deepEqual(box(), ["B", ""]);
  assert.equal(s().composerFiles.length, 1);
  s().writeTo("A");
  assert.deepEqual(box(), ["A", "a"]);
  assert.equal(s().composerFiles.length, 0);
});

test("finished jobs that aren't on screen are let go", async () => {
  store.setState({ config: { auto_split_on_concurrent: false } });
  await s().openChat("A");
  for (const id of ["A", "B"]) {
    saved[id].chat = chat(id, { status: "streaming" });
    event("chat_updated", saved[id].chat);
    event("stream_block_received", { chat_id: id, message_id: `${id}2`, block: { kind: "text_delta", data: "x" } });
  }
  await settled();
  assert.ok(s().chatDetails.B, "still running");
  for (const id of ["A", "B"]) {
    saved[id].chat = chat(id);
    event("chat_updated", saved[id].chat);
  }
  await settled();
  assert.deepEqual(Object.keys(s().chatDetails), ["A"]);

  // Over before its text got here
  event("orchestrator_request_received", { chat_id: "C" });
  await settled();
  assert.deepEqual(Object.keys(s().chatDetails), ["A"]);
  await s().openChat("C");
  assert.equal(s().chatDetails.C.messages.length, 2);
});

/** What the engine reports when a chat starts or ends */
const status = (id, now) => {
  saved[id].chat = chat(id, { status: now });
  event("chat_updated", saved[id].chat);
};

test("a message written ahead goes out when the answer is done, wherever the user is", async () => {
  store.setState((now) => ({
    models: now.models.map((m) => ({ ...m, reasoning_options: ["off", "on"] })),
  }));
  await s().openChat("A");
  status("A", "streaming");
  type("then this");
  store.setState({ composerFiles: [file("f")], thinkingChoices: { one: "high" } });
  s().queueMessage();
  type("and that");
  s().queueMessage();
  assert.deepEqual(box(), ["A", ""]);
  assert.equal(sent().length, 0);
  await s().openChat("B");
  s().setSelectedModelId("two");
  type("b");
  status("A", "completed");
  await settled();
  assert.equal(sent().length, 1);
  assert.equal(sent()[0].chat_id, "A");
  assert.equal(sent()[0].prompt, "then this\n\nand that");
  assert.equal(sent()[0].model_id, "one");
  assert.equal(sent()[0].reasoning, "high");
  assert.deepEqual(calls.find(([name]) => name === "sendChatMessage")[2], ["f"]);
  assert.deepEqual(s().waitingMessages, {});
  assert.deepEqual(s().unseenAnswers, [], "it goes on, so there is nothing to read yet");
  assert.deepEqual(box(), ["B", "b"]);
});

test("after Stop or a failure, a message written ahead is back in its box", async () => {
  for (const end of ["cancelled", "failed"]) {
    await s().openChat("A");
    status("A", "streaming");
    type(`next ${end}`);
    s().queueMessage();
    type("half a thought");
    status("A", end);
    assert.deepEqual(box(), ["A", `next ${end}\n\nhalf a thought`]);

    // The same while another chat is open
    s().queueMessage();
    assert.deepEqual(box(), ["A", ""]);
    status("A", "streaming");
    await s().openChat("B");
    status("A", end);
    assert.deepEqual(box(), ["B", ""]);
    await s().openChat("A");
    assert.deepEqual(box(), ["A", `next ${end}\n\nhalf a thought`]);
    type("");
  }
  assert.equal(sent().length, 0);
});

test("a message written ahead can be taken back, and goes with its chat", async () => {
  await s().openChat("A");
  status("A", "streaming");
  type("no, wait");
  store.setState({ composerFiles: [file("f")] });
  s().queueMessage();
  s().takeBack("A");
  assert.deepEqual(box(), ["A", "no, wait"]);
  assert.equal(s().composerFiles.length, 1);
  s().queueMessage();
  await s().deleteChat("A");
  assert.deepEqual(s().waitingMessages, {});
  const forgotten = calls.filter(([name]) => name === "forgetDropped").flat(2);
  assert.ok(forgotten.includes("f"), "the engine lets go of the file too");
});

test("a message the engine refuses is back in the box", async () => {
  await s().openChat("A");
  status("A", "streaming");
  type("next");
  s().queueMessage();
  answers.sendChatMessage = () => Promise.reject("No room");
  let told = "";
  const stop = store.subscribe((now) => (told = now.toastMessage ?? told));
  status("A", "completed");
  await settled();
  stop();
  assert.deepEqual(box(), ["A", "next"]);
  assert.match(told, /back in the message box. No room/);
});

test("a message that went out doesn't come back when the chat can't be shown", async () => {
  await s().openChat("A");
  status("A", "streaming");
  type("next");
  s().queueMessage();
  answers.getChatDetail = () => Promise.reject("The database is busy");
  status("A", "completed");
  await settled();
  assert.equal(sent().length, 1);
  assert.deepEqual(box(), ["A", ""]);
  assert.deepEqual(s().waitingMessages, {});
});

test("an answer nobody saw is marked until its chat is open", async () => {
  store.setState({ config: { auto_split_on_concurrent: false } });
  await s().openChat("A");
  for (const id of ["A", "B", "C"]) status(id, "streaming");
  store.setState((now) => ({
    chats: now.chats.map((c) => (c.id === "C" ? { ...c, origin: "claude" } : c)),
  }));
  status("A", "completed");
  status("B", "completed");
  event("chat_updated", chat("C", { origin: "claude" }));
  assert.deepEqual(s().unseenAnswers, ["B"], "not the open one, and not an agent's");
  globalThis.window.innerWidth = 800;
  s().setSidebarOpen(true);
  assert.ok(s().sidebarOpen);
  assert.deepEqual(s().unseenAnswers, ["B"], "a look at the list isn't a look at the answer");
  globalThis.window.innerWidth = 1000;
  await s().openChat("B");
  assert.deepEqual(s().unseenAnswers, []);

  // Open, but behind another app or on another page
  globalThis.document.hasFocus = () => false;
  status("B", "streaming");
  status("B", "completed");
  assert.deepEqual(s().unseenAnswers, ["B"]);
  globalThis.document.hasFocus = () => true;
  s().windowFocused();
  assert.deepEqual(s().unseenAnswers, []);
  s().setActiveTab("models");
  status("B", "streaming");
  status("B", "completed");
  assert.deepEqual(s().unseenAnswers, ["B"]);
  s().setActiveTab("stream");
  assert.deepEqual(s().unseenAnswers, []);
});

test("the keys for the next chat go by the list, and in a split view to the other half", async () => {
  store.setState({ pinnedChatIds: ["A"] });
  const steps = [];
  for (const step of [1, 1, 1, 1, -1]) {
    s().stepChat(step);
    await settled();
    steps.push(s().primaryChatId);
  }
  assert.deepEqual(steps, ["A", "C", "B", "A", "B"]);
  await s().pinToSplit("C");
  const half = composerTarget(s());
  s().stepChat(1);
  assert.notEqual(composerTarget(s()), half);
  assert.deepEqual([s().primaryChatId, s().secondaryChatId].sort(), ["B", "C"]);
});

test("chosen files are attached, and a problem is told", async () => {
  const chosen = (name, size) => ({ name, size, arrayBuffer: async () => new ArrayBuffer(size) });
  answers.addFile = (name) => (name === "a.png" ? Promise.reject("a.png is not a text file") : { ...file(name), note: "9 of 10 pages have no text" });
  await s().openChat("A");
  await s().attachFiles([chosen("notes.md", 5), chosen("a.png", 5), chosen("huge.log", 60_000_000)]);
  assert.deepEqual(s().composerFiles.map((f) => f.id), ["notes.md"]);
  assert.match(s().toastMessage, /a.png is not a text file/);
  assert.match(s().toastMessage, /9 of 10 pages have no text/);
  assert.match(s().toastMessage, /huge.log is larger than 50 MB/);
  assert.equal(calls.filter(([name]) => name === "addFile").length, 2, "the huge one isn't read");
});

test("a chat about a project has its changes in the box", async () => {
  answers.attachChanges = () => ({ id: "new", path: "Changes in site.diff", tokens: 900 });
  await s().openChat("A");
  type("for chat A");
  await s().chatAboutChanges("/work/site", "site");
  assert.deepEqual(box(), [null, "These are my uncommitted changes in site. "]);
  assert.deepEqual(s().composerFiles.map((f) => f.id), ["new"]);

  // Text that is there already stays, and the older changes go
  type("why did this break?");
  answers.attachChanges = () => ({ id: "newer", path: "Changes in site.diff", tokens: 950 });
  await s().chatAboutChanges("/work/site", "site");
  assert.deepEqual(box(), [null, "why did this break?"]);
  assert.deepEqual(s().composerFiles.map((f) => f.id), ["newer"]);
  assert.deepEqual(calls.find(([name]) => name === "forgetDropped"), ["forgetDropped", ["new"]]);
  await s().openChat("A");
  assert.deepEqual(box(), ["A", "for chat A"]);

  answers.attachChanges = () => Promise.reject("site has no changes to talk about.");
  await s().chatAboutChanges("/work/site", "site");
  assert.deepEqual(box(), ["A", "for chat A"], "nothing happens but the message");
  assert.match(s().toastMessage, /no changes/);
});

test("one search runs at a time, and the last text counts", async () => {
  const running = [];
  answers.searchChats = (query) => new Promise((done) => running.push([query, done]));
  const asked = () => calls.filter(([name]) => name === "searchChats").map(([, query]) => query);
  s().setSearchQuery("ha");
  await settled();
  s().setSearchQuery("harb");
  await settled();
  s().setSearchQuery("harbour");
  await settled();
  assert.deepEqual(asked(), ["ha"], "the others wait");
  running[0][1]([chat("A")]);
  await settled();
  assert.equal(s().searchResults, null, "an answer to an older text isn't shown");
  assert.deepEqual(asked(), ["ha", "harbour"]);
  running[1][1]([]);
  await settled();
  assert.deepEqual(s().searchResults, []);

  // No chat has it, so none has a longer text with it
  s().setSearchQuery("harbour master");
  await settled();
  assert.equal(asked().length, 2);
  s().setSearchQuery("");
  s().setSearchQuery("harbour");
  await settled();
  assert.equal(asked().length, 3, "a new search looks again");
  running[2][1]([chat("B")]);
  await settled();
  assert.deepEqual(s().searchResults.map((c) => c.id), ["B"]);
});

test("a loaded model can get another context, and keeps the old one if that is too large", async () => {
  const loaded = s().models[0];
  const model = (more) => ({ ...loaded, active_context_length: 65536, ...more });
  store.setState({ models: [model(), s().models[1]] });
  let limit = 200_000;
  answers.unloadModel = () => [model({ state: "unloaded", active_context_length: 0 }), s().models[1]];
  answers.loadModel = (_, context) =>
    context > limit
      ? Promise.reject("one needs about 99 GB")
      : [model({ active_context_length: context }), s().models[1]];
  answers.listModels = () => [model({ state: "unloaded", active_context_length: 0 }), s().models[1]];
  await s().reloadModel("one", 131072);
  assert.equal(s().models[0].active_context_length, 131072);
  assert.equal(s().selectedModelId, "one", "the choice in the message box stays");

  limit = 140_000;
  await s().reloadModel("one", 262144);
  assert.deepEqual([s().models[0].state, s().models[0].active_context_length], ["loaded", 131072]);
  assert.match(s().notices.at(-1).message, /99 GB/);
  assert.equal(s().selectedModelId, "one");
});

test("what is said while the window is hidden waits there", () => {
  const say = (message) => s().handleBackendEventBatch([{ type: "notice", payload: { message, lasting: false, unload_model: null } }]);
  say("Voice: seen at once");
  assert.equal(s().toastMessage, "Voice: seen at once");
  assert.ok(!s().notices.some((n) => n.message === "Voice: seen at once"));
  document.hidden = true;
  try {
    say("Voice: no speech was heard");
  } finally {
    delete document.hidden;
  }
  assert.equal(s().notices.at(-1).message, "Voice: no speech was heard");
});

test("a failure says what helps", () => {
  // As the engine words them
  for (const [text, said] of [
    ["LM Studio unreachable: error sending request", /isn't running/],
    ["The local engine is not reachable: LM Studio isn't installed, or hasn't been opened yet", /isn't installed/],
    ["LM Studio didn't answer within 300 seconds. Try again", /took too long/],
    ["LM Studio stopped answering in the middle: nothing came for 90 seconds.", /took too long/],
    ["LM Studio broke off the answer. Try again.", /broke off/],
    ["Model `x` is not installed. Installed: y", /isn't on this Mac/],
    ["X needs about 74.2 GB for 3 chats, and 31.0 GB is free for models.", /enough free memory/],
    ["X can't load: Y is loaded, and your limit is 1. Unload one first", /Too many models/],
    ["This message is about 90000 tokens. The model runs with a context of 65536", /more than the model/],
    ["The prompt filled the model's whole context, leaving no room for an answer", /more than the model/],
    ["LM Studio didn't take this text and doesn't say why. Most often it is longer than the model's context.", /more than the model/],
    ["LM Studio stream error: The number of tokens to keep is greater than the context length", /more than the model/],
    ["The local engine is not reachable: LM Studio runs on port 1235, but GLASSROOM looks on 1234. In LM Studio, set it back", /another port/],
    ["Something new", /The answer failed/],
  ]) {
    const failed = explainFailure(`\n**Error:** ${text}`);
    assert.match(failed.said, said, text);
    assert.equal(failed.details, text);
  }
});

test("a renamed chat from the search keeps its place", () => {
  event("chat_updated", chat("Z", { updated_at: "2020-01-01" }));
  assert.deepEqual(s().chats.map((c) => c.id), ["C", "B", "A", "Z"]);
  event("chat_updated", chat("A", { updated_at: "2026-03-01" }));
  assert.equal(s().chats[0].id, "A");
});

test("typing asks for the model once, and an unloaded one stays unloaded", async () => {
  const asked = () => calls.filter(([name]) => name === "warmModel").map(([, id]) => id);
  const unloaded = s().models.map((m) => ({ ...m, state: "unloaded" }));
  store.setState({ models: unloaded, config: { provider_mode: "live" } });
  type("Hi");
  assert.deepEqual(asked(), [], "two letters are no message yet");
  type("Hi there");
  type("Hi there, you");
  assert.deepEqual(asked(), ["one"]);

  // Loaded by now, and then unloaded by the user, who types on
  type("Hi there, you two");
  assert.deepEqual(asked(), ["one"]);
  s().setSelectedModelId("two");
  assert.deepEqual(asked(), ["one", "two"], "another model is another question");
  type("");
  type("Something else");
  assert.deepEqual(asked(), ["one", "two", "two"]);

  // Nothing to do for a loaded one, or without LM Studio
  type("");
  store.setState({ models: unloaded.map((m) => ({ ...m, state: "loaded" })) });
  type("And now");
  type("");
  store.setState({ models: unloaded, config: { provider_mode: "mock" } });
  type("And now");
  assert.equal(asked().length, 3);
});

test("a message sent before the models are known waits for them", async () => {
  const models = s().models;
  let arrive;
  answers.listModels = () => new Promise((done) => (arrive = () => done(models)));
  store.setState({ models: [], modelsPending: true, selectedModelId: null });
  type("early");
  const sending = s().sendPrompt("early");
  await settled();
  assert.deepEqual(sent(), []);
  arrive();
  await sending;
  assert.equal(s().modelsPending, false);
  assert.deepEqual(sent().map((t) => [t.prompt, t.model_id]), [["early", "one"]]);

  // A slow LM Studio is no reason to say that no model is installed
  answers.listModels = () => Promise.reject("LM Studio didn't answer in time");
  s().startNewChat(null);
  store.setState({ models: [], modelsPending: true, selectedModelId: null });
  await s().sendPrompt("again");
  assert.equal(sent().length, 1);
  assert.match(s().toastMessage, /didn't answer in time/);
});

test("the list of models can also come by itself, and keeps the choice", () => {
  const models = s().models;
  store.setState({ models: [], modelsPending: true, selectedModelId: "two" });
  event("models_updated", models);
  assert.deepEqual([s().modelsPending, s().selectedModelId], [false, "two"]);
});

test("how long reading takes is kept for a chat that is opened later", () => {
  const block = { kind: "prompt_eval", data: { pct: 0, expected_ms: 40_000 } };
  event("stream_block_received", { chat_id: "B", message_id: "B2", block });
  const live = s().liveTelemetry.B;
  assert.deepEqual([live.phase, live.expectedMs], ["prefill", 40_000]);
});

test("times are said in plain words", () => {
  for (const [ms, expected, said] of [
    [1900, undefined, ""],
    [12_000, undefined, "12s"],
    [125_000, undefined, "2m 5s"],
    [3000, 12_000, "3s of about 10s"],
    [40_000, 118_000, "40s of about 2 min"],
    [150_000, 118_000, "2m 30s, usually about 2 min"],
  ]) {
    assert.equal(elapsed(ms, expected), said);
  }
});

test("code in pieces is still the same code", () => {
  const lines = (n) => Array.from({ length: n }, (_, i) => (i % 9 ? `line ${i}` : "")).join("\n");
  for (const n of [0, 1, 99, 100, 101, 200, 450]) {
    for (const code of [lines(n), `${lines(n)}\n`]) {
      const pieces = codePieces(code);
      assert.equal(pieces.join(""), code);
      assert.ok(pieces.slice(0, -1).every((p) => p.endsWith("\n") && p.split("\n").length === 101));
    }
  }
  // Only the last piece changes while the answer is written
  assert.deepEqual(codePieces(`${lines(250)} and`).slice(0, 2), codePieces(lines(250)).slice(0, 2));
});

test("the sidebar starts with a few models, and then keeps to what is pinned", () => {
  const model = (id) => ({ id, state: "unloaded" });
  const config = { main_model: { now: { model: "d" } }, bulk_model: { now: { model: "gone" } } };
  store.setState({ models: ["a", "b", "c", "d"].map(model), config });
  assert.deepEqual(pinnedModels(s()), ["d", "a", "b"], "the main model first, and only installed ones");
  s().togglePinModel("a");
  assert.deepEqual(s().pinnedModelIds, ["d", "b"], "the others stay");
  s().togglePinModel("c");
  assert.deepEqual(pinnedModels(s()), ["d", "b", "c"]);
  assert.deepEqual(calls.at(-1), ["setUiState", "pinnedModelIds", ["d", "b", "c"]]);
  for (const id of ["d", "b", "c"]) s().togglePinModel(id);
  assert.deepEqual(pinnedModels(s()), [], "none is a choice, too");

  // Brought along from another Mac
  store.setState({ pinnedModelIds: ["gone", "b"] });
  assert.deepEqual(pinnedModels(s()), ["gone", "b"]);
  store.setState({ pinnedModelIds: ["gone", "gone too"] });
  assert.deepEqual(pinnedModels(s()), ["d", "a", "b"], "otherwise the sidebar would have no switch");
  store.setState({ models: [] });
  assert.deepEqual(pinnedModels(s()), ["gone", "gone too"], "LM Studio may only be closed");
});

test("a new chat takes the main model unless another one is loaded", () => {
  const models = (...loaded) =>
    ["a", "b", "main"].map((id) => ({ id, state: loaded.includes(id) ? "loaded" : "unloaded", reasoning_options: [] }));
  const first = (list, model = "main") => {
    store.setState({ models: [], selectedModelId: "", config: { main_model: { now: { model } } } });
    event("models_updated", list);
    return s().selectedModelId;
  };
  assert.equal(first(models()), "main");
  assert.equal(first(models("b")), "b", "that one answers at once");
  assert.equal(first(models("b", "main")), "main");
  assert.equal(first(models(), "gone"), "a");
  event("models_updated", models("b"));
  assert.equal(s().selectedModelId, "a", "a choice stays");
});

test("LM Studio that comes while the app is open is found", async () => {
  answers.getBootstrapState = () => ({ lms_env: { lms_path: "/lms" } });
  store.setState({ config: { provider_mode: "mock", auto_live: true }, lmsEnv: { lms_path: null } });
  event("settings_changed", { provider_mode: "live", auto_live: false });
  await settled();
  assert.equal(s().lmsEnv.lms_path, "/lms");
  assert.equal(s().config.provider_mode, "live");
});

test("the switches decide which model answers", async () => {
  const as = (states) => s().models.map((m) => ({ ...m, state: states[m.id] ?? m.state }));
  answers.unloadModel = (id) => as({ [id]: "unloaded" });
  answers.loadModel = (id) => as({ [id]: "loading" });
  store.setState({ config: { provider_mode: "live" } });

  await s().toggleModelLoaded("one");
  assert.equal(s().selectedModelId, "two", "the one that is still loaded");
  await s().toggleModelLoaded("one");
  assert.equal(s().selectedModelId, "two", "a loaded one stays chosen");
  event("models_updated", as({ one: "loaded" }));

  await s().toggleModelLoaded("one");
  await s().toggleModelLoaded("two");
  assert.equal(s().selectedModelId, "two", "nothing else is there");
  await s().toggleModelLoaded("one");
  assert.equal(s().selectedModelId, "one", "turning it on means using it");
});

test("typing doesn't bring back a model that was switched off", async () => {
  const warmed = () => calls.filter(([name]) => name === "warmModel").length;
  const only = (state) => [{ ...fresh.models[0], id: "solo", display_name: "solo", state, reasoning_options: [] }];
  answers.unloadModel = () => only("unloaded");
  store.setState({ models: only("loaded"), selectedModelId: "solo", config: { provider_mode: "live" } });
  await s().toggleModelLoaded("solo");
  type("a new thought");
  assert.equal(warmed(), 0);
  await s().sendPrompt("a new thought");
  s().startNewChat(null);
  s().setSelectedModelId("solo");
  type("");
  type("and another");
  assert.equal(warmed(), 1, "sending asked for it again");
});

test("a model unloaded in the menu bar hands over, and typing doesn't bring it back", async () => {
  const warmed = () => calls.filter(([name]) => name === "warmModel").length;
  const without = (id) => s().models.map((m) => (m.id === id ? { ...m, state: "unloaded" } : m));
  store.setState({ config: { provider_mode: "live" } });
  // The menu goes straight to the engine. The window gets the new list, and the model's name
  event("models_updated", without("one"));
  markModelTurnedOff("one");
  assert.equal(s().selectedModelId, "two");
  event("models_updated", without("two"));
  markModelTurnedOff("two");
  type("hello there");
  await settled();
  assert.equal(warmed(), 0);
});

test("a change in the settings leaves the others alone", async () => {
  const before = { provider_mode: "live", always_on_top: false, mcp_port: 8420 };
  store.setState({ config: before });
  answers.updateConfig = (now, change) => ({ ...now, ...change });
  await s().updateConfig({ mcp_port: 8421 });
  assert.deepEqual(calls.at(-1), ["updateConfig", before, { mcp_port: 8421 }], "only the port is new");
  // Changed in the menu bar
  event("settings_changed", { ...s().config, always_on_top: true });
  assert.deepEqual(s().config, { provider_mode: "live", always_on_top: true, mcp_port: 8421 });
});

test("a wide window has no drawer that Esc would have to close", () => {
  s().setSidebarOpen(true);
  assert.equal(s().sidebarOpen, false);
});

test("the shop asks again for another sorting, and says when it can't", async () => {
  const asked = () => calls.filter(([name]) => name === "searchModelShop").map(([, ...what]) => what);
  answers.searchModelShop = () => [{ id: "x/y" }];
  await s().fetchModelShop();
  await s().fetchModelShop();
  assert.deepEqual(asked(), [["lmstudio-community", "", false]], "known answers aren't asked for twice");
  s().setShopNewest(true);
  await s().fetchModelShop();
  assert.deepEqual(asked().at(-1), ["lmstudio-community", "", true]);
  answers.searchModelShop = () => Promise.reject("Hugging Face can't be reached. Is this Mac online?");
  await s().fetchModelShop(true);
  assert.deepEqual([s().shopModels, s().shopLoading], [[], false]);
  assert.match(s().shopError, /can't be reached/);
});

test("the shop's badge counts the chats, not only the files", async () => {
  const { shopFit } = await helper("memory");
  const item = { estimated_size_gb: 15.3, size_is_exact: true, needed_gb: 104.4, fits_with: null };
  const kind = (free, over = {}) => shopFit({ ...item, ...over }, free, 96).kind;
  assert.equal(kind(96), "blocked");
  assert.equal(kind(96, { fits_with: "it would fit with less." }), "warn");
  assert.equal(kind(50, { needed_gb: 69.8 }), "warn");
  assert.equal(kind(70, { needed_gb: 69.8 }), "fits");
  assert.match(shopFit({ ...item, needed_gb: 20, size_is_exact: false }, 96, 96).label, /~20\.0 GB/);
});

test("the shop asks again once a setting has changed what fits", async () => {
  const profile = { default_context_length: 65536, max_concurrent_streams: 3, metal_budget_gb: 96 };
  const config = (over) => ({ active_profile: "p", profiles: { p: { ...profile, ...over } } });
  answers = { searchModelShop: async () => [] };
  store.setState({ config: config({}), shopQuery: "fit" });
  const asked = () => calls.filter(([name]) => name === "searchModelShop").length;
  const before = asked();
  await store.getState().fetchModelShop();
  await store.getState().fetchModelShop();
  assert.equal(asked() - before, 1, "the second time it is known");
  store.setState({ config: config({ max_concurrent_streams: 2 }) });
  await store.getState().fetchModelShop();
  assert.equal(asked() - before, 2);
});

test("a winner needs more than luck", () => {
  assert.deepEqual([5, 6, 8, 10, 12, 14, 16, 18, 20].map(winsNeeded), [null, 6, 8, 9, 10, 12, 13, 14, 15]);

  const run = (model_id, mark, reasoning = null) => ({ model_id, mark, reasoning });
  const jobs = (many, a, b, level) =>
    Array.from({ length: many }, () => ({ runs: [run("a", a), run("b", b, level)] }));
  const say = (cases, others = ["a"]) => verdict(cases, "b", others, (id) => id.toUpperCase());
  assert.equal(say([]), null);
  assert.equal(
    say([...jobs(8, "right", "right"), ...jobs(1, "right", null)]),
    "first judge the answer that is left, then B and A can be compared."
  );
  const oneOnly = Array.from({ length: 9 }, () => ({ runs: [run("a", "right")] }));
  assert.equal(say(oneOnly), null, "the other hasn't answered");
  assert.equal(
    say([...jobs(3, "wrong", "right"), ...jobs(2, "right", "wrong"), ...jobs(5, "right", "right")]),
    "no clear winner yet between B and A: 3 jobs to 2, and 5 the same. Two equally good models get this far apart in 100 of 100 sets."
  );
  assert.equal(say(jobs(5, "wrong", "right")), "no clear winner yet between B and A: 5 jobs to 0. Two equally good models get this far apart in 6 of 100 sets.");
  assert.equal(
    say([...jobs(9, "wrong", "right"), ...jobs(1, "right", "wrong")]),
    "B is better than A: 9 jobs to 1."
  );
  assert.equal(say(jobs(6, "right", "wrong")), "A is better than B: 6 jobs to 0.");
  assert.match(say(jobs(9, "wrong", "right", "high")), /thought different amounts/);
  assert.match(say(jobs(6, "right", "wrong"), ["never tested", undefined]), /^A is better/);
  assert.equal(
    verdict(jobs(9, "wrong", "right", "high"), "b", ["a"], (id) => id, (id) => id === "a"),
    "b is better than a: 9 jobs to 0. How much a thinks can't be set, so that may differ."
  );
});

test("who fails jobs the other can do isn't better", () => {
  const right = (id) => ({ model_id: id, mark: "right", error: null, reasoning: null });
  const wrong = (id) => ({ ...right(id), mark: "wrong" });
  const failed = (id) => ({ ...right(id), mark: null, error: "too long" });
  const jobs = (many, a, b) => Array.from({ length: many }, () => ({ runs: [a, b] }));
  const say = (cases) => verdict(cases, "b", ["a"], (id) => id.toUpperCase());
  assert.equal(
    say([...jobs(6, wrong("a"), right("b")), ...jobs(14, right("a"), failed("b"))]),
    "no clear winner yet between B and A: 6 jobs to 0. B failed 14 jobs that A got right."
  );
  assert.equal(
    say([...jobs(9, wrong("a"), right("b")), ...jobs(1, right("a"), failed("b"))]),
    "B is better than A: 9 jobs to 0. B failed 1 job that A got right."
  );
  // A failure is no point for the other one
  assert.match(say([...jobs(5, right("a"), wrong("b")), ...jobs(9, right("a"), failed("b"))]), /^no clear/);
  assert.equal(say(jobs(14, right("a"), failed("b"))), "B and A can't be compared yet. B failed 14 jobs that A got right.");
  assert.equal(
    verdict(jobs(3, right("a"), failed("b")), "a", ["b"], (id) => id),
    "a and b can't be compared yet. b failed 3 jobs that a got right."
  );
  const high = { ...right("b"), reasoning: "high" };
  assert.match(say([...jobs(6, wrong("a"), right("b")), ...jobs(2, right("a"), high)]), /2 jobs left out/);
});

test("answers keep their quotes together and their formulas whole", () => {
  const html = (content) => renderToStaticMarkup(createElement(MarkdownBlock, { content }));
  // A model that is stuck on ">" doesn't freeze the window
  const stuck = html(">".repeat(20_000) + " end");
  assert.equal(stuck.match(/<blockquote/g).length, 8);
  assert.ok(stuck.includes("&gt;&gt;") && stuck.includes("end"));
  const quote = html("> first line\n> second *line*\n>\n> - a point\n\nafter");
  assert.equal(quote.match(/<blockquote/g).length, 1, quote);
  assert.match(quote, /<em>line<\/em>.*<li.*a point.*<\/blockquote>.*after/s);
  assert.equal(html("> one\n\ntext\n\n> two").match(/<blockquote/g).length, 2);
  for (const formula of ["$a^*$ and $b^*$", "$$x^* + y^*$$", "\\(a^*b^*\\)"]) {
    const shown = html(`So ${formula} are best`);
    assert.ok(shown.includes(`So ${formula} are best`), shown);
  }
  for (const formula of ["$$\nx^*+y^*\n- c^*\n> 0\n$$", "\\[\na^* b^*\n\\]", "$$\nstill being w^* written^*"]) {
    const shown = html(`So:\n${formula}`);
    assert.ok(shown.includes(formula.replace(">", "&gt;")) && !/<em>|<li|<blockquote/.test(shown), shown);
  }
  assert.match(html("- a point\n  $$\n  x^*+y^*\n  $$\n- next"), /<li>.*x\^\*\+y\^\*.*<\/li>.*<li>next/s);
  assert.match(html("$$\n\nand *this*"), /<em>this/);
  assert.match(html('It costs $3. Set `KEY="$TOKEN"` now'), /<code[^>]*>KEY=/);
  assert.match(html("Use $HOME, see [docs](https://a.b/c) and ($PATH)"), /<a /);
  assert.match(html('$HOME is **not** "$PWD" and *not* $5'), /<strong>not<\/strong>.*<em>not<\/em>/);
  assert.match(html("\\*args and *this*"), /\*args and <em>this<\/em>/);
  assert.match(html("from $5 to $10, *not* more"), /from \$5 to \$10, <em>not<\/em> more/);
  assert.match(html("`a\\*b` and **bold**"), /<code[^>]*>a\\\*b<\/code> and <strong>bold/);
});

test("text that wasn't sent is back after a restart, and nothing goes out by itself", async () => {
  store.setState({ initialized: true, primaryChatId: "A", composerChatId: "A" });
  type("for A");
  await s().openChat("B");
  type("for B");
  store.setState({
    waitingMessages: { B: { text: "waiting for B", files: [file("f")], model: "one", reasoning: null } },
  });
  await settled();
  const kept = calls.filter(([name, key]) => name === "setUiState" && key === "unsent").at(-1)[2];
  assert.deepEqual(kept, { A: "for A", B: "waiting for B\n\nfor B" });

  answers = {
    ...answers,
    getBootstrapState: () => ({
      models: [], chats: ["B", "A"].map((id) => chat(id)), config: { profiles: {} },
      ui_state: { primaryChatId: "B", unsent: { ...kept, gone: "x", "": "for a new one" } },
    }),
  };
  await opened.getState().bootstrap();
  await settled();
  assert.equal(opened.getState().composerDraft, "waiting for B\n\nfor B");
  assert.equal(opened.getState().parkedBoxes.A.draft, "for A");
  assert.equal(opened.getState().parkedBoxes[""].draft, "for a new one");
  assert.equal(opened.getState().parkedBoxes.gone, undefined, "its chat was deleted");
  assert.deepEqual(opened.getState().waitingMessages, {});
  assert.equal(sent().length, 0);
});

test("what is typed while the app starts joins what was kept", async () => {
  for (const [primary, starting] of [[null, startingAlone], ["B", startingInChat]]) {
    answers.getBootstrapState = () => ({
      models: [], chats: [chat("B")], config: { profiles: {} },
      ui_state: { primaryChatId: primary, unsent: { "": "kept", B: "for B" } },
    });
    const start = starting.getState().bootstrap();
    starting.getState().setComposerDraft("typed");
    await start;
    await settled();
    const { composerDraft, parkedBoxes } = starting.getState();
    assert.equal(primary ? parkedBoxes[""].draft : composerDraft, "kept\n\ntyped");
    assert.equal(primary ? composerDraft : parkedBoxes.B.draft, "for B");
  }
});

test("a refused model stays explained, and a search asks again after a while", async () => {
  answers.loadModel = () => Promise.reject("It would fit with 2 chats.");
  answers.listModels = () => s().models;
  store.setState({ models: s().models.map((m) => ({ ...m, state: "unloaded" })) });
  assert.equal(await s().toggleModelLoaded("one"), false);
  assert.match(s().notices.at(-1).message, /would fit with 2 chats/);

  answers.searchChats = () => [];
  const asked = () => calls.filter(([name]) => name === "searchChats").length;
  const now = Date.now;
  s().setSearchQuery("zebra");
  await settled();
  s().setSearchQuery("zebras");
  await settled();
  assert.equal(asked(), 1, "nothing has zebra, so nothing has zebras");
  Date.now = () => now() + 6000;
  s().setSearchQuery("zebras run");
  await settled();
  Date.now = now;
  assert.equal(asked(), 2);
  s().setSearchQuery("");
});

test("answers of an earlier version of a model don't count", () => {
  const run = (id, weights) => ({ model_id: id, weights, mark: "right", error: null, reasoning: null });
  const models = [{ id: "tune", weights: "v2" }, { id: "gguf", weights: null }];
  assert.equal(isEarlier(run("tune", "v1"), models), true);
  for (const [id, weights] of [["tune", "v2"], ["tune", null], ["gguf", "v1"], ["gone", "v1"]]) {
    assert.equal(isEarlier(run(id, weights), models), false, `${id} ${weights}`);
  }
  const cases = [{ id: "1", runs: [run("tune", "v1"), run("gguf", null)] }];
  assert.deepEqual(withoutEarlier(cases, models)[0].runs.map((r) => r.model_id), ["gguf"]);
});

test("a folder can have any name", () => {
  for (const name of ["Work", "Büro", "日本", "中国", "🎨", "🚀", "C++", "C#", "work"]) s().addCustomFolder(name);
  const folders = s().customFolders.slice(fresh.customFolders.length);
  assert.deepEqual(folders.map((f) => f.name), ["Work", "Büro", "日本", "中国", "🎨", "🚀", "C++", "C#"]);
  assert.equal(new Set(folders.map((f) => f.id)).size, 8);
  assert.deepEqual(folders.slice(0, 3).map((f) => f.id), ["work", "büro", "日本"]);
});

test("models keep their names while LM Studio is closed", () => {
  const id = "qwen/qwen4-35b-a3b-mlx";
  assert.equal(modelName([{ id, display_name: "Qwen4 35B" }], id), "Qwen4 35B");
  assert.equal(modelName([], id), "Qwen4 35B");
  // A new name counts, and one it never named is made readable or gets the words it was given
  assert.equal(modelName([{ id, display_name: "Qwen4 35B A3B" }], id), "Qwen4 35B A3B");
  assert.equal(modelName([], "someone/other-model-mlx"), "Other Model");
  assert.equal(modelName([], "someone/other-model-mlx", "The model"), "The model");
});

test("how much a model thinks is chosen for each and kept", async () => {
  const options = ["low", "medium", "high"];
  store.setState((now) => ({ models: now.models.map((m) => ({ ...m, reasoning_options: options })) }));
  s().setThinkingChoice("one", "low");
  s().setThinkingChoice("two", "high");
  assert.deepEqual(calls.at(-1), ["setUiState", "thinkingChoices", { one: "low", two: "high" }]);
  await s().openChat("A");
  for (const [model, reasoning] of [["one", "low"], ["two", "high"]]) {
    s().setSelectedModelId(model);
    type("hello");
    await s().sendPrompt("hello");
    assert.equal(sent().at(-1).reasoning, reasoning, model);
    status("A", "completed");
  }
  s().setThinkingChoice("one", null);
  assert.deepEqual(s().thinkingChoices, { two: "high" });
  // A level the model no longer offers is not sent
  store.setState((now) => ({ models: now.models.map((m) => ({ ...m, reasoning_options: [] })) }));
  assert.equal(thinkingFor(s(), "two", null), null);
});

test("an agent's chat goes on as the agent asked, unless the user chooses there", async () => {
  store.setState((now) => ({
    models: now.models.map((m) => ({ ...m, reasoning_options: ["low", "medium", "high"] })),
    chats: now.chats.map((c) => (c.id === "B" ? { ...c, origin: "claude" } : c)),
  }));
  await s().openChat("A");
  s().setThinkingChoice("one", "low");
  await s().openChat("B");
  const next = async (model) => {
    s().setSelectedModelId(model);
    await s().sendPrompt("and why?");
    status("B", "completed");
    return sent().at(-1).reasoning;
  };
  // The choice from the other chat would make the model read the agent's files again
  assert.equal(await next("one"), null);
  s().setThinkingChoice("one", "high");
  assert.equal(await next("one"), "high");
  s().setThinkingChoice("one", null);
  // Another model has read nothing yet
  await s().openChat("A");
  s().setThinkingChoice("two", "low");
  await s().openChat("B");
  assert.equal(await next("two"), "low");
});

/** Splits at the commas that aren't inside brackets */
const parts = (list) => {
  const found = [""];
  let depth = 0;
  for (const c of list) {
    depth += "([{<".includes(c) - ")]}>".includes(c);
    if (c === "," && depth === 0) found.push("");
    else found[found.length - 1] += c;
  }
  return found.map((part) => part.trim()).filter(Boolean);
};

test("the window calls commands the app has, with the names it expects", () => {
  const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
  const commands = new Map();
  const rust = read("../src-tauri/src/commands.rs");
  for (const m of rust.matchAll(/#\[tauri::command[^\]]*\]\s*pub (?:async )?fn (\w+)(?:<[^>]*>)?\(([\s\S]*?)\n?\)(?: ->| \{)/g)) {
    const own = parts(m[2]).filter((p) => !/State<|AppHandle|WebviewWindow|ipc::/.test(p));
    commands.set(m[1], own.map((p) => {
      const [name, kind] = p.split(/:(.*)/s);
      return [name.trim().replace(/^mut /, "").replace(/_(\w)/g, (_, c) => c.toUpperCase()), kind.trim().startsWith("Option<")];
    }));
  }
  const registered = read("../src-tauri/src/lib.rs");
  let seen = 0;
  for (const m of read("../src/api.ts").matchAll(/invoke(?:<[^(]*>)?\(\s*"(\w+)"\s*(?:,\s*\{([\s\S]*?)\}\s*)?[,)]/g)) {
    seen += 1;
    const expected = commands.get(m[1]);
    assert.ok(expected && registered.includes(`commands::${m[1]}`), `the app has no ${m[1]}`);
    const given = parts(m[2] ?? "").map((p) => p.split(":")[0].trim());
    const known = expected.map(([name]) => name);
    assert.deepEqual(given.filter((name) => !known.includes(name)), [], `${m[1]} doesn't know these`);
    const missing = expected.filter(([name, optional]) => !optional && !given.includes(name));
    assert.deepEqual(missing, [], `${m[1]} needs these too`);
  }
  assert.ok(seen > 60, `only ${seen} calls were found`);
});
