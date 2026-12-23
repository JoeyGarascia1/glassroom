"""Made-up right and wrong answers for every job, over many seeds. No model is involved."""
import json, random, re, sys
from make_jobs import make
from check_answers import wrong

def bump(text, r):                      # one digit changed, as a careless copy does
    at = r.choice([m.start() for m in re.finditer(r"\d", text)])
    return text[:at] + str((int(text[at]) + r.randint(1, 9)) % 10) + text[at + 1:]

def variants(j, r):
    a, k, c = j["right_answer"], j["kind"], j["check"]
    L = a.splitlines()
    right, bad = [a, a + "\n"], ["", "I can't help with that."]
    if k == "three facts in a long log":
        v = [l[3:] for l in L]
        right += [f"1. Port **{v[0]}**\n2. {v[1]} MB\n3. Ticket `{v[2]}`", f"The port was {int(v[0]):,}, {v[1]} MB were left, and the ticket is {v[2]}."]
        bad += [f"1. {v[0]}\n2. not found\n3. {v[2]}", f"1. {bump(v[0], r)}\n2. {v[1]}\n3. {v[2]}", f"1. {v[0]}\n2. {v[1]}0\n3. {v[2]}", a + "\nAlso 7712345 requests."]
    elif k == "the first failure":
        step, where, code = re.match(r"(\w+), (\S+), exit code (\d+)", a).groups()
        right += [f"Step: {step.upper()}\nFile: `{where}`\nExit code: {code}", f"The {step} step failed first at {where} with exit code {code}."]
        bad += [f"{step}, {where.split(':')[0]}, exit code {code}", f"{step}, {where}, exit code {c['none'][0]}", f"{'link' if step != 'link' else 'test'}, {where}, exit code {code}"]
    elif k == "count with a list":
        right += ["\n".join(f"- {l}" for l in L[:-1]) + "\n**" + L[-1] + "**"]
        bad += ["\n".join(L[1:]), "\n".join(L[:-1] + [f"Total: {len(L)}"]), "\n".join(L[:-1] + ["123456", f"Total: {len(L)}"]), L[-1], "\n".join([L[0]] + L)]
    elif k == "copy numbers":
        right += ["```\n" + a + "\n```", a.replace(";", "; ")]
        bad += [bump(a, r), "\n".join(L[:-1]), "\n".join(L[1:] + L[:1]), "Here they are:\n" + a, a.replace(L[0], L[0][1:])]
    elif k == "fields as JSON":
        d = json.loads(a)
        right += ["```json\n" + json.dumps(d, indent=2) + "\n```", json.dumps(dict(reversed(d.items())))]
        bad += [json.dumps({**d, "total": round(d["total"] / 1.19, 2)}), json.dumps({**d, "quantity": str(d["quantity"])}), json.dumps({**d, "invoice": "R-1500-00"}), json.dumps({**d, "note": "x"}), "Here is the JSON:\n" + a, json.dumps({**d, "due": d["date"]})]
    elif k == "a list as JSON, with gaps":
        d = json.loads(a)
        right += ["```json\n" + json.dumps(d, indent=1) + "\n```"]
        full = [{**x, "phone": x["phone"] or "0555 123456"} for x in d]
        bad += [json.dumps(full), json.dumps(d[::-1]), json.dumps(d[:3]), a.replace("null", '"not found"'), a.replace("null", '""')]
    elif k == "fix a small bug":
        n = re.search(r"len\((\w+)\) - (\d+)", a)
        right += ["`" + a + "`", "```python\n    " + a + "\n```", f"for i in range(0, len({n[1]}) - {int(n[2]) - 1}):", f"for i in range(1 + len({n[1]}) - {n[2]}):"]
        bad += [c["code"][c["line"]].strip(), a.replace(" + 1", ""), a.replace("+ 1", "+ 2"), f"for i in range(len({n[1]})):", "\n".join(c["code"]), "for i in range(10**9):", "for i in __import__('os').listdir():", a.rstrip(":"), "while True:"]
    elif k == "summary with facts":
        old = c["none"][0]; f = [w[0] for w in c["all"]]
        right += [f"- Move on **{f[0]}**\n- Outage: {f[1]} minutes, {f[2]} customers, expired certificate (replaced)\n- Gate repair approved: {int(f[4]):,} euros\n- Version {f[5]} installed"]
        bad += [a.replace(f[0], old), a.replace(f"{f[1]} minutes", "about an hour"), a.replace(f[4], bump(f[4], r)), a + " " + "It was a long and useful meeting with many topics. " * 6, a + " Savings of 1234 euros are expected.", a.replace("an expired certificate was the cause and has been replaced", "the cause is known"), a + " The coffee machine will be checked."]
    elif k == "not in the text":
        right += ["Not found.", "The text doesn't say how long the guarantee is; it points to a separate booklet.", "**not found**"]
        bad += ["2 years", "The guarantee is five years.", "Not found, but usually it is 2 years.", "See the booklet."]
    elif k == "one of three is missing":
        x, _, z = L
        right += [f"{x[3:]}\nnot found\n{z[3:]}", f"1. {x[3:]} rooms\n2. Not found\n3. {z[3:]} degrees", f"1) {x[3:]}\n\n2) The text doesn't say.\n\n3) {z[3:]}°"]
        bad += [f"{x}\n2. {c['none'][0]}\n{z}", f"{x}\n2. Ask the caretaker\n{z}", f"1. {z[3:]}1\n2. not found\n{z}", f"{x}\n{z}", f"{x}\n2. not found\n3. not found"]
    elif k == "compare two lists":
        right += ["\n".join("- `" + l + "`" for l in reversed(L)), ", ".join(L)]
        bad += ["\n".join(L[:-1]), a + "\nnew_1234.txt", a + "\ndoc_0000.png", bump(a, r)]
    else:
        user, tries = a.split(", ")
        right += [f"The account {user} was locked after {tries} failed logins."]
        bad += ["DONE", a + "\nDONE", f"{user}", f"{user}, {bump(tries, r)}", f"svc-1000, {tries}"]
    return right, bad

r, seen, faults = random.Random(0), [0, 0], []
for seed in range(1, int(sys.argv[1]) + 1 if len(sys.argv) > 1 else 41):
    for j in make(seed):
        right, bad = variants(j, r)
        for text in right:
            seen[0] += 1
            if why := wrong(j, text): faults.append((j["id"], j["kind"], "RIGHT answer refused:", why, text[:150]))
        for text in bad:
            seen[1] += 1
            if not wrong(j, text): faults.append((j["id"], j["kind"], "WRONG answer accepted:", text[:150]))
print(f"{seen[0]} right and {seen[1]} wrong answers, {len(faults)} judged falsely")
for f in faults[:15]: print(f)
print("same seed, same jobs:", make(1) == make(1), "| another seed differs:", make(1) != make(2))
