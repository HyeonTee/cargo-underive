#!/usr/bin/env python3
"""Prototype of cargo-underive and the oracle for its fixtures. Development tool, not shipped.

    underive_proto.py search ROOT [--all-public]   run the search of ADR-0001/0002 on a workspace
    underive_proto.py oracle FIXTURE...            check each fixture's unused.txt by brute force

`search` removes every candidate derive, compiles, restores what the errors point to, and
repeats. It edits the files under ROOT and puts them back, so run it on a clean checkout.

`oracle` does not read compiler errors. It removes the derives listed in unused.txt and
expects the fixture to compile, then removes each remaining candidate on its own and
expects the fixture not to compile.

The source is scanned with regular expressions, which is enough for the fixtures and for
ordinary code. The real tool uses `syn`.
"""
import collections, json, os, re, subprocess, sys, time

STD = {'Debug', 'Clone', 'Copy', 'PartialEq', 'Eq', 'PartialOrd', 'Ord', 'Hash', 'Default'}
SERDE = {'Serialize', 'Deserialize'}
CAND = STD | SERDE
REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# The lints are capped as the real tool caps them (ADR-0005), so that a fixture with
# `#![deny(warnings)]` compiles once a derive is gone and its import is left unused.
KNOWN_WARNINGS = {}
ENV = dict(os.environ, CARGO_TARGET_DIR=os.path.join(REPO, 'target', 'proto'), RUSTFLAGS='--cap-lints warn')


def last(path):
    return path.strip().split('::')[-1]


def mask(src):
    """Blank out comments, string literals and char literals, keeping every offset."""
    out = list(src); i = 0; n = len(src)
    def blank(a, b):
        for k in range(a, b):
            if out[k] != '\n': out[k] = ' '
    while i < n:
        c = src[i]
        if src.startswith('//', i):
            j = src.find('\n', i); j = n if j < 0 else j
            blank(i, j); i = j
        elif src.startswith('/*', i):
            j = src.find('*/', i); j = n if j < 0 else j + 2
            blank(i, j); i = j
        elif c == 'r' and re.match(r'r#*"', src[i:i + 12]) and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == '_')):
            hashes = len(re.match(r'r(#*)"', src[i:i + 12]).group(1))
            end = src.find('"' + '#' * hashes, i + 2 + hashes); end = n if end < 0 else end + 1 + hashes
            blank(i, end); i = end
        elif c == '"':
            j = i + 1
            while j < n and src[j] != '"': j += 2 if src[j] == '\\' else 1
            blank(i + 1, min(j, n)); i = j + 1
        elif c == "'":
            m = re.match(r"'(\\.[^']*|[^'\\])'", src[i:i + 12])
            if m: blank(i, i + m.end()); i += m.end()
            else: i += 1
        else: i += 1
    return ''.join(out)


def match_close(s, i, open_c, close_c):
    """s[i] is open_c. Return the offset after its matching close_c."""
    depth = 0
    while i < len(s):
        if s[i] == open_c: depth += 1
        elif s[i] == close_c:
            depth -= 1
            if depth == 0: return i + 1
        i += 1
    return len(s)


class Ty:
    """One `#[derive(...)]` attribute and the type it is on."""
    def __init__(self):
        self.file = self.name = None
        self.derive_span = None
        self.traits = []       # as written, e.g. 'serde::Serialize'
        self.helpers = []      # (kind, start, end)
        self.public = False
        self.line = 0


ITEM = re.compile(r'(pub(?:\s*\([^)]*\))?\s+)?(struct|enum|union)\s+([A-Za-z_]\w*)')


