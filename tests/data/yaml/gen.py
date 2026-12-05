"""Writes the expected values of tests/data/yaml (test yaml_matches_reference).

    python3 gen.py YAML_TEST_SUITE_DATA PAT_RUNNER

suite/: the cases of the yaml-test-suite (https://github.com/yaml/yaml-test-suite,
data-2022-01-17 release; MIT licence, suite/LICENSE) that a Json value can
hold. ID.yaml is the case's in.yaml; ID.json its in.json, one document a
line as json.dumps writes it, keys sorted and integral floats as ints
(in.json does not always keep the YAML's order, and writes 450.00 as
450); ID.error, for a case the suite marks as an
error or that holds a sequence or a mapping as a key, the message std.yaml
gives (PAT_RUNNER: a program printing `== path` then each document's
json_dumps or `ERROR: message`, given `core` and the paths).

files/: our own YAML files. NAME.json is the YAML 1.2
core reading: PyYAML's events (its parser) typed by the core schema's
regular expressions, merge keys as PyYAML merges them, a key written as
json.dumps writes a key; NAME.pyyaml.json is yaml.safe_load's value, for the
files PyYAML loads. Needs PyYAML (6.0.4 wrote these).
"""
import sys, json, re, datetime
import yaml

CORE = 'tag:yaml.org,2002:'
INT10 = re.compile(r'[-+]?[0-9]+\Z')
INT8 = re.compile(r'0o[0-7]+\Z')
INT16 = re.compile(r'0x[0-9a-fA-F]+\Z')
FLOAT = re.compile(r'[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?\Z')
INF = re.compile(r'[-+]?(\.inf|\.Inf|\.INF)\Z')
NAN = re.compile(r'(\.nan|\.NaN|\.NAN)\Z')
I64 = 2**63

def num(v):
    if isinstance(v, int) and not isinstance(v, bool) and not (-I64 <= v < I64):
        return float(v)
    return v

def core_resolve(s):
    if s in ('', '~', 'null', 'Null', 'NULL'): return None
    if s in ('true', 'True', 'TRUE'): return True
    if s in ('false', 'False', 'FALSE'): return False
    if INT10.match(s): return num(int(s))
    if INT8.match(s): return num(int(s[2:], 8))
    if INT16.match(s): return num(int(s[2:], 16))
    if FLOAT.match(s): return float(s)
    if INF.match(s): return float('-inf') if s[0] == '-' else float('inf')
    if NAN.match(s): return float('nan')
    return s

def key_text(k):
    if isinstance(k, (dict, list)): raise ValueError('collection key')
    return json.loads(json.dumps({k: 0}))  # json.dumps's key text
def ktext(k):
    return next(iter(key_text(k)))

class CoreBuilder:
    def __init__(self, events):
        self.ev = events; self.i = 0; self.anchors = {}
    def next(self):
        e = self.ev[self.i]; self.i += 1; return e
    def peek(self): return self.ev[self.i]
    def node(self):
        e = self.next()
        if isinstance(e, yaml.AliasEvent):
            return json.loads(json.dumps(self.anchors[e.anchor])), False
        if isinstance(e, yaml.ScalarEvent):
            merge = False
            if e.tag is None:
                if e.implicit[0]:
                    v = core_resolve(e.value); merge = e.value == '<<'
                else:
                    v = e.value
            elif e.tag == '!':
                v = e.value
            elif e.tag.startswith(CORE):
                n = e.tag[len(CORE):]
                if n == 'str': v = e.value
                elif n == 'merge': v = e.value; merge = True
                elif n in ('null', 'bool', 'int', 'float'):
                    r = core_resolve(e.value)
                    if n == 'null' and r is None: v = r
                    elif n == 'bool' and isinstance(r, bool): v = r
                    elif n == 'int' and isinstance(r, int) and not isinstance(r, bool): v = r
                    elif n == 'float' and isinstance(r, (int, float)) and not isinstance(r, bool): v = float(r)
                    else: raise ValueError('bad tagged scalar')
                elif n in ('map', 'seq', 'set', 'omap', 'pairs'): raise ValueError('collection tag on scalar')
                else: v = e.value
            else:
                v = e.value
            if e.anchor: self.anchors[e.anchor] = v
            return v, merge
        if isinstance(e, yaml.SequenceStartEvent):
            out = []
            while not isinstance(self.peek(), yaml.SequenceEndEvent):
                out.append(self.node()[0])
            self.next()
            if e.anchor: self.anchors[e.anchor] = out
            return out, False
        if isinstance(e, yaml.MappingStartEvent):
            own = {}; merges = []
            while not isinstance(self.peek(), yaml.MappingEndEvent):
                k, m = self.node(); v = self.node()[0]
                if m: merges.append(v)
                else: own[ktext(k)] = v
            self.next()
            out = {}
            for mv in merges:
                if isinstance(mv, dict): out.update(mv)
                elif isinstance(mv, list):
                    for sub in reversed(mv):
                        if not isinstance(sub, dict): raise ValueError('merge')
                        out.update(sub)
                else: raise ValueError('merge')
            out.update(own)
            if e.anchor: self.anchors[e.anchor] = out
            return out, False
        raise ValueError('unexpected event %r' % e)

