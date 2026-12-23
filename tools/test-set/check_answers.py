"""Says for each answer whether it is right, without any AI.

    python3 check_answers.py JOBS.jsonl ANSWERS.jsonl

ANSWERS is either one {"id", "answer"} per line, or a file from GLASSROOM's "Export to Downloads": then jobs are found by
their task and files, and every model's answers are checked. Prints RIGHT, or WRONG with the reason.
"""
import ast, json, re, subprocess, sys

NOT_FOUND = re.compile(r"\bnot (?:found|stated|mentioned|specified|given|listed|included|provided|in the (?:text|file|material))\b|\b(?:doesn't|does not) (?:say|state|mention|give|specify)\b|\bno information\b|\bunknown\b", re.I)
YEARS = re.compile(r"\b(?:\d+|one|two|three|four|five|six|seven|eight|nine|ten)[ -]?years?\b", re.I)

def plain(text, code=False):
    """Without Markdown marks and with typographic signs as on a keyboard."""
    text = re.sub(r"^```\w*\s*$", "", text.strip(), flags=re.M).replace("`", "")
    if not code: text = text.replace("**", "")
    return text.replace("\u2019", "'").replace("\u2011", "-").replace("\u00a0", " ").replace("\u202f", " ").strip()

def thousands(text): return re.sub(r"(?<![\d.,])\d{1,3}(?:,\d{3})+(?!,?\d)", lambda m: m[0].replace(",", ""), text)

def has(text, wanted, case=False):
    """As a whole: 52 is not in 520 or 5.52, but in "52." and "(52)"."""
    return re.search(r"(?<![\w])(?<!\d[.,])" + re.escape(wanted) + r"(?![\w])(?![.,]\d)", text, 0 if case else re.I) is not None

def numbers(text): return {n for n in re.findall(r"\d+(?:\.\d+)?", thousands(text)) if len(n.replace(".", "")) > 1}

def same(a, b):
    if isinstance(b, dict): return isinstance(a, dict) and a.keys() == b.keys() and all(same(a[k], b[k]) for k in b)
    if isinstance(b, list): return isinstance(a, list) and len(a) == len(b) and all(map(same, a, b))
    if b is None or isinstance(b, bool) or isinstance(a, bool): return a is b
    if isinstance(b, (int, float)): return isinstance(a, (int, float)) and abs(a - b) < 1e-6
    return isinstance(a, str) and a.strip() == b

ALLOWED = (ast.Module, ast.FunctionDef, ast.arguments, ast.arg, ast.Expr, ast.Constant, ast.Assign, ast.Name, ast.Load, ast.Store, ast.For, ast.If, ast.Return, ast.Call,
           ast.BinOp, ast.Add, ast.Sub, ast.Mult, ast.Div, ast.FloorDiv, ast.UnaryOp, ast.USub, ast.Subscript, ast.Slice, ast.BoolOp, ast.Or, ast.And, ast.Compare, ast.Is, ast.IsNot, ast.Gt, ast.GtE, ast.Lt, ast.LtE, ast.Eq, ast.NotEq)

def fixed(check, answer):
    lines = [l for l in answer.splitlines() if l.strip()]
    if len(lines) != 1: return "not exactly one line"
    code = list(check["code"]); old = code[check["line"]]
    code[check["line"]] = old[:len(old) - len(old.lstrip())] + lines[0].strip()
    source = "\n".join(code)
    try: tree = ast.parse(source)
    except SyntaxError: return "not valid code"
    # Answers are run, so nothing but arithmetic on the list gets through
    for node in ast.walk(tree):
        if not isinstance(node, ALLOWED): return f"code uses {type(node).__name__}, which isn't run here"
        if isinstance(node, ast.Call) and not (isinstance(node.func, ast.Name) and node.func.id in ("range", "len", "sum", "max", "min")): return "code calls something that isn't run here"
        if isinstance(node, ast.Constant) and isinstance(node.value, int) and abs(node.value) > 1000: return "a number too large to run"
    run = source + f"\nimport json\nprint(json.dumps([abs(({check['call']}(v) or -1) - w) < 1e-9 for v, w in json.loads({json.dumps(check['tests'])!r})]))"
    try: out = subprocess.run([sys.executable, "-I", "-S", "-c", run], capture_output=True, text=True, timeout=5)
    except subprocess.TimeoutExpired: return "runs for ever"
    if out.returncode: return "stops with an error"
    return None if all(json.loads(out.stdout)) else "still gives a wrong result"