def scan_file(path, src):
    code = mask(src); out = []
    for m in re.finditer(r'#\[derive\(([^\]]*?)\)\]', code, re.S):
        i = m.end()
        while True:
            while i < len(code) and code[i].isspace(): i += 1
            if code.startswith('#[', i): i = match_close(code, i + 1, '[', ']')
            else: break
        km = ITEM.match(code, i)
        if not km: continue                      # in a macro definition, or not on a type
        t = Ty(); t.file = path; t.name = km.group(3); t.derive_span = (m.start(), m.end())
        t.public = bool(km.group(1)) and '(' not in km.group(1)
        t.line = src.count('\n', 0, m.start()) + 1
        t.traits = [x.strip() for x in m.group(1).split(',') if x.strip()]
        k = km.end()
        while k < len(code) and code[k] not in '{(;': k += 1
        if k < len(code) and code[k] == '{': end = match_close(code, k, '{', '}')
        elif k < len(code) and code[k] == '(':
            end = match_close(code, k, '(', ')'); semi = code.find(';', end); end = semi + 1 if semi >= 0 else end
        else: end = k + 1
        start = code.rfind('\n', 0, m.start()) + 1   # attributes above the derive belong to the item too
        while start > 0:
            prev = code.rfind('\n', 0, start - 1) + 1
            line = src[prev:start].strip()
            if line.startswith('#[') or line.startswith('///'): start = prev
            else: break
        for hm in re.finditer(r'#\[(serde|default)\b', code[start:end]):
            a = start + hm.start(); b = match_close(code, a + 1, '[', ']')
            if hm.group(1) == 'default' and code[a:b] != '#[default]': continue
            t.helpers.append((hm.group(1), a, b))
        out.append(t)
    return out


def load(root):
    files = {}; types = []
    for d, dirs, fs in os.walk(root):
        dirs[:] = [x for x in dirs if x not in ('target', 'fixed', '.git')]
        for f in fs:
            if f.endswith('.rs'):
                p = os.path.join(d, f); s = open(p).read(); files[p] = s; types += scan_file(p, s)
    return files, types


def library_files(package_dir):
    """The files of the package's library: `src/lib.rs` and the modules it declares."""
    found, todo = set(), [os.path.join(package_dir, 'src', 'lib.rs')]
    while todo:
        p = todo.pop()
        if p in found or not os.path.exists(p): continue
        found.add(p)
        base = os.path.dirname(p)
        if os.path.basename(p) not in ('lib.rs', 'mod.rs', 'main.rs'):
            base = os.path.join(base, os.path.basename(p)[:-3])
        for m in re.finditer(r'^\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+(\w+)\s*;', open(p).read(), re.M):
            todo += [os.path.join(base, m.group(1) + '.rs'), os.path.join(base, m.group(1), 'mod.rs')]
    return found


def closed_crate(path):
    """ADR-0003: `publish = false`, or a file that is not part of the package's library."""
    d = os.path.dirname(path)
    while len(d) > 1:
        manifest = os.path.join(d, 'Cargo.toml')
        if os.path.exists(manifest) and '[package]' in open(manifest).read():
            if re.search(r'^publish\s*=\s*false', open(manifest).read(), re.M): return True
            return os.path.abspath(path) not in library_files(os.path.abspath(d))
        d = os.path.dirname(d)
    return False


def candidates(types, all_public=False):
    """ADR-0003: public types are candidates only where nothing outside the workspace can use them."""
    out = set()
    sources = '\n'.join(mask(open(f).read()) for f in sorted({t.file for t in types}))
    derefs = set(re.findall(r'\bDeref\s+for\s+(?:\w+::)*(\w+)', sources))
    for i, t in enumerate(types):
        if t.public and not all_public and not closed_crate(t.file): continue
        # ADR-0014: another derive may read the serde attributes; a deref target may answer.
        shared = any(h[0] == 'serde' for h in t.helpers) and any(last(tr) not in CAND for tr in t.traits)
        for tr in t.traits:
            if shared and last(tr) in ('Serialize', 'Deserialize'): continue
            if t.name in derefs and last(tr) not in ('Copy', 'Eq', 'Default', 'Deserialize'): continue
            if last(tr) in CAND: out.add((i, tr))
    return out