def core_docs(text):
    evs = list(yaml.parse(text, Loader=yaml.CSafeLoader if hasattr(yaml, 'CSafeLoader') else yaml.SafeLoader))
    docs = []; i = 0
    while i < len(evs):
        if isinstance(evs[i], yaml.DocumentStartEvent):
            b = CoreBuilder(evs); b.i = i + 1
            docs.append(b.node()[0])
            i = b.i
        i += 1
    return docs

def py_docs(text):
    out = []
    for d in yaml.load_all(text, Loader=yaml.CSafeLoader):
        out.append(json.loads(json.dumps(d, default=lambda o: (_ for _ in ()).throw(ValueError('nonjson')))))
    return out

def show(f, text):
    try:
        return [json.dumps(d) for d in f(text)]
    except (yaml.YAMLError, ValueError, KeyError, RecursionError, TypeError) as ex:
        return ['ERROR ' + type(ex).__name__ + ' ' + str(ex).replace('\n', ' ')[:200]]


def ints(v):
    # in.json writes 450.00 as 450: an integral float as an int, both sides
    if isinstance(v, float) and v == v and abs(v) < 2**63 and v == int(v): return int(v)
    if isinstance(v, list): return [ints(x) for x in v]
    if isinstance(v, dict): return {k: ints(x) for k, x in v.items()}
    return v

def lines(docs, sort_keys=False):
    return ''.join(json.dumps(d, sort_keys=sort_keys) + '\n' for d in docs)

def run_pat(runner, paths):
    import subprocess
    out = subprocess.run([runner, 'core'] + paths, capture_output=True, text=True, check=True).stdout
    res = {}; cur = None
    for l in out.split('\n'):
        if l.startswith('== '): cur = l[3:]; res[cur] = []
        elif cur and l: res[cur].append(l)
    return res

def suite(data, runner):
    import os, shutil
    os.makedirs('suite', exist_ok=True)
    cases = sorted(d for d, _, fs in os.walk(data) if 'in.yaml' in fs)
    errs = []
    for c in cases:
        name = os.path.relpath(c, data).replace('/', '-')
        if os.path.exists(os.path.join(c, 'error')):
            errs.append((c, name))
        elif os.path.exists(os.path.join(c, 'in.json')):
            shutil.copyfile(os.path.join(c, 'in.yaml'), 'suite/%s.yaml' % name)
            dec = json.JSONDecoder(); t = open(os.path.join(c, 'in.json'), encoding='utf-8').read(); i = 0; docs = []
            while True:
                while i < len(t) and t[i] in ' \t\r\n': i += 1
                if i >= len(t): break
                v, i = dec.raw_decode(t, i); docs.append(v)
            open('suite/%s.json' % name, 'w').write(lines([ints(d) for d in docs], sort_keys=True))
        else:
            errs.append((c, name))
    got = run_pat(runner, [os.path.join(c, 'in.yaml') for c, _ in errs])
    for c, name in errs:
        g = got[os.path.join(c, 'in.yaml')]
        if not os.path.exists(os.path.join(c, 'error')) and not (g and 'a sequence or a mapping' in g[-1]):
            continue  # valid, no JSON form, read: no reference to check it with
        assert g and g[-1].startswith('ERROR: '), (c, g)
        shutil.copyfile(os.path.join(c, 'in.yaml'), 'suite/%s.yaml' % name)
        open('suite/%s.error' % name, 'w').write(g[-1][len('ERROR: '):] + '\n')

def files():
    import glob
    for p in sorted(glob.glob('files/*.yaml') + glob.glob('files/*.yml')):
        stem = p.rsplit('.', 1)[0]
        text = open(p, encoding='utf-8').read()
        open(stem + '.json', 'w').write(lines(core_docs(text)))
        try:
            want = lines(py_docs(text))
        except (yaml.YAMLError, ValueError):
            continue
        open(stem + '.pyyaml.json', 'w').write(want)

if __name__ == '__main__':
    suite(sys.argv[1], sys.argv[2])
    files()
