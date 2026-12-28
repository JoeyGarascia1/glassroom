"""Two models, the same jobs, no names. Reads a file from GLASSROOM's "Export to Downloads".

    python3 blind_pairs.py make EXPORT.jsonl OLD_MODEL NEW_MODEL OUT_FOLDER [--jobs JOBS.jsonl]
    python3 blind_pairs.py score OUT_FOLDER LETTERS

"make" writes compare.html, to be opened in a browser, and key.json, which says who is who and isn't shown to the judge.
The page ends with a row of letters (L, R, S). "score" turns them into an answer. With --jobs, starter jobs that a script
can check are decided by the script and don't appear on the page.
"""
import argparse, html, json, random, sys
from math import comb
from pathlib import Path

def need(n):
    """Wins needed among n jobs with a winner, so that a model that is no better passes at most 1 time in 40."""
    return next((k for k in range(n // 2 + 1, n + 1) if sum(comb(n, i) for i in range(k, n + 1)) / 2 ** n <= 0.025), None)

def verdict(new, old, same):
    n = new + old
    line = f"New model better: {new}. Old model better: {old}. Same: {same}."
    if (k := need(n)) and new >= k: return f"{line} SWITCH: {k} of {n} were needed."
    if new - old >= 3: return f"{line} OPEN: compare 20 more jobs and count all of them together."
    return f"{line} KEEP the old model."

def pairs(rows, old, new, rng):
    """(row, left answer, right answer, which side is new), and what was left out."""
    out, left_out = [], []
    for row in rows:
        if row.get("use_for") == "training": continue
        by = {r["model_id"]: r for r in row["runs"]}
        a, b = by.get(old), by.get(new)
        if not a or not b or a["error"] or b["error"]: left_out.append(row["id"]); continue
        side = rng.choice("LR")
        out.append((row, *((b["answer"], a["answer"]) if side == "L" else (a["answer"], b["answer"])), side))
    rng.shuffle(out)
    return out, left_out

PAGE = """<!doctype html><meta charset="utf-8"><title>Which answer is better?</title><style>
body{font:16px/1.5 system-ui;max-width:1200px;margin:2rem auto;padding:0 1rem}pre{white-space:pre-wrap;background:#8881;padding:1rem;margin:0;border-radius:8px}
.two{display:grid;grid-template-columns:1fr 1fr;gap:1rem}section{margin:3rem 0}button{font:inherit;padding:.5rem 1rem;margin:1rem .5rem 0 0}button.on{background:#06c;color:#fff}</style>
<h1>Which answer is better?</h1><p>The sides are mixed. Choose <b>Same</b> if you would be equally happy with both.</p>%s
<h2 id="end"></h2><script>
const s=[...document.querySelectorAll("section")],got=s.map(()=>"");
s.forEach((e,i)=>e.querySelectorAll("button").forEach(b=>b.onclick=()=>{got[i]=b.dataset.v;e.querySelectorAll("button").forEach(x=>x.className=x===b?"on":"");
const open=got.filter(x=>!x).length;document.getElementById("end").textContent=open?open+" to go":"Done. Give Claude these letters: "+got.join("")}))</script>"""

def section(n, row, left, right):
    e = html.escape
    names = ", ".join(e(f["name"]) for f in row["files"])
    known = f"<p>What a good answer says:</p><pre>{e(row['right_answer'])}</pre>" if row["right_answer"] else ""
    notes = f"<p>Notes that came with it:</p><pre>{e(row['context'])}</pre>" if row.get("context") else ""
    return (f"<section><h2>Job {n}</h2><pre>{e(row['task'])}</pre>{notes}{f'<p>With {names}</p>' if names else ''}{known}<div class=two><div><h3>Left</h3><pre>{e(left)}</pre></div>"
            f"<div><h3>Right</h3><pre>{e(right)}</pre></div></div><button data-v=L>Left</button><button data-v=S>Same</button><button data-v=R>Right</button></section>")

if __name__ == "__main__":
    p = argparse.ArgumentParser(); sub = p.add_subparsers(dest="what", required=True)
    m = sub.add_parser("make"); [m.add_argument(x) for x in ("export", "old", "new", "out")]; m.add_argument("--jobs")
    s = sub.add_parser("score"); s.add_argument("out"); s.add_argument("letters")
    a = p.parse_args(); out = Path(a.out)
    if a.what == "make":
        rows, count, shown = [json.loads(l) for l in open(a.export, encoding="utf-8")], {"new": 0, "old": 0, "same": 0}, []
        found, left_out = pairs(rows, a.old, a.new, random.SystemRandom())
        checks = {}
        if a.jobs:
            from check_answers import wrong
            checks = {(j["task"], j["files"][0]["text"].strip()): j for j in map(json.loads, open(a.jobs, encoding="utf-8"))}
        for row, left, right, side in found:
            job = checks.get((row["task"], row["files"][0]["text"].strip() if row["files"] else ""))
            if job:
                l, r = wrong(job, left) is None, wrong(job, right) is None
                count["same" if l == r else "new" if (l and side == "L") or (r and side == "R") else "old"] += 1
            elif left.split() == right.split(): count["same"] += 1
            else: shown.append((row, left, right, side))
        out.mkdir(parents=True, exist_ok=True)
        (out / "compare.html").write_text(PAGE % "".join(section(n, *x[:3]) for n, x in enumerate(shown, 1)), encoding="utf-8")
        (out / "key.json").write_text(json.dumps({"sides": [x[3] for x in shown], "decided": count}))
        print(f"{len(shown)} jobs to judge in {out / 'compare.html'}, {sum(count.values())} decided by the script, {len(left_out)} left out because an answer is missing or failed")
    else:
        key, letters = json.loads((out / "key.json").read_text()), a.letters.strip().upper()
        if len(letters) != len(key["sides"]) or set(letters) - set("LRS"): sys.exit(f"{len(key['sides'])} letters are needed, each L, R or S")
        c = key["decided"]
        for got, side in zip(letters, key["sides"]): c["same" if got == "S" else "new" if got == side else "old"] += 1
        print(verdict(c["new"], c["old"], c["same"]))