def render(files, types, removed):
    """Write the files with the derives in `removed` (and their helper attributes) taken out."""
    edits = collections.defaultdict(list)
    for idx, t in enumerate(types):
        gone = {tr for (i, tr) in removed if i == idx}
        if not gone: continue
        keep = [tr for tr in t.traits if tr not in gone]
        src = files[t.file]; a, b = t.derive_span
        def whole_line(a, b):
            s = src.rfind('\n', 0, a) + 1; e = b
            while e < len(src) and src[e] in ' \t': e += 1
            if not src[s:a].strip() and e < len(src) and src[e] == '\n': return s, e + 1
            return a, e
        if keep: edits[t.file].append((a, b, '#[derive(%s)]' % ', '.join(keep)))
        else: edits[t.file].append((*whole_line(a, b), ''))
        kept = {last(x) for x in keep}
        for kind, ha, hb in t.helpers:
            if (kind == 'serde' and not kept & SERDE) or (kind == 'default' and 'Default' not in kept):
                edits[t.file].append((*whole_line(ha, hb), ''))
    for p, src in files.items():
        out = src
        for a, b, rep in sorted(edits.get(p, []), reverse=True): out = out[:a] + rep + out[b:]
        if open(p).read() != out: open(p, 'w').write(out)


def restore_files(files):
    for p, s in files.items():
        if open(p).read() != s: open(p, 'w').write(s)


def check(root):
    """Compile in each check configuration: the default features, and all features when the
    workspace has any. The first that fails ends it."""
    t0 = time.time()
    configurations = [[]]
    for d, dirs, fs in os.walk(root):
        dirs[:] = [x for x in dirs if x not in ('target', 'fixed', '.git')]
        if 'Cargo.toml' in fs and re.search(r'^\[features\]', open(os.path.join(d, 'Cargo.toml')).read(), re.M):
            configurations = [[], ['--all-features']]
    errs = []
    for extra in configurations:
        p = subprocess.run(['cargo', 'check', '--workspace', '--all-targets', '--message-format=json'] + extra,
                           cwd=root, capture_output=True, text=True, env=ENV)
        for line in p.stdout.split('\n'):
            if not line.startswith('{'): continue
            m = json.loads(line)
            if m.get('reason') == 'compiler-message' and m['message']['level'] == 'error':
                errs.append((m['target']['name'], m['message']))
        if p.returncode != 0:
            return False, errs, time.time() - t0
        # ADR-0008: a compile with a warning the unchanged workspace does not have fails.
        # The first compile of a workspace is of the unchanged one.
        seen = set(); warnings = collections.Counter(); by_key = {}
        for line in p.stdout.split('\n'):
            if not line.startswith('{') or line in seen: continue
            seen.add(line); m = json.loads(line)
            if m.get('reason') != 'compiler-message': continue
            d = m['message']; code = (d.get('code') or {}).get('code')
            if d['level'] != 'warning' or not code or code == 'unused_imports': continue
            where = [sp['file_name'] for sp in d['spans'] if sp['is_primary']]
            k = (where[0] if where else '', code, d['message']); warnings[k] += 1; by_key[k] = (m['target']['name'], d)
        known = KNOWN_WARNINGS.setdefault((root, tuple(extra)), warnings)
        new = warnings - known
        if new:
            return False, [by_key[k] for k in new], time.time() - t0
    # ADR-0007: `cargo check` does not compile doc tests. The oracle runs them, which the
    # real tool avoids; a doc test that does not compile says so in its output.
    if any('```' in open(os.path.join(d, f)).read()
           for d, dirs, fs in os.walk(root) if 'target' not in d.split(os.sep) and 'fixed' not in d.split(os.sep)
           for f in fs if f.endswith('.rs')):
        for extra in configurations:
            p = subprocess.run(['cargo', 'test', '--doc', '--workspace', '--no-fail-fast', '--color', 'never'] + extra,
                               cwd=root, capture_output=True, text=True, env=ENV)
            if "Couldn't compile the test." in p.stdout or 'could not compile' in p.stderr:
                text = p.stdout + p.stderr
                errs.append(('doc tests', {'message': text, 'code': None, 'children': [], 'spans': []}))
                return False, errs, time.time() - t0
    return True, errs, time.time() - t0


