import json, random, subprocess, sys, tempfile
from pathlib import Path
from blind_pairs import pairs, verdict, need
r = random.Random(7)
assert (need(20), need(12), need(16), need(5)) == (15, 10, 13, None)
def trial(chance_new, pull_left, mixed):
    """20 jobs. In half of them the answers are equally good and the judge takes the left one this often."""
    new = old = 0
    for _ in range(20):
        side = r.choice("LR") if mixed else "L"             # not mixed: the new model always stands on the left
        better = "same" if r.random() < .5 else "new" if r.random() < chance_new else "old"
        if better == "same": pick = "L" if r.random() < pull_left else "R"; better = "new" if pick == side else "old"
        new, old = new + (better == "new"), old + (better == "old")
    return "SWITCH" in verdict(new, old, 0)
for pull in (.5, .7, .9):
    f = lambda mixed: sum(trial(.5, pull, mixed) for _ in range(20000)) / 20000
    print(f"model no better, judge takes the left one of two equal answers {pull:.0%} of the time: passes {f(False):.1%} if new is always left, {f(True):.1%} if mixed")
# The whole way, with an export made up from the starter jobs plus 8 of "the user's own"
from make_jobs import make
jobs = make(1); d = Path(tempfile.mkdtemp())
run = lambda m, a: {"model_id": m, "answer": a, "error": None}
rows = [{**j, "runs": [run("old", j["right_answer"] if i % 2 else "nonsense"), run("new", j["right_answer"])]} for i, j in enumerate(jobs)]
rows += [{"id": f"own{i}", "task": f"Own job {i} <b>", "files": [], "right_answer": None, "runs": [run("old", f"old {i}"), run("new", f"new {i}")]} for i in range(8)]
rows.append({"id": "failed", "task": "x", "files": [], "right_answer": None, "runs": [run("old", "a"), {**run("new", ""), "error": "no answer"}]})
(d / "e.jsonl").write_text("".join(json.dumps(x) + "\n" for x in rows)); (d / "j.jsonl").write_text("".join(json.dumps(x) + "\n" for x in jobs))
sh = lambda *a: subprocess.run([sys.executable, "blind_pairs.py", *map(str, a)], capture_output=True, text=True).stdout.strip()
print(sh("make", d / "e.jsonl", "old", "new", d / "out", "--jobs", d / "j.jsonl"))
page, key = (d / "out/compare.html").read_text(), json.loads((d / "out/key.json").read_text())
assert "<b>" not in page.split("<section>")[1] and "key" not in page and page.count("<section>") == 8 and key["decided"] == {"new": 6, "old": 0, "same": 6}
print(sh("score", d / "out", "".join(key["sides"]))); print(sh("score", d / "out", "S" * 8)); print(sh("score", d / "out", "".join("R" if s == "L" else "L" for s in key["sides"])))
# Jobs for training are left out of comparisons, and only they become examples
import convert
assert convert.check_instructions("../../crates/glass-core/src/runner/mod.rs")
mine = {"id": "mine", "task_written_by": "me", "task": "Why?", "context": "Notes", "files": [{"name": "/a.log (lines 3-9)", "text": "x"}], "right_answer": "So.", "use_for": "training", "runs": rows[0]["runs"]}
assert pairs([mine], "old", "new", r) == ([], [])
assert convert.user_message(mine) == '<file path="/a.log" lines="3-9">\nx\n</file>\n\n<context>\nNotes\n</context>\n\nWhy?'
sheet = {"name": "/a.xlsx (lines 3-9)", "text": "x", "part_of": 'Sheet A, first row: "Item" | Price'}
assert convert.header(sheet) == """<file path="/a.xlsx" lines="3-9" part_of="Sheet A, first row: 'Item' | Price">"""
def turn(rows, *more):
    (d / "t.jsonl").write_text("".join(json.dumps(x) + "\n" for x in rows))
    out = subprocess.run([sys.executable, "convert.py", d / "t.jsonl", d / "examples", *more], capture_output=True, text=True)
    assert out.returncode == 0, out.stderr
    lines = [json.loads(x)["messages"] for x in (d / "examples/train.jsonl").read_text().splitlines()]
    return out.stdout, lines, json.loads((d / "examples/train.json").read_text())
low = ("--model", "qwen4", "--level", "low"); question = convert.user_message(mine)
mine |= {"runs": [], "first_answer": {"model": "q", "text": "so.", "thinking": "Because x.", "thinking_level": "low"}}
said, lines, how = turn([mine, {**mine, "id": "compare", "use_for": "comparing"}, {**mine, "id": "old", "use_for": None}], *low)
assert said.startswith("1 to train, 0 to check on the way, 2 left out"), said
assert lines == [[{"role": "user", "content": question}, {"role": "assistant", "content": "So.", "reasoning_content": "Because x."}]]
assert how["dataset_config"] == {"chat_template_kwargs": {"reasoning_effort": "low"}} and how["train_on_completions"] and how["max_seq_length"] == 24000
# Muse gets its level with every example
_, lines, how = turn([mine], "--model", "muse", "--level", "low")
assert lines[0][0] == {"role": "system", "content": "Reasoning strength: 8."} and lines[0][2]["reasoning_content"] and how["dataset_config"] == {}
# The thinking behind a wrong answer never comes with the right one; a later answer that was right brings its own
wrong = {**mine, "first_answer": {**mine["first_answer"], "text": "No."}}
later = {"model_id": "q", "answer": "So it is.", "error": None, "mark": "right", "thinking": "x, so.", "thinking_level": "low"}
assert "is missing" in turn([wrong], *low)[0]
assert turn([wrong], "--model", "qwen4", "--level", "off")[1] == [[{"role": "user", "content": question}, {"role": "assistant", "content": "So."}]]
for row in [{**wrong, "runs": [later]}, {**wrong, "right_answer": None, "runs": [{**later, "mark": "wrong", "thinking": "no"}, later]}]:
    assert turn([row], *low)[1][0][1] == {"role": "assistant", "content": "So it is.", "reasoning_content": "x, so."}
assert "thought at high, not at low" in turn([{**wrong, "runs": [{**later, "thinking_level": "high"}]}], *low)[0]
assert "is missing" in turn([{**wrong, "runs": [later]}], *low, "--only-from", "another")[0]
# Another level that would keep more is named
high = [{**mine, "id": str(i), "first_answer": {**mine["first_answer"], "thinking_level": "high"}} for i in range(2)]
assert "With --level high it would be 2 instead of 1" in turn([mine, *high], *low)[0]
assert "With --level" not in turn([mine, *high], "--model", "qwen4", "--level", "high")[0]
# Spoken tasks are the user's own, an agent's aren't
said, lines, _ = turn([{**mine, "task_written_by": "voice"}, {**mine, "id": "agent", "task_written_by": "claude"}], *low)
assert len(lines) == 1 and "its maker's rules apply" in said
assert subprocess.run([sys.executable, "convert.py", d / "t.jsonl", d / "x", "--model", "muse", "--level", "off"], capture_output=True).returncode == 2
print("examples keep the thinking that belongs to them")
