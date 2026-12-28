#!/usr/bin/env python3
# writes and checks TEST_MATRIX.md
"""Keep TEST_MATRIX.md honest.

  test_matrix.py record   run every test in debug and release, store outcomes, write TEST_MATRIX.md
  test_matrix.py check    fail unless catalogue, source, cargo test -- --list, the recorded
                          outcomes and TEST_MATRIX.md agree with each other

The catalogue lists 306 numbered requirements. A listed test proves nothing;
only a recorded pass for the present source does. check lists tests but does not run them.
"""
import datetime, hashlib, json, os, pathlib, platform, re, subprocess, sys, tempfile
from collections import Counter, defaultdict

ROOT = pathlib.Path(__file__).resolve().parent.parent
os.chdir(ROOT)
RESULTS, MATRIX = pathlib.Path("evidence/test-results.json"), pathlib.Path("TEST_MATRIX.md")
ID = re.compile(r"(?:^|::)t(\d\d)_(\d\d)_")


def catalogue():
    out, section = [], ""
    for l in pathlib.Path("scripts/test-catalogue.txt").read_text().splitlines():
        if l.startswith("### "):
            section = l[4:]
        elif m := re.match(r"- (T\d\d\.\d\d)\s+(.*)", l):
            out.append((m[1], m[2], section))
    return out