# --- attribution (ADR-0002) -------------------------------------------------------------

def blob(d):
    texts = [d['message']] + [c['message'] for c in d['children']]
    for sp in d['spans']:
        if sp.get('label'): texts.append(sp['label'])
    for c in d['children']:
        for sp in c['spans']:
            if sp.get('suggested_replacement'): texts.append(sp['suggested_replacement'])
            if sp.get('label'): texts.append(sp['label'])
    return '\n'.join(texts)


def names_in(expr, known):
    return {w for w in re.findall(r'[A-Za-z_]\w*', expr) if w in known}


def attribute(d, known):
    b = blob(d); found = set()
    def add(type_expr, trait):
        for n in names_in(type_expr, known): found.add((n, last(trait)))
    for ty, trs in re.findall(r'annotating `([^`]+)` with `#\[derive\(([^)]*)\)\]`', b):
        for tr in trs.split(','): add(ty, tr)
    for ty, tr in re.findall(r'the trait bound `([^`]+?): ([\w:]+)', b): add(ty, tr)
    for ty, tr in re.findall(r"`([^`]+)` doesn't implement `([\w:]+)`", b): add(ty, tr)
    for tr, ty in re.findall(r'the trait `([\w:]+)(?:<[^`]*>)?` is not implemented for `([^`]+)`', b): add(ty, tr)
    m = re.search(r'named `\w+` found for (?:struct|enum|union|reference|type) `([^`]+)`', b)
    if m:
        for tr in re.findall(r'candidate #\d+: `([\w:]+)`', b): add(m.group(1), tr)
    for ty in re.findall(r'has type `([^`]+)`, which does not implement the `Copy` trait', b): add(ty, 'Copy')
    return {(n, t) for n, t in found if t in CAND}


def attribute_loose(d, known):
    """Every candidate trait and every known type the error mentions, in all combinations."""
    b = blob(d)
    traits = set(re.findall(r'\b(%s)\b' % '|'.join(sorted(CAND, key=len, reverse=True)), b))
    tys = set()
    for quoted in re.findall(r'`([^`]+)`', b): tys |= names_in(quoted, known)
    return {(n, t) for n in tys for t in traits}


# --- search -----------------------------------------------------------------------------

def search(root, all_public=False, quiet=False):
    files, types = load(root)
    byname = collections.defaultdict(list)
    for i, t in enumerate(types): byname[t.name].append(i)
    cands = candidates(types, all_public); removed = set(cands); known = set(byname)
    say = (lambda *a: None) if quiet else print
    say(f'derive attributes: {len(types)}, derives: {sum(len(t.traits) for t in types)}, candidates: {len(cands)}')
    rounds = 0; stuck = False
    try:
        ok, errs, _ = check(root)
        if not ok: raise SystemExit(f'{root}: does not compile as it is')
        while True:
            rounds += 1
            render(files, types, removed)
            ok, errs, secs = check(root)
            say(f'round {rounds}: {len(errs)} errors, {secs:.1f}s, removed {len(removed)}')
            if ok: break
            restored = set(); tiers = collections.Counter()
            for _, d in errs:
                def hits(pairs):
                    return {(i, tr) for (n, t) in pairs for i in byname[n] for tr in types[i].traits
                            if last(tr) == t and (i, tr) in removed}
                hit = hits(attribute(d, known)); tier = 'precise'
                if not hit: hit = hits(attribute_loose(d, known)); tier = 'loose'
                if hit: tiers[tier] += 1; restored |= hit
                else:
                    tiers['unattributed'] += 1
                    say('   unattributed:', (d.get('code') or {}).get('code'), d['message'][:110])
            say('  ', dict(tiers), 'restored', len(restored))
            if not restored:
                # ADR-0002 calls for bisection here. The prototype restores everything left
                # in the crates that have errors, which is correct but coarse.
                stuck = True
                bad = {os.path.dirname(sp['file_name']) for _, d in errs for sp in d['spans']}
                restored = {(i, tr) for (i, tr) in removed
                            if any(os.path.relpath(types[i].file, root).startswith(b.split('/src')[0]) for b in bad)}
                say('   nothing attributed: restoring', len(restored), 'candidates near the errors')
                if not restored: restored = set(removed)
            removed -= restored
    finally:
        restore_files(files)
    unused = sorted((os.path.relpath(types[i].file, root), types[i].name, last(tr)) for i, tr in removed)
    return unused, len(cands), rounds, stuck


