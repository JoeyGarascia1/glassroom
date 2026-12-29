import React, { useCallback, useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../../api";
import { modelName } from "../../lib/names";
import { reasoningChoices, reasoningLabel } from "../../lib/reasoning";
import { verdict } from "../../lib/verdict";
import { isEarlier, withoutEarlier } from "../../lib/versions";
import { useCockpitStore } from "../../store/useCockpitStore";
import type { Mark, Reasoning, TestCase, TestRun, TestSet } from "../../types";

/** Far more than any set of jobs, and still quick to read */
const LARGEST_IMPORT = 20_000_000;
const LEVELS: Reasoning[] = ["off", "low", "medium", "high"];
/** With 20 jobs, a model that gets 85% right instead of 70% is recognised in 1 of 10 sets, with 40
 *  in 1 of 3 (ADR-052) */
const ENOUGH_JOBS = 40;

/** The user's own jobs, to see what a new model makes of them. */
export const TestSetView: React.FC = () => {
  const { models, version, showToast, selectedModelId, isMock, config } = useCockpitStore(
    useShallow((s) => ({
      models: s.models,
      version: s.testSetVersion,
      showToast: s.showToast,
      selectedModelId: s.selectedModelId,
      isMock: s.config?.provider_mode === "mock",
      config: s.config,
    }))
  );
  const [tests, setTests] = useState<TestSet | null>(null);
  const [chosen, setChosen] = useState("");
  // Stays when another model is chosen, because both have to think the same amount
  const [level, setLevel] = useState<Reasoning | null>(null);
  // The button that was pressed once and asks before it throws answers away
  const [asked, setAsked] = useState<string | null>(null);
  /** Tests that had something to judge since the page was opened. They come first, and stay where
   *  they are once judged, so nothing moves away under the mouse */
  const toJudge = useRef(new Set<string>());

  const load = useCallback(
    () => api.getTestSet().then(setTests, (err) => showToast(String(err))),
    [showToast]
  );
  useEffect(() => void load(), [load, version]);

  const act = async (work: Promise<unknown>) => {
    try {
      await work;
    } catch (err) {
      showToast(String(err));
    }
    await load();
  };

  const importFile = async (file: File) => {
    if (file.size > LARGEST_IMPORT) return showToast(`${file.name} is too large to be a test set`);
    const { added, already_there } = await api.importTests(await file.text());
    const known = already_there > 0 ? `, ${already_there} were already there` : "";
    showToast(`${added} ${added === 1 ? "job" : "jobs"} added${known}`);
  };
  const importButton = <ImportButton onFile={(file) => void act(importFile(file))} />;

  if (!tests) return null;
  if (tests.cases.length === 0) {
    return (
      <div className="fe-empty-card">
        Your own jobs are the best test for a new model. Under the first answer in a chat, choose{" "}
        <strong>Save as test</strong>, whether the answer is right or wrong: with only the failures
        of today's model, others look better than they are. Aim for {ENOUGH_JOBS} or more, easy and hard
        ones. With fewer, even a clearly better model often gets no verdict. They stay on this Mac.
        <div className="setting-actions">{importButton}</div>
      </div>
    );
  }

  const model = models.find((m) => m.id === (chosen || selectedModelId)) ?? models[0];
  const { running } = tests;
  const comparing = withoutEarlier(tests.cases, models).filter((c) => !c.for_training);
  const earlier = tests.cases.flatMap((c) => c.runs).filter((r) => isEarlier(r, models)).length;
  const cantThink = !!model && level !== null && !reasoningChoices(model).includes(level);
  /** Runs all tests or one. Answers the user has judged are only replaced on a second press. */
  const runButton = (caseId: string | null, label: string) => {
    const key = `run ${caseId ?? "all"}`;
    const judged = (caseId === null ? comparing : tests.cases.filter((c) => c.id === caseId))
      .flatMap((c) => c.runs)
      .filter((r) => r.model_id === model?.id && r.mark && !isEarlier(r, models)).length;
    return (
      <button
        type="button"
        className="kbd-chip"
        disabled={!model || !!running || isMock || cantThink}
        title={isMock ? "Mock mode invents its answers. Switch to live mode first." : undefined}
        onClick={() => {
          if (!model) return;
          if (judged > 0 && asked !== key) return setAsked(key);
          setAsked(null);
          void act(api.runTests(model.id, caseId, level));
        }}
        onBlur={() => setAsked(null)}
      >
        {asked !== key
          ? label
          : judged === 1
            ? "Replace the answer you judged?"
            : `Replace ${judged} answers you judged?`}
      </button>
    );
  };
  for (const c of tests.cases) if (c.runs.some(isOpen)) toJudge.current.add(c.id);
  const first = [...toJudge.current];
  const place = (c: TestCase) => (toJudge.current.has(c.id) ? first.indexOf(c.id) : first.length);
  const ordered = [...tests.cases].sort((a, b) => place(a) - place(b));
  const nameOf = (id: string | null) =>
    id ? modelName(models, id, id) : "Unknown model";

  const cantSet = (id: string) => {
    const m = models.find((m) => m.id === id);
    return !!m?.supports_reasoning && reasoningChoices(m).length === 0;
  };
  const roles = [config?.main_model.now?.model, config?.bulk_model.now?.model];
  const said = model && !running && verdict(comparing, model.id, roles, nameOf, cantSet);

  return (
    <div className="test-set">
      <div className="stage-glass-card">
        <div className="setting-actions">
          <select
            className="setting-input"
            aria-label="Model to test"
            value={model?.id ?? ""}
            onChange={(e) => {
              setChosen(e.target.value);
              setAsked(null);
            }}
          >
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.display_name}
              </option>
            ))}
          </select>
          <select
            className="setting-input"
            aria-label="How much the model thinks"
            title="To compare two models, let both think the same amount"
            value={level ?? ""}
            onChange={(e) => {
              setLevel((e.target.value || null) as Reasoning | null);
              setAsked(null);
            }}
          >
            <option value="">Thinking: as each job asks</option>
            {LEVELS.map((l) => (
              <option key={l} value={l}>
                Thinking: {reasoningLabel(model, l)}
              </option>
            ))}
          </select>
          {running ? (
            <button type="button" className="kbd-chip" onClick={() => void act(api.stopTests())}>
              Stop
            </button>
          ) : (
            comparing.length > 0 &&
            runButton(null, comparing.length === 1 ? "Run the test" : `Run all ${comparing.length}`)
          )}
          {importButton}
          <button
            type="button"
            className="kbd-chip"
            title="Writes a file with every task, the text of its files and all answers"
            onClick={() =>
              void act(
                api.exportTests().then((name) => showToast(`Saved as ${name} in your Downloads`))
              )
            }
          >
            Export to Downloads
          </button>
        </div>
        <span className="setting-hint" role="status">
          {said && (
            <strong style={{ display: "block", marginBottom: 4, color: "var(--ink-primary)" }}>
              Verdict: {said}
            </strong>
          )}
          {!running && cantThink
            ? cantSet(model.id)
              ? `How much ${model.display_name} thinks can't be set. Choose "as each job asks".`
              : `${model.display_name} doesn't offer this amount of thinking. Choose one that both models have.`
            : !running
            ? "One job after the other. An answer with the same words as the right one counts by itself; you judge the rest."
            : running.waits_for
              ? `${running.waits_for === "memory" ? "Waiting until more memory is free" : "Waiting until another chat is done"}. ${running.at - 1} of ${running.total} done on ${nameOf(running.model_id)}.`
              : `Test ${running.at} of ${running.total} on ${nameOf(running.model_id)}`}
        </span>
        {comparing.length < ENOUGH_JOBS && (
          <span className="setting-hint">
            With fewer than {ENOUGH_JOBS} jobs, even a clearly better model often gets no verdict.
          </span>
        )}
        {earlier > 0 && (
          <span className="setting-hint">
            {earlier === 1 ? "1 answer is" : `${earlier} answers are`} from an earlier version of a
            model and {earlier === 1 ? "doesn't" : "don't"} count any more. Run the tests again.
          </span>
        )}
        {scores(comparing).map(({ id, right, wrong, open, failed, levels }) => (
          <div key={id} className="test-score">
            <strong>{nameOf(id)}</strong>
            <span>
              {right} right · {wrong} wrong{failed > 0 && ` · ${failed} failed`}
              {open > 0 && ` · ${open} for you to judge`} · of {comparing.length}
              {levels.size > 1
                ? " · different amounts of thinking"
                : [...levels].map((l) => l && ` · thinking ${l}`)}
            </span>
          </div>
        ))}
      </div>

      {ordered.map((c) => (
        <div key={c.id} className="stage-glass-card">
          <div className="test-task">{c.task}</div>
          {c.file_labels.map((label, at) => (
            <TestFile key={label} test={c.id} at={at} label={label} />
          ))}
          {c.context && <Answer label="Notes that came with it" text={c.context} />}
          <RightAnswer test={c} onSave={(text) => void act(api.setExpected(c.id, text))} />
          {c.answer.trim() && (
            <Answer label={`First answer, ${nameOf(c.model_id)}`} text={c.answer} />
          )}
          {c.runs.map((r) => (
            <Answer
              key={r.id}
              model={nameOf(r.model_id)}
              label={`${nameOf(r.model_id)}, ${(r.total_ms / 1000).toFixed(1)} s${r.reasoning ? `, thinking ${r.reasoning}` : ""}${isEarlier(r, models) ? ", an earlier version" : ""}`}
              text={r.answer}
              run={r}
              onMark={(mark) => void act(api.markTestRun(r.id, mark))}
            />
          ))}
          <div className="setting-actions">
            {runButton(c.id, "Run this one")}
            <select
              className="setting-input"
              aria-label="What this job is for"
              title="A model that was trained on a job knows its answer, so that job can't compare models any more"
              value={c.for_training ? "training" : "comparing"}
              onChange={(e) =>
                void act(api.useTestForTraining(c.id, e.target.value === "training"))
              }
            >
              <option value="comparing">For comparing models</option>
              <option value="training">For training</option>
            </select>
            <button
              type="button"
              className="kbd-chip"
              onClick={() => {
                if (asked !== c.id) return setAsked(c.id);
                setAsked(null);
                void act(api.deleteTest(c.id));
              }}
              onBlur={() => setAsked(null)}
            >
              {asked === c.id ? "Delete it and its answers?" : "Delete"}
            </button>
          </div>
        </div>
      ))}
    </div>
  );
};