def fingerprint():
    h = hashlib.sha256()
    for p in sorted(p for d in ["crates", "scenarios", "mocks", "bindings", "experiments"] for p in pathlib.Path(d).rglob("*") if p.is_file()) + [pathlib.Path(x) for x in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"]]:
        if p.name != ".DS_Store" and "proptest-regressions" not in p.name:
            h.update(f"{p}\0".encode() + hashlib.sha256(p.read_bytes()).digest())
    return h.hexdigest()


def sources():
    """maps each test function name to its file and line"""
    out = defaultdict(list)
    for p in sorted(pathlib.Path("crates").rglob("*.rs")):
        for n, l in enumerate(p.read_text().splitlines(), 1):
            if m := re.match(r"\s*fn (\w+)\(", l):
                out[m[1]].append((str(p), n))
    return out


def discovered():
    """pairs of binary and test as the harness itself reports them"""
    r = subprocess.run(["cargo", "test", "--workspace", "--locked", "--", "--list"], capture_output=True, text=True)
    if r.returncode:
        sys.exit(r.stderr[-3000:])
    # harness output goes to stdout and binary names go to stderr
    # both come in the same order
    bins = re.findall(r"^\s+(?:Running (?:unittests )?(\S+)|Doc-tests (\S+))", r.stderr, re.M)
    parts = re.split(r"^\d+ tests?, \d+ benchmarks?$", r.stdout, flags=re.M)[:-1]
    if len(bins) != len(parts):
        sys.exit(f"{len(bins)} binaries but {len(parts)} listings")
    return [((a or f"doc {b}"), t) for (a, b), part in zip(bins, parts) for t in re.findall(r"^(.+): test$", part, re.M)]


def execute(release):
    with tempfile.NamedTemporaryFile("r") as f:
        r = subprocess.run(["scripts/test-parallel.sh"] + ["--release"] * release, env={**os.environ, "TEST_LOG": f.name}, capture_output=True, text=True)
        got = [re.match(r"(\S+) (.+?)(?: - should panic)? \.\.\. (\S+)", l) for l in f.read().splitlines()]
    d = subprocess.run(["cargo", "test", "--workspace", "--doc", "--locked"] + ["--release"] * release, capture_output=True, text=True)
    out = {f"{m[1]}::{m[2]}": m[3] for m in got if m}
    out |= {f"doc::{a}": b for a, b in re.findall(r"^test (.+?) \.\.\. (\w+)", d.stdout, re.M)}
    if r.returncode or d.returncode:
        print(r.stdout[-3000:], d.stdout[-1500:])
    return out


def places(cat, src):
    out = defaultdict(list)
    for name, at in src.items():
        if m := ID.match(name):
            out[f"T{m[1]}.{m[2]}"] += [(name, f, n) for f, n in at]
    return out


def render(res):
    cat, at = catalogue(), places(None, sources())
    debug = {k.split("::")[-1]: v for k, v in res["debug"].items()}
    rel = {k.split("::")[-1]: v for k, v in res["release"].items()}
    named = [n for n in debug if ID.match(n)]
    ok = lambda r: sum(v == "ok" for v in r.values())
    t = f"""# Test matrix

Written by `scripts/test_matrix.py record`; do not edit. `scripts/check-test-matrix.sh` verifies it.

| | |
|---|---|
| Recorded | {res['recorded']} on {res['machine']} |
| Source fingerprint | `{res['fingerprint'][:16]}…` |
| Catalogue | {len(cat)} numbered requirements |
| Unique test functions | {len(res['debug'])}: {len(named)} carry a catalogue ID, {len(res['debug']) - len(named)} are additional |
| Debug build | {ok(res['debug'])} of {len(res['debug'])} passed |
| Release build (the same tests again) | {ok(res['release'])} of {len(res['release'])} passed |

Property tests count once, however many random cases they run. The two builds are repeats, not more tests.
Passing shows that the software does what the requirement says. It says nothing about the real world.
"""

    section = ""
    for i, text, s in cat:
        if s != section:
            section = s
            t += f"\n## {s}\n\n| ID | Requirement | Test | Debug | Release |\n|---|---|---|---|---|\n"
        ts = at.get(i, [])
        text = text.replace("|", "\\|")
        links = "<br>".join(f"[`{n}`]({f}#L{l})" for n, f, l in ts) or "**missing**"
        cell = lambda r: "<br>".join({"ok": "pass"}.get(r.get(n, "not run"), r.get(n, "not run")) for n, _, _ in ts) or "not run"
        t += f"| {i} | {text} | {links} | {cell(debug)} | {cell(rel)} |\n"
    t += "\n## Additional tests\n\n| Test | Binary | Debug | Release |\n|---|---|---|---|\n"
    for k in sorted(res["debug"]):
        n = k.split("::")[-1]
        if not ID.match(n):
            b, name = k.split("::", 1)
            t += f"| `{name}` | {b} | {'pass' if res['debug'][k] == 'ok' else res['debug'][k]} | {'pass' if res['release'].get(k) == 'ok' else res['release'].get(k, 'not run')} |\n"
    return t


def check():
    bad, cat, src = [], catalogue(), sources()
    ids = Counter(i for i, _, _ in cat)
    bad += [f"{i} appears {n} times in the catalogue" for i, n in ids.items() if n > 1]
    at = places(cat, src)
    bad += [f"{i}: no test function" for i in ids if i not in at]
    bad += [f"{i}: test without a catalogue entry" for i in at if i not in ids]
    listed = discovered()
    bad += [f"{k} is discovered {n} times" for k, n in Counter(listed).items() if n > 1]

    names = {t.split("::")[-1] for _, t in listed}
    bad += [f"{i}: {n} exists but the harness does not discover it" for i, v in at.items() for n, _, _ in v if n not in names]

    ran = 0
    if not RESULTS.exists():
        bad.append(f"no recorded outcomes ({RESULTS})")
    else:
        res = json.loads(RESULTS.read_text())
        if res["fingerprint"] != fingerprint():
            bad.append("outcomes were recorded for other source files; run `scripts/test_matrix.py record`")
        ran = len(res["debug"])
        for mode in ["debug", "release"]:
            bad += [f"{k} ({mode}): {v}" for k, v in res[mode].items() if v != "ok"]
            have = {k.split("::")[-1] for k in res[mode]}
            bad += [f"{n}: no {mode} outcome recorded" for n in sorted(names - have) if not n.startswith("crates/")]
        if not MATRIX.exists() or MATRIX.read_text() != render(res):
            bad.append(f"{MATRIX} does not match the recorded outcomes")
    print("\n".join(bad) or f"test matrix ok: {len(ids)} unique IDs, each with a test of its own; {len(listed)} tests discovered, {ran} with recorded passes")
    return 1 if bad else 0


if sys.argv[1:] == ["record"]:
    before = fingerprint()
    res = dict(recorded=datetime.datetime.now(datetime.UTC).strftime("%Y-%m-%d %H:%M UTC"), machine=f"{platform.system()} {platform.machine()}", fingerprint=before, debug=execute(False), release=execute(True))
    if fingerprint() != before:
        sys.exit("source changed while the tests ran")
    RESULTS.parent.mkdir(exist_ok=True)
    RESULTS.write_text(json.dumps(res, indent=1, sort_keys=True) + "\n")
    MATRIX.write_text(render(res))
    fails = [k for m in ["debug", "release"] for k, v in res[m].items() if v != "ok"]
    print(f"{len(res['debug'])} tests, failures: {fails or 'none'}")
    sys.exit(bool(fails))
elif sys.argv[1:] == ["check"]:
    sys.exit(check())
sys.exit(__doc__)