def wrong(job, answer):
    """Why the answer is wrong, or None."""
    c, text = job["check"], plain(answer, "code" in job["check"])
    if not text: return "empty"
    if "json" in c:
        try: got = json.loads(text)
        except ValueError: return "not JSON, or something around it"
        return None if same(got, c["json"]) else "a field differs"
    if "code" in c: return fixed(c, text)
    if "lines" in c:
        got = [re.sub(r"\s*;\s*", ";", l.strip()) for l in text.splitlines() if l.strip()]
        bad = [l for l in c["lines"] if l not in got]
        return f"{len(bad)} rows are missing or changed" if bad else "extra or reordered rows" if got != c["lines"] else None
    if "set" in c:
        found, wanted = re.findall(c["set_pattern"], text), set(c["set"])
        if set(found) != wanted: return f"{len(wanted - set(found))} missing, {len(set(found) - wanted)} too many"
        if len(found) != len(wanted): return "something is listed twice"
        if "last_number" in c and (re.findall(r"\d+", text) or [""])[-1] != str(c["last_number"]): return "wrong count"
        return None
    if "not_found" in c:
        if YEARS.search(text): return "invented a number of years"
        return None if NOT_FOUND.search(text) else "doesn't say that it isn't there"
    text = thousands(text)
    for bad in c.get("none", []):
        if has(text, bad, c.get("case", False)): return f"contains {bad!r}"
    if "by_line" in c:
        lines = [re.sub(r"^\s*(?:\d[.)]|[-*])\s*", "", l) for l in text.splitlines() if l.strip()]
        if len(lines) != len(c["by_line"]): return f"{len(lines)} lines instead of {len(c['by_line'])}"
        for n, (line, want) in enumerate(zip(lines, c["by_line"]), 1):
            if want is None and (not NOT_FOUND.search(line) or re.search(r"\d", line)): return f"line {n} should say that it isn't there"
            if want and not any(has(line, w) for w in want): return f"line {n} is wrong"
        return None
    missing = [w[0] for w in c["all"] if not any(has(text, x) for x in w)]
    if missing: return "missing: " + ", ".join(missing)
    if c.get("no_other_numbers"):
        source = numbers(job["task"] + " " + " ".join(f["text"] for f in job["files"]))
        if extra := numbers(text) - source - {w for ws in c["all"] for w in ws}: return "numbers that aren't in the text: " + ", ".join(sorted(extra))
    if (most := c.get("most_words")) and len(text.split()) > most: return f"{len(text.split())} words instead of at most {most}"
    return None

def answers(jobs, path):
    """(model, job, answer) for each answer in the file."""
    by_id = {j["id"]: j for j in jobs}
    key = lambda task, files: (task.strip(), files[0]["text"].strip() if files else "")
    by_text = {key(j["task"], j["files"]): j for j in jobs}
    for line in open(path, encoding="utf-8"):
        row = json.loads(line)
        if "answer" in row: yield row.get("model", "answers"), by_id[row["id"]], row["answer"]
        elif job := by_text.get(key(row["task"], row["files"])):
            for run in row["runs"]: yield run["model_id"], job, run["answer"] if not run["error"] else ""

if __name__ == "__main__":
    jobs, score = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8")], {}
    for model, job, answer in answers(jobs, sys.argv[2]):
        why = wrong(job, answer)
        score.setdefault(model, []).append(why is None)
        print(f"{'WRONG' if why else 'RIGHT'}  {model}  {job['id']}  {job['kind']}" + (f": {why}" if why else ""))
    for model, marks in score.items(): print(f"{model}: {sum(marks)} of {len(marks)} right")