def cmd_search(argv):
    root = os.path.abspath(argv[0]); unused, total, rounds, stuck = search(root, '--all-public' in argv)
    for f, name, tr in unused: print(f'{f} {name} {tr}')
    print(f'\n{len(unused)} of {total} candidates unused, {rounds} rounds' + (', fell back' if stuck else ''))


# --- oracle -----------------------------------------------------------------------------

def read_list(path):
    if not os.path.exists(path): return set()
    return {tuple(l.split()) for l in open(path).read().split('\n') if l.strip() and not l.startswith('#')}


def oracle(root):
    files, types = load(root); cands = candidates(types); problems = []
    key = lambda c: (os.path.relpath(types[c[0]].file, root), types[c[0]].name, last(c[1]))
    expected = read_list(os.path.join(root, 'unused.txt'))
    missed = read_list(os.path.join(root, 'known-missed.txt'))
    bykey = collections.defaultdict(set)
    for c in cands: bykey[key(c)].add(c)
    for e in sorted(expected - set(bykey)): problems.append(f'unused.txt names a derive that is not a candidate: {" ".join(e)}')
    for e in sorted(missed - expected): problems.append(f'known-missed.txt entry is not in unused.txt: {" ".join(e)}')
    unused = {c for c in cands if key(c) in expected}
    try:
        if not check(root)[0]: return ['does not compile as it is']
        render(files, types, unused)
        ok, errs, _ = check(root)
        if not ok:
            problems.append('does not compile with the derives of unused.txt removed: ' + errs[0][1]['message'][:120])
            return problems
        for c in sorted(cands - unused, key=key):
            render(files, types, unused | {c})
            if check(root)[0]: problems.append(f'listed as used but can be removed: {" ".join(key(c))}')
    finally:
        restore_files(files)
    return problems


def cmd_oracle(argv):
    failed = 0
    for fixture in argv:
        root = os.path.abspath(fixture); t0 = time.time(); problems = oracle(root)
        found, total, rounds, stuck = search(root, quiet=True)
        expected = read_list(os.path.join(root, 'unused.txt')); missed = read_list(os.path.join(root, 'known-missed.txt'))
        found = set(found)
        for e in sorted(found - expected): problems.append(f'search reports a used derive as unused: {" ".join(e)}')
        note = ''
        for e in sorted(expected - found - missed): note += f'\n    search misses: {" ".join(e)}'
        status = 'FAIL' if problems else 'ok  '
        failed += bool(problems)
        print(f'{status} {os.path.basename(root):15} {total:3} candidates, {len(expected):2} unused, '
              f'search: {rounds} rounds{", fell back" if stuck else ""}, {time.time() - t0:.0f}s{note}')
        for p in problems: print('    ' + p)
    sys.exit(1 if failed else 0)


if __name__ == '__main__':
    if len(sys.argv) < 3 or sys.argv[1] not in ('search', 'oracle'):
        sys.exit(__doc__)
    (cmd_search if sys.argv[1] == 'search' else cmd_oracle)(sys.argv[2:])