const ImportButton: React.FC<{ onFile: (file: File) => void }> = ({ onFile }) => {
  const input = useRef<HTMLInputElement>(null);
  return (
    <>
      <button
        type="button"
        className="kbd-chip"
        title="Adds the jobs of a file like the one Export writes"
        onClick={() => input.current?.click()}
      >
        Import…
      </button>
      <input
        ref={input}
        type="file"
        accept=".jsonl"
        hidden
        onChange={(e) => {
          const file = e.target.files?.[0];
          // So the same file can be chosen again
          e.target.value = "";
          if (file) onFile(file);
        }}
      />
    </>
  );
};

/** A file of a job, as it was when the job was saved. Read only when it is opened */
const TestFile: React.FC<{ test: string; at: number; label: string }> = ({ test, at, label }) => {
  const [text, setText] = useState<string | null>(null);
  const read = async () => {
    try {
      const file = (await api.getTestFiles(test))[at];
      const from = file.lines?.[0] ?? 1;
      const lines = file.text.split("\n");
      const width = String(from + lines.length).length;
      setText(lines.map((line, i) => `${String(from + i).padStart(width)}  ${line}`).join("\n"));
    } catch (err) {
      setText(`It can't be read: ${String(err)}`);
    }
  };
  return (
    <details
      className="test-answer test-file"
      onToggle={(e) => (e.currentTarget.open ? text === null && void read() : setText(null))}
    >
      <summary className="shared-folder">{label}</summary>
      <pre>{text ?? "Reading…"}</pre>
    </details>
  );
};

