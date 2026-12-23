"""Quote checker, standard library only. Deterministic: looks quotes up, judges nothing."""
import re, difflib, bisect
from collections import defaultdict

TR = {ord(a): b for a, b in {'“':'"','”':'"','„':'"','‘':"'",'’':"'",'–':'-','—':'-','−':'-','‑':'-','\u00a0':' ','\u202f':' ','\u200b':''}.items()}
def norm(s): return re.sub(r'\s+', ' ', s.translate(TR).replace('< |', '<|').replace('**', '').replace('`', '')).strip()

NUMPFX = re.compile(r'^(?:[Ll]ines?\s*)?\d{1,7}\s*(?:[:|)\t]|\.\s|-\s)\s*')
PATHPFX = re.compile(r'^\S*[\w)]\.[A-Za-z]{1,5}:\d+(?::\d+)?:?\s*')
BULLET = re.compile(r'^\s*(?:[-*•+]|\d{1,3}[.)])\s+')
ELL = re.compile(r'\s*(?:\[\s*)?(?:\.\.\.|…)(?:\s*\])?\s*')

class Source:
    """All files of a job. One long whitespace-normalised text per file, with the line of each position."""
    def __init__(s, files):
        s.files = []
        s.words = defaultdict(set)
        s.lines = []
        for name, first, text in files:
            buf, starts, nos, pos = [], [], [], 0
            for i, l in enumerate(text.splitlines()):
                n = norm(l)
                if not n: continue
                starts.append(pos); nos.append(first + i); buf.append(n); pos += len(n) + 1
                k = len(s.lines); s.lines.append((name, first + i, n))
                for w in set(re.findall(r'\w{3,}', n)): s.words[w].add(k)
            s.files.append((name, ' '.join(buf), starts, nos))
    def find(s, q):
        for name, t, starts, nos in s.files:
            i = t.find(q)
            while i >= 0:
                j = i + len(q)
                # "5 ms" is not a quote of "15 ms"
                cut = (q[0].isalnum() and i and t[i-1].isalnum()) if q[0].isdigit() else False
                cut = cut or (q[-1].isdigit() and j < len(t) and t[j].isdigit())
                if not cut: return name, nos[bisect.bisect_right(starts, i) - 1]
                i = t.find(q, i + 1)
    def pieces(s, parts):
        for name, t, starts, nos in s.files:
            i = t.find(parts[0])
            while i >= 0:
                at, end, ok = i, i + len(parts[0]), True
                for p in parts[1:]:
                    j = t.find(p, end, end + 600)
                    if j < 0: ok = False; break
                    end = j + len(p)
                if ok: return name, nos[bisect.bisect_right(starts, at) - 1]
                i = t.find(parts[0], i + 1)
    def nearest(s, q, floor=.8):
        """The most similar single line, by shared words first."""
        ws = [w for w in set(re.findall(r'\w{3,}', q)) if w in s.words]
        ws.sort(key=lambda w: len(s.words[w]))
        score = defaultdict(float)
        for w in ws[:12]:
            if len(s.words[w]) > 4000: continue
            for k in s.words[w]: score[k] += 1
        best = (0, None)
        for k, _ in sorted(score.items(), key=lambda x: -x[1])[:25]:
            line = s.lines[k][2]
            # a quote may be a part of a longer line: compare with the best window
            sm = difflib.SequenceMatcher(None, line, q, autojunk=False)
            got = sum(b.size for b in sm.get_matching_blocks() if b.size > 1)
            r = got / max(len(q), 1)
            if len(line) < len(q): r = 2 * got / (len(q) + len(line))
            if r > best[0]: best = (r, s.lines[k])
        return best if best[0] >= floor else None

def variants(q):
    """What the same quote can look like without what the model put around it."""
    q = norm(q); seen = []
    def add(x):
        x = x.strip()
        if x and x not in seen: seen.append(x)
    add(q)
    for f in (lambda x: BULLET.sub('', x), lambda x: re.sub(r'^[`"\'*]+|[`"\'*]+$', '', x),
              lambda x: PATHPFX.sub('', x), lambda x: NUMPFX.sub('', x),
              lambda x: re.sub(r'[.,;:]$', '', x), lambda x: x.replace('**', '').replace('`', ''),
              lambda x: re.sub(r'^[`"\'*]+|[`"\'*]+$', '', x)):
        for x in list(seen): add(f(x))
    return seen

def look(src, q, marked):
    vs = [v for v in variants(q) if len(v) >= 8]
    for v in vs:
        at = src.find(v)
        if at: return 'found', at
    for v in vs:
        if ELL.search(v):
            parts = [p for p in ELL.split(v) if len(p) >= 6]
            if parts and src.pieces(parts): return 'found', src.pieces(parts)
    if not vs: return None
    near = src.nearest(min(vs, key=len) if len(vs) > 1 else vs[0])
    if near: return 'differs', near[1]
    return ('not found', None) if marked else None

def quotes(answer, min_marked=16, min_line=25):
    """(text, marked) for everything in an answer that looks like a quote."""
    out, fence = [], False
    for raw in answer.splitlines():
        if raw.strip().startswith('```'): fence = not fence; continue
        l = raw.strip()
        if not l: continue
        if fence or l.startswith('>'):
            t = re.sub(r'^(>\s*)+', '', l)
            if len(t) >= min_marked: out.append((t, True))
            continue
        spans = [m for m in re.findall(r'`([^`]+)`', l)] + re.findall(r'[“"]([^“”"]{%d,})[”"]' % min_marked, l)
        spans = [x for x in spans if len(x) >= min_marked and ' ' in x.strip()]
        out += [(x, True) for x in spans]
        if not spans and len(l) >= min_line: out.append((l, False))
    return out

def check(answer, files):
    src = files if isinstance(files, Source) else Source(files)
    res = {'found': [], 'differs': [], 'not found': []}
    for q, marked in quotes(answer):
        r = look(src, q, marked)
        if r: res[r[0]].append((q, r[1]))
    return res


def final(answer, src):
    """The rule proposed in the report. `>` lines are promises: found, differs or not found.
    Any other line outside code blocks is mentioned if it is in the file, or almost."""
    res = {'found': [], 'differs': [], 'not found': []}
    fence = False
    for raw in answer.splitlines():
        l = raw.strip()
        if l.startswith('```'): fence = not fence; continue
        m = l.startswith('>')
        q = re.sub(r'^(>\s*)+', '', l)
        if len(q) < (12 if m else 25): continue
        r = look(src, q, m)
        if not r: continue
        if r[0] == 'differs' and not m:
            v = min((x for x in variants(q) if len(x) >= 8), key=len); line = r[1][2]
            if fence or difflib.SequenceMatcher(None, line, v, autojunk=False).ratio() < .92: continue
        res[r[0]].append((q, r[1]))
    return res