/** An answer the user still has to judge */
const isOpen = (run: TestRun) => !run.error && !run.mark;

/** How each model did, the best one first. No answer at all is not a wrong one. */
function scores(cases: TestCase[]) {
  const none = { right: 0, wrong: 0, open: 0, failed: 0 };
  const all = new Map<string, { id: string; levels: Set<string | null> } & typeof none>();
  for (const run of cases.flatMap((c) => c.runs)) {
    const s = all.get(run.model_id) ?? { id: run.model_id, levels: new Set(), ...none };
    s.levels.add(run.reasoning);
    s[run.error ? "failed" : (run.mark ?? "open")] += 1;
    all.set(run.model_id, s);
  }
  return [...all.values()].sort((a, b) => b.right - a.right);
}

const RightAnswer: React.FC<{ test: TestCase; onSave: (text: string) => void }> = ({
  test,
  onSave,
}) => {
  const saved = test.expected ?? "";
  const [text, setText] = useState(saved);
  const unsaved = useRef<(() => void) | null>(null);
  useEffect(() => setText(saved), [saved]);
  useEffect(() => {
    unsaved.current = text === saved ? null : () => onSave(text);
  });
  // ⌘N and the like take the page away without a click elsewhere
  useEffect(() => () => unsaved.current?.(), []);
  return (
    <label className="test-expected">
      <span className="setting-label">Right answer</span>
      <textarea
        className="setting-input"
        rows={3}
        value={text}
        placeholder={
          test.for_training
            ? "The whole answer, word for word as a model should give it"
            : "What a good answer says"
        }
        onChange={(e) => setText(e.target.value)}
        onBlur={() => {
          unsaved.current?.();
          unsaved.current = null;
        }}
      />
    </label>
  );
};

const Answer: React.FC<{
  label: string;
  text: string;
  model?: string;
  run?: TestRun;
  onMark?: (mark: Mark | null) => void;
}> = ({ label, text, model, run, onMark }) => (
  // Closes by itself once it is judged
  <details className="test-answer" open={!!run && isOpen(run)}>
    <summary>
      <span>{label}</span>
      {run && !run.error && (run.mark ? <em className={run.mark}>{run.mark}</em> : <em>not judged</em>)}
      {run?.error && <em className="wrong">failed</em>}
    </summary>
    <pre>{run?.error ? `${run.error}\n\n${text}`.trim() : text}</pre>
    {run && onMark && !run.error && (
      <div className="setting-actions">
        {(["right", "wrong"] as const).map((mark) => (
          <button
            key={mark}
            type="button"
            className={`copy-response-btn mark-btn ${mark}`}
            aria-pressed={run.mark === mark}
            aria-label={`${mark === "right" ? "Right" : "Wrong"}: ${model}`}
            onClick={() => onMark(run.mark === mark ? null : mark)}
          >
            {mark === "right" ? "Right" : "Wrong"}
          </button>
        ))}
      </div>
    )}
  </details>
);
